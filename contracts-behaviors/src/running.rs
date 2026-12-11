// SPDX-License-Identifier: BUSL-1.1
//! Runs bindings over a side: takes each conversation's journal as it fills, starting the
//! behaviors bound to what it records, and asks each source for a message when its conversation
//! is in its states and its pacing allows one.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use contracts::{ConversationId, Entry, Granting, Position, Refusal, Who};
use contracts_portal::{Contracted, Session};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

use crate::bindings::{Bindings, Kind};
use crate::{End, Failed, Message, Source};

/// A source that has answered, back from the task that asked it.
struct Returned {
    id: ConversationId,
    generation: u64,
    source: Box<dyn Source>,
}

/// A conversation's source: which of its kind's sources it is, and the source itself. It is
/// made in the task that first asks it, so that making it, like asking it, can fail without
/// stopping the runner, and is away while it is asked.
struct Slot {
    binding: usize,
    source: Option<Made>,
    asking: Option<AbortHandle>,
}

enum Made {
    /// Not yet made: what makes it, from the context and the message that led to its states.
    Not(Box<dyn FnOnce() -> Box<dyn Source> + Send>),
    Ready(Box<dyn Source>),
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(asking) = self.asking.take() {
            asking.abort();
        }
    }
}

struct Conversation<C> {
    kind: String,
    context: Arc<C>,
    slot: Option<Slot>,
    /// Counts the sources the conversation has had, so that an answer from one since dropped
    /// is not taken for the current one's.
    generation: u64,
    /// The behaviors of a conversation taken in order that have not yet finished.
    running: usize,
    /// It has ended, and is kept until it settles.
    ended: bool,
}

impl<C> Conversation<C> {
    fn new(kind: String, context: C) -> Self {
        Self {
            kind,
            context: Arc::new(context),
            slot: None,
            generation: 0,
            running: 0,
            ended: false,
        }
    }
}

struct Driver<C> {
    bindings: Bindings<C>,
    conversations: HashMap<ConversationId, Conversation<C>>,
    /// Told of each behavior of a conversation taken in order that finishes.
    finished: mpsc::UnboundedSender<ConversationId>,
}

impl<C: Default + Send + Sync + 'static> Driver<C> {
    fn kind(&self, kind: &str) -> &Kind<C> {
        &self.bindings.kinds[kind]
    }

    /// Takes every entry waiting, learns of every conversation settled, then asks each source
    /// whose conversation awaits this side. Entries come first, so that a source is asked only
    /// in a state its conversation's journal has reached.
    fn step<S: Session>(
        &mut self,
        side: &Arc<Contracted<S>>,
        answers: &mpsc::UnboundedSender<Returned>,
    ) {
        for id in side.journaled() {
            while !self.holds_back(side, id)
                && let Some(entry) = side.journal(id)
            {
                self.entry(side, id, entry);
            }
        }
        while let Some(id) = side.settled() {
            if let Some(conversation) = self.conversations.remove(&id) {
                for behavior in &self.kind(&conversation.kind).on_settled {
                    let (behavior, context) = (behavior.clone(), conversation.context.clone());
                    tokio::spawn(async move { behavior(context).await });
                }
            }
        }
        // One that ended and waits to settle, but that the engine has let go without settling
        // (its stream reset after its end, or the session lost first), will not settle.
        self.conversations
            .retain(|id, c| !c.ended || side.kind_of(*id).is_some());
        for (id, state) in side.awaiting_me() {
            self.ask(side, answers, id, state);
        }
    }

    /// Whether a conversation taken in order is still busy with its previous entry: its
    /// behaviors running, or its source being asked. Where its journal ends with an end the
    /// library records (cancelled, a violation, or lost), or the session is over, the rest is
    /// taken at once: nothing more is owed in the conversation.
    fn holds_back<S: Session>(&self, side: &Contracted<S>, id: ConversationId) -> bool {
        let Some(conversation) = self.conversations.get(&id) else {
            return false;
        };
        let asking = conversation
            .slot
            .as_ref()
            .is_some_and(|slot| slot.asking.is_some());
        self.kind(&conversation.kind).in_order
            && (conversation.running > 0 || asking)
            && !side.ends_without_message(id)
            && !side.is_finished()
    }

    /// A behavior of a conversation taken in order finished.
    fn behavior_finished(&mut self, id: ConversationId) {
        if let Some(conversation) = self.conversations.get_mut(&id) {
            conversation.running = conversation.running.saturating_sub(1);
        }
    }

    fn entry<S: Session>(&mut self, side: &Arc<Contracted<S>>, id: ConversationId, entry: Entry) {
        let message = entry
            .message
            .map(|sent| (sent.by, Message::new(&sent.label, sent.values)));
        if !self.conversations.contains_key(&id) {
            // A conversation the peer opened, seen for the first time.
            let Some(kind) = side.kind_of(id) else { return };
            let context = match (&self.kind(&kind).context, &message) {
                (Some(derive), Some((_, opening))) => {
                    // A derivation that panics ends its own conversation, and no other.
                    match std::panic::catch_unwind(AssertUnwindSafe(|| derive(opening))) {
                        Ok(context) => context,
                        Err(_) => {
                            let cancel = self
                                .bindings
                                .contract
                                .kind(&kind)
                                .and_then(|machine| machine.cancel(self.bindings.side));
                            fail(side, id, cancel, Failed::default());
                            C::default()
                        }
                    }
                }
                _ => C::default(),
            };
            self.conversations
                .insert(id, Conversation::new(kind, context));
        }
        let conversation = &self.conversations[&id];
        let (kind_name, context) = (conversation.kind.clone(), conversation.context.clone());
        if let Some((Who::Peer, message)) = &message {
            let started = self.received(side, id, &kind_name, &context, message);
            if let Some(conversation) = self.conversations.get_mut(&id) {
                conversation.running += started;
            }
        }
        let machine = self
            .bindings
            .contract
            .kind(&kind_name)
            .expect("a kind")
            .clone();
        let end = match entry.to {
            Position::State(to) if to == machine.end() => {
                End::Finished(message.map(|(_, m)| m).expect("a message leads to the end"))
            }
            Position::State(to) => {
                let mine = machine.states()[to].sender() == Some(self.bindings.side);
                let binding = mine.then(|| self.kind(&kind_name).source_of(to)).flatten();
                let make = binding.map(|b| self.kind(&kind_name).sources[b].1.clone());
                let conversation = self.conversations.get_mut(&id).expect("held");
                let current = conversation.slot.as_ref().map(|slot| slot.binding);
                if binding != current {
                    // Leaving the source's states, into another's or the peer's, drops it.
                    conversation.slot = None;
                    if let (Some(binding), Some(make)) = (binding, make) {
                        let led = message.map(|(_, m)| m).expect("a message leads to a state");
                        conversation.generation += 1;
                        conversation.slot = Some(Slot {
                            binding,
                            source: Some(Made::Not(Box::new(move || make(context, led)))),
                            asking: None,
                        });
                    }
                }
                return;
            }
            Position::Cancelled { by, reason } => End::Cancelled { by, reason },
            Position::Violation { found_by } => End::Violation { found_by },
            Position::Lost => End::Lost,
        };
        let settles = matches!(end, End::Finished(_) | End::Cancelled { .. });
        let kind = self.kind(&kind_name);
        for behavior in &kind.on_end {
            let (behavior, context, end) = (behavior.clone(), context.clone(), end.clone());
            tokio::spawn(async move { behavior(context, end).await });
        }
        // The context lasts until the conversation settles, where something waits for that.
        let wait = settles && !kind.on_settled.is_empty();
        let conversation = self.conversations.get_mut(&id).expect("held");
        conversation.slot = None;
        conversation.ended = true;
        if !wait {
            self.conversations.remove(&id);
        }
    }

    /// Starts the behaviors bound to a message of the peer's, and returns its credit: as they
    /// start, or, for those that return it, once they have all finished. Returns how many it
    /// started that the conversation waits for, where it is taken in order.
    fn received<S: Session>(
        &self,
        side: &Arc<Contracted<S>>,
        id: ConversationId,
        kind_name: &str,
        context: &Arc<C>,
        message: &Message,
    ) -> usize {
        let kind = self.kind(kind_name);
        let behaviors = kind
            .on
            .get(&message.label)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut returning = Vec::new();
        for (behavior, returns) in behaviors {
            // Called in its own task, so that it neither runs under the runner's lock nor stops
            // the runner if it panics.
            let (behavior, context, message) = (behavior.clone(), context.clone(), message.clone());
            let run = async move { behavior(context, message).await };
            let task = if kind.in_order {
                let finished = self.finished.clone();
                tokio::spawn(async move {
                    // A behavior that failed has finished too.
                    let _ = tokio::spawn(run).await;
                    let _ = finished.send(id);
                })
            } else {
                tokio::spawn(run)
            };
            if *returns {
                returning.push(task);
            }
        }
        let waited = if kind.in_order { behaviors.len() } else { 0 };
        if !kind.returns_credit() {
            return waited;
        }
        if returning.is_empty() {
            let _ = side.grant(id, 1);
            return waited;
        }
        let side = side.clone();
        tokio::spawn(async move {
            for task in returning {
                // A behavior that failed has finished too.
                let _ = task.await;
            }
            // Credit is settled once the conversation has ended; nothing is owed then.
            let _ = side.grant(id, 1);
        });
        waited
    }

    /// Asks a conversation's source for its next message, unless it is being asked already.
    fn ask<S: Session>(
        &mut self,
        side: &Arc<Contracted<S>>,
        answers: &mpsc::UnboundedSender<Returned>,
        id: ConversationId,
        state: usize,
    ) {
        let me = self.bindings.side;
        let Some(conversation) = self.conversations.get_mut(&id) else {
            return;
        };
        let cancel = self
            .bindings
            .contract
            .kind(&conversation.kind)
            .and_then(|machine| machine.cancel(me));
        // In a kind taken in order, the source waits for the behaviors of the message that led
        // to its state.
        if self.bindings.kinds[&conversation.kind].in_order && conversation.running > 0 {
            return;
        }
        let generation = conversation.generation;
        let Some(slot) = conversation.slot.as_mut() else {
            return;
        };
        // At most one message of this side's waits to be sent in a conversation.
        if side.has_unwritten(id) {
            return;
        }
        let Some(made) = slot.source.take() else {
            return;
        };
        let asked = tokio::spawn(async move {
            let mut source = match made {
                Made::Not(make) => make(),
                Made::Ready(source) => source,
            };
            let answer = source.next(state).await;
            (source, answer)
        });
        slot.asking = Some(asked.abort_handle());
        let (side, answers) = (side.clone(), answers.clone());
        tokio::spawn(async move {
            let (source, answer) = match asked.await {
                Ok(returned) => returned,
                // Dropped with its conversation's states: nothing is owed.
                Err(error) if error.is_cancelled() => return,
                // A source that panicked failed.
                Err(_) => {
                    fail(&side, id, cancel, Failed::default());
                    return;
                }
            };
            match answer {
                Ok(message) => match side.send(id, &message.label, message.values) {
                    // A message the state does not allow ends the conversation as a violation;
                    // one that ended meanwhile owes nothing.
                    Ok(())
                    | Err(Refusal::Violated(_) | Refusal::Ended(_) | Refusal::SessionOver) => {}
                    Err(refusal) => fail(
                        &side,
                        id,
                        cancel,
                        Failed {
                            reason: refusal.to_string().into_bytes(),
                        },
                    ),
                },
                Err(failed) => fail(&side, id, cancel, failed),
            }
            let _ = answers.send(Returned {
                id,
                generation,
                source,
            });
        });
    }

    /// A source back from being asked, if its conversation still has it.
    fn returned(&mut self, returned: Returned) {
        if let Some(conversation) = self.conversations.get_mut(&returned.id)
            && conversation.generation == returned.generation
            && let Some(slot) = conversation.slot.as_mut()
        {
            slot.asking = None;
            slot.source = Some(Made::Ready(returned.source));
        }
    }
}

/// A source that cannot supply a message ends its conversation: as a cancellation, with its
/// reason, where this side may cancel, and otherwise as one this side cannot keep to.
fn fail<S: Session>(side: &Contracted<S>, id: ConversationId, cancel: Option<u32>, failed: Failed) {
    match cancel {
        Some(most) => {
            let mut reason = failed.reason;
            reason.truncate(most as usize);
            let _ = side.cancel(id, reason);
        }
        None => {
            let _ = side.abandon(id);
        }
    }
}

/// Bindings running over a side.
pub struct Running<S: Session, C> {
    side: Arc<Contracted<S>>,
    driver: Arc<Mutex<Driver<C>>>,
    finished: watch::Receiver<bool>,
}

fn lock<C>(driver: &Mutex<Driver<C>>) -> MutexGuard<'_, Driver<C>> {
    driver.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<S: Session, C: Default + Send + Sync + 'static> Running<S, C> {
    pub(crate) fn start(side: Contracted<S>, bindings: Bindings<C>) -> Self {
        for (name, kind) in &bindings.kinds {
            if kind.returns_credit() {
                side.set_granting(name, Granting::Application)
                    .expect("a kind this side paces");
            }
            if !kind.on_settled.is_empty() {
                side.learn_settled(name).expect("a kind");
            }
        }
        let side = Arc::new(side);
        let (behavior_finished, behaviors_finished) = mpsc::unbounded_channel();
        let driver = Arc::new(Mutex::new(Driver {
            bindings,
            conversations: HashMap::new(),
            finished: behavior_finished,
        }));
        let (done, finished) = watch::channel(false);
        tokio::spawn(drive(
            side.clone(),
            driver.clone(),
            done,
            behaviors_finished,
        ));
        Self {
            side,
            driver,
            finished,
        }
    }

    /// Opens a conversation of `kind` with its first message, and `context`, which each of its
    /// bindings reads.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`.
    pub fn open(
        &self,
        kind: &str,
        message: Message,
        context: C,
    ) -> Result<ConversationId, Refusal> {
        // The driver does not see the conversation's first entry before it has its context.
        let mut driver = lock(&self.driver);
        let id = self.side.open(kind, &message.label, message.values)?;
        driver
            .conversations
            .insert(id, Conversation::new(kind.to_owned(), context));
        Ok(id)
    }

    /// Opens a conversation as [`Running::open`] does, waiting while as many conversations of
    /// `kind` are open as its limit allows. A conversation counts until its stream is done on
    /// both sides, which can be a little after its end has been taken here.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`, except that its kind being at its limit is waited out.
    pub async fn open_when_room(
        &self,
        kind: &str,
        message: Message,
        context: C,
    ) -> Result<ConversationId, Refusal> {
        let mut changes = self.side.subscribe();
        let mut context = Some(context);
        loop {
            changes.borrow_and_update();
            {
                let mut driver = lock(&self.driver);
                match self.side.open(kind, &message.label, message.values.clone()) {
                    Ok(id) => {
                        let context = context.take().expect("opened once");
                        driver
                            .conversations
                            .insert(id, Conversation::new(kind.to_owned(), context));
                        return Ok(id);
                    }
                    Err(Refusal::AtLimit(_)) => {}
                    Err(refusal) => return Err(refusal),
                }
            }
            if changes.changed().await.is_err() {
                return Err(Refusal::SessionOver);
            }
        }
    }

    /// Cancels a conversation, telling the peer why.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `cancel`.
    pub fn cancel(&self, id: ConversationId, reason: Vec<u8>) -> Result<(), Refusal> {
        self.side.cancel(id, reason)
    }

    /// Closes this side: it opens no more conversations, and lets those open end.
    pub fn close(&self) {
        self.side.close();
    }

    /// The side the bindings run over.
    #[must_use]
    pub fn side(&self) -> &Contracted<S> {
        &self.side
    }

    /// Resolves once the session has finished and every entry has been taken.
    pub async fn finished(&self) {
        let mut finished = self.finished.clone();
        let _ = finished.wait_for(|done| *done).await;
    }
}

async fn drive<S: Session, C: Default + Send + Sync + 'static>(
    side: Arc<Contracted<S>>,
    driver: Arc<Mutex<Driver<C>>>,
    done: watch::Sender<bool>,
    mut behaviors_finished: mpsc::UnboundedReceiver<ConversationId>,
) {
    let mut changes = side.subscribe();
    let (answers, mut returned) = mpsc::unbounded_channel();
    loop {
        changes.borrow_and_update();
        lock(&driver).step(&side, &answers);
        if side.is_finished() && side.journaled().is_empty() {
            let _ = done.send(true);
            return;
        }
        tokio::select! {
            changed = changes.changed() => if changed.is_err() { return },
            Some(back) = returned.recv() => lock(&driver).returned(back),
            Some(id) = behaviors_finished.recv() => lock(&driver).behavior_finished(id),
        }
    }
}
