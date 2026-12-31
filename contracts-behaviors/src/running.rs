// SPDX-License-Identifier: BUSL-1.1
//! Runs bindings over a side: takes each conversation's journal as it fills, starting the
//! behaviors bound to what it records, and asks each source for a message when its conversation
//! is in its states and its pacing allows one.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use contracts::{ConversationId, Entry, Granting, Position, Refusal, Who};
use contracts_portal::{Contracted, Session};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};

use crate::bindings::{Bindings, Kind, Selection, Trigger, Window, WindowBehavior};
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

/// Where the entries of a conversation the action that opened it awaits go.
struct Awaiter {
    to: mpsc::UnboundedSender<Taken>,
    /// The action awaits an entry it has not been given.
    wanted: bool,
}

struct Conversation<C> {
    kind: String,
    context: Arc<C>,
    /// The action that opened it takes its entries, and no behavior starts for them. Kept once
    /// the action is dropped, so that the rest of its entries start nothing either.
    awaited: Option<Awaiter>,
    slot: Option<Slot>,
    /// Counts the sources the conversation has had, so that an answer from one since dropped
    /// is not taken for the current one's.
    generation: u64,
    /// The behaviors of a conversation taken in order that have not yet finished.
    running: usize,
    /// It has ended, and is kept until it settles.
    ended: bool,
    /// What starts its end's behaviors, which its settling's wait for.
    ending: Option<JoinHandle<()>>,
    /// Its context could not be made, so it starts no behavior.
    failed: bool,
    /// Where each window is given its entries, by its label and its place among those bound to
    /// the label. Dropping it, as the conversation ends, gives what the window holds to one more
    /// run.
    windows: HashMap<(String, usize), mpsc::UnboundedSender<Message>>,
}

impl<C> Conversation<C> {
    fn new(kind: String, context: C) -> Self {
        Self {
            kind,
            context: Arc::new(context),
            awaited: None,
            slot: None,
            generation: 0,
            running: 0,
            ended: false,
            ending: None,
            failed: false,
            windows: HashMap::new(),
        }
    }
}

struct Driver<C> {
    bindings: Bindings<C>,
    conversations: HashMap<ConversationId, Conversation<C>>,
    /// The conversations that a source, a behavior or an action has done something for since the
    /// last step, which goes through these and those that changed.
    due: BTreeSet<ConversationId>,
    /// How many conversations its steps have gone through.
    #[cfg(test)]
    visited: usize,
    /// Told of each behavior of a conversation taken in order that finishes.
    finished: mpsc::UnboundedSender<ConversationId>,
}

impl<C: Default + Send + Sync + 'static> Driver<C> {
    fn kind(&self, kind: &str) -> &Kind<C> {
        &self.bindings.kinds[kind]
    }

    /// Takes every entry waiting in the conversations that are due, learns of every conversation settled, then asks each source
    /// whose conversation awaits this side. Entries come first, so that a source is asked only
    /// in a state its conversation's journal has reached.
    fn step<S: Session>(
        &mut self,
        side: &Arc<Contracted<S>>,
        answers: &mpsc::UnboundedSender<Returned>,
    ) {
        let mut due = std::mem::take(&mut self.due);
        due.extend(side.take_changed());
        #[cfg(test)]
        {
            self.visited += due.len();
        }
        for &id in &due {
            // Its kind is read before its entries are taken: once its last is, the engine lets it
            // go as soon as its stream is done, which another thread can see to at any moment.
            let Some(kind) = side.kind_of(id) else {
                continue;
            };
            while !self.holds_back(side, id)
                && let Some(entry) = side.journal(id)
            {
                self.entry(side, id, &kind, entry);
            }
        }
        while let Some(id) = side.settled() {
            if let Some(conversation) = self.conversations.remove(&id) {
                let behaviors = self.kind(&conversation.kind).on_settled.clone();
                let (context, ending) = (conversation.context, conversation.ending);
                tokio::spawn(async move {
                    if let Some(ending) = ending {
                        let _ = ending.await;
                    }
                    for behavior in behaviors {
                        let context = context.clone();
                        tokio::spawn(async move { behavior(context).await });
                    }
                });
            }
        }
        // One that ended and waits to settle, but that the engine has let go without settling
        // (its stream reset after its end), or whose session is over, will not settle.
        // The session can have ended meanwhile, and nothing tells of these again.
        let over = side.is_finished();
        if over {
            due.extend(self.conversations.keys());
        }
        for id in due {
            let ended = self.conversations.get(&id).is_some_and(|c| c.ended);
            if ended && (over || side.kind_of(id).is_none()) {
                self.conversations.remove(&id);
            }
            if let Some(state) = side.awaits_me(id) {
                self.ask(side, answers, id, state);
            }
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
        // An entry the action awaits is taken when the action asks for it; once the action is
        // dropped, the rest are taken as they come.
        // This side's own entries are taken as they come, so that its sources go on; once the
        // session is over, or the journal ends with an end the library records, the rest are
        // taken too, and wait for the action in order.
        if let Some(awaiter) = &conversation.awaited {
            return !awaiter.wanted
                && !awaiter.to.is_closed()
                && side.next_is_peers(id)
                && !side.ends_without_message(id)
                && !side.is_finished();
        }
        let asking = conversation
            .slot
            .as_ref()
            .is_some_and(|slot| slot.asking.is_some());
        self.kind(&conversation.kind).in_order
            && (conversation.running > 0 || asking)
            && !side.ends_without_message(id)
            && !side.is_finished()
    }

    /// The action awaiting a conversation asks for its next entry, or was dropped.
    fn want(&mut self, id: ConversationId) {
        if let Some(awaiter) = self
            .conversations
            .get_mut(&id)
            .and_then(|c| c.awaited.as_mut())
        {
            awaiter.wanted = true;
        }
        self.due.insert(id);
    }

    /// Gives an entry to the action awaiting its conversation, if it still awaits.
    fn give(&mut self, id: ConversationId, taken: Taken) {
        if let Some(awaiter) = self
            .conversations
            .get_mut(&id)
            .and_then(|c| c.awaited.as_mut())
        {
            awaiter.wanted = false;
            let _ = awaiter.to.send(taken);
        }
    }

    /// A behavior of a conversation taken in order finished.
    fn behavior_finished(&mut self, id: ConversationId) {
        if let Some(conversation) = self.conversations.get_mut(&id) {
            conversation.running = conversation.running.saturating_sub(1);
        }
        self.due.insert(id);
    }

    fn entry<S: Session>(
        &mut self,
        side: &Arc<Contracted<S>>,
        id: ConversationId,
        kind: &str,
        entry: Entry,
    ) {
        let message = entry
            .message
            .map(|sent| (sent.by, Message::new(&sent.label, sent.values)));
        if !self.conversations.contains_key(&id) {
            // A conversation the peer opened, seen for the first time.
            let mut failed = false;
            let context = match (&self.kind(kind).context, &message) {
                (Some(derive), Some((_, opening))) => {
                    // A derivation that panics ends its own conversation, and no other.
                    match std::panic::catch_unwind(AssertUnwindSafe(|| derive(opening))) {
                        Ok(context) => context,
                        Err(_) => {
                            let cancel = self
                                .bindings
                                .contract
                                .kind(kind)
                                .and_then(|machine| machine.cancel(self.bindings.side));
                            fail(side, id, cancel, Failed::default());
                            failed = true;
                            C::default()
                        }
                    }
                }
                _ => C::default(),
            };
            let mut conversation = Conversation::new(kind.to_owned(), context);
            conversation.failed = failed;
            self.conversations.insert(id, conversation);
        }
        let conversation = &self.conversations[&id];
        let (kind_name, context) = (conversation.kind.clone(), conversation.context.clone());
        let awaited = conversation.awaited.is_some();
        // A conversation whose context could not be made starts no behavior: none has a context
        // to run with.
        let failed = conversation.failed;
        // The behaviors of the message, where the kind is taken in order, which its end's
        // behaviors wait for.
        let mut started = Vec::new();
        if let Some((Who::Peer, message)) = &message {
            if failed {
                // It is being cancelled, or abandoned, already.
            } else if awaited {
                // Where the message ends the conversation, the end is given after it, below.
                self.give(id, Taken::Received(message.clone()));
                // Where the application returns the kind's credit, its behaviors would; the
                // action has none, and taking the message is its credit's return.
                if self.kind(&kind_name).returns_credit() {
                    let _ = side.grant(id, 1);
                }
            } else {
                started = self.received(side, id, &kind_name, &context, message);
                if let Some(conversation) = self.conversations.get_mut(&id) {
                    conversation.running += started.len();
                }
                self.windowed(id, &kind_name, &context, message);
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
        if awaited {
            self.give(id, Taken::End(end.clone()));
        }
        let kind = self.kind(&kind_name);
        // The context lasts until the conversation settles, where something waits for that.
        let wait = settles && !awaited && !failed && !kind.on_settled.is_empty();
        let mut ending = None;
        if !awaited && !failed && (!kind.on_end.is_empty() || (wait && !started.is_empty())) {
            let behaviors = kind.on_end.clone();
            // In a kind taken in order, the end's behaviors see what the message's did; settling,
            // which follows the end, waits for the end's behaviors to finish.
            ending = Some(tokio::spawn(async move {
                for behavior in started {
                    let _ = behavior.await;
                }
                let ends: Vec<_> = behaviors
                    .into_iter()
                    .map(|behavior| {
                        let (context, end) = (context.clone(), end.clone());
                        // Each in a task of its own, so that one that panics stops no other.
                        tokio::spawn(async move { behavior(context, end).await })
                    })
                    .collect();
                for end in ends {
                    let _ = end.await;
                }
            }));
        }
        let conversation = self.conversations.get_mut(&id).expect("held");
        conversation.slot = None;
        conversation.windows.clear();
        conversation.ended = true;
        conversation.ending = ending;
        if !wait {
            self.conversations.remove(&id);
        }
    }

    /// Gives a message of the peer's to each window bound to its label.
    fn windowed(&mut self, id: ConversationId, kind: &str, context: &Arc<C>, message: &Message) {
        let bound = self
            .kind(kind)
            .windows
            .get(&message.label)
            .cloned()
            .unwrap_or_default();
        let windows = &mut self.conversations.get_mut(&id).expect("held").windows;
        for (index, (window, behavior)) in bound.into_iter().enumerate() {
            let to = windows
                .entry((message.label.clone(), index))
                .or_insert_with(|| {
                    let (to, entries) = mpsc::unbounded_channel();
                    tokio::spawn(run_window(window, behavior, context.clone(), entries));
                    to
                });
            let _ = to.send(message.clone());
        }
    }

    /// Starts the behaviors bound to a message of the peer's, and returns its credit: as they
    /// start, or, for those that return it, once they have all finished. Returns those it
    /// started that the conversation waits for, where it is taken in order.
    fn received<S: Session>(
        &self,
        side: &Arc<Contracted<S>>,
        id: ConversationId,
        kind_name: &str,
        context: &Arc<C>,
        message: &Message,
    ) -> Vec<oneshot::Receiver<()>> {
        let kind = self.kind(kind_name);
        let behaviors = kind
            .on
            .get(&message.label)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut returning = Vec::new();
        let mut waited = Vec::new();
        for (behavior, returns) in behaviors {
            // Called in its own task, so that it neither runs under the runner's lock nor stops
            // the runner if it panics.
            let (behavior, context, message) = (behavior.clone(), context.clone(), message.clone());
            let run = async move { behavior(context, message).await };
            let task = if kind.in_order {
                let finished = self.finished.clone();
                let (done, finishes) = oneshot::channel::<()>();
                waited.push(finishes);
                tokio::spawn(async move {
                    // A behavior that failed has finished too.
                    let _ = tokio::spawn(run).await;
                    let _ = finished.send(id);
                    let _ = done.send(());
                })
            } else {
                tokio::spawn(run)
            };
            if *returns {
                returning.push(task);
            }
        }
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
            let failed = match answer {
                Ok(message) => match side.send(id, &message.label, message.values) {
                    // A message the state does not allow ends the conversation as a violation;
                    // one that ended meanwhile owes nothing.
                    Ok(())
                    | Err(Refusal::Violated(_) | Refusal::Ended(_) | Refusal::SessionOver) => None,
                    Err(refusal) => Some(Failed {
                        reason: refusal.to_string().into_bytes(),
                    }),
                },
                Err(failed) => Some(failed),
            };
            // A source that failed is not asked again: its conversation is ending.
            if let Some(failed) = failed {
                fail(&side, id, cancel, failed);
                return;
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
        self.due.insert(returned.id);
    }
}

/// Runs a window of one conversation: it holds the entries its selection keeps, and gives them to
/// its behavior when its trigger says, until the conversation ends, when what it holds goes to
/// one more run. What it passes over was taken, and its credit granted, as it arrived.
async fn run_window<C: Send + Sync + 'static>(
    window: Window,
    behavior: WindowBehavior<C>,
    context: Arc<C>,
    mut entries: mpsc::UnboundedReceiver<Message>,
) {
    let keep = match window.selection {
        Selection::Newest => 1,
        Selection::Last(n) => n,
        Selection::All => usize::MAX,
    };
    let mut held: VecDeque<Message> = VecDeque::new();
    let hold = |held: &mut VecDeque<Message>, entry: Message| {
        held.push_back(entry);
        while held.len() > keep {
            held.pop_front();
        }
    };
    // A run is called in a task of its own, so that one that panics stops no other.
    let run = |held: &mut VecDeque<Message>| {
        let entries: Vec<Message> = held.drain(..).collect();
        tokio::spawn(behavior(context.clone(), entries))
    };
    match window.trigger {
        Trigger::PreviousRunFinished => loop {
            if held.is_empty() {
                match entries.recv().await {
                    Some(entry) => hold(&mut held, entry),
                    None => return,
                }
            }
            // Everything that arrived while the previous run went on, as the selection keeps it.
            while let Ok(entry) = entries.try_recv() {
                hold(&mut held, entry);
            }
            // A run that fails has finished too.
            let _ = run(&mut held).await;
        },
        Trigger::Entries(n) => {
            let mut since = 0;
            while let Some(entry) = entries.recv().await {
                hold(&mut held, entry);
                since += 1;
                if since >= n {
                    run(&mut held);
                    since = 0;
                }
            }
            if !held.is_empty() {
                run(&mut held);
            }
        }
    }
}

/// A source that cannot supply a message ends its conversation: as a cancellation, with its
/// reason, where this side may cancel, and otherwise as one this side cannot keep to.
///
/// The reason is text: bytes that are not UTF-8 are read as it reads them, and it is cut, at a
/// character, to the most the contract allows. Where the cancellation is refused all the same,
/// the conversation is abandoned, so that it ends either way.
fn fail<S: Session>(side: &Contracted<S>, id: ConversationId, cancel: Option<u32>, failed: Failed) {
    let cancelled = cancel.is_some_and(|most| {
        let reason = String::from_utf8_lossy(&failed.reason).into_owned();
        side.cancel(id, cut(reason, most as usize).into_bytes())
            .is_ok()
    });
    if !cancelled {
        let _ = side.abandon(id);
    }
}

/// Text cut, at a character, to at most `most` bytes.
fn cut(mut text: String, most: usize) -> String {
    let mut at = text.len().min(most);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
    text
}

/// What the action awaiting a conversation it opened is given: each message of the peer's, then
/// the conversation's end, once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// A message of the peer's.
    Received(Message),
    /// How the conversation ended. Nothing follows it.
    End(End),
}

/// A conversation the action that opened it awaits: it takes the conversation's journal in
/// order, and no behavior starts for it. Dropped, it leaves the rest of the journal to the
/// runner, which takes it and starts nothing.
#[must_use = "an awaited conversation's entries go to no behavior"]
pub struct Awaiting {
    id: ConversationId,
    taken: mpsc::UnboundedReceiver<Taken>,
    demand: mpsc::UnboundedSender<ConversationId>,
    /// An entry has been asked for and not yet received, so that a call dropped while it waits
    /// does not ask for a second.
    asked: bool,
    end: Option<End>,
}

impl Awaiting {
    /// The conversation.
    #[must_use]
    pub fn id(&self) -> ConversationId {
        self.id
    }

    /// The next message of the peer's, or the conversation's end, which is given again to each
    /// call after it. Asking takes the next message, which returns its credit; a call dropped
    /// while it waits leaves the message for the next call.
    pub async fn next(&mut self) -> Taken {
        if let Some(end) = &self.end {
            return Taken::End(end.clone());
        }
        if !self.asked {
            self.asked = true;
            let _ = self.demand.send(self.id);
        }
        // The runner gives the end before it lets the conversation go; without one it stopped,
        // which ends every conversation as lost.
        let taken = self.taken.recv().await.unwrap_or(Taken::End(End::Lost));
        self.asked = false;
        if let Taken::End(end) = &taken {
            self.end = Some(end.clone());
        }
        taken
    }
}

impl Drop for Awaiting {
    fn drop(&mut self) {
        // Wakes the runner, which takes the rest of the journal once it sees that no one waits.
        self.taken.close();
        let _ = self.demand.send(self.id);
    }
}

/// What an application reads of a side its bindings run over: its state, and not what the
/// runner takes from it.
pub struct SideView<'a, S: Session>(&'a Contracted<S>);

impl<S: Session> SideView<'_, S> {
    /// The side's number in the contract.
    #[must_use]
    pub fn side(&self) -> contracts::Side {
        self.0.side()
    }

    /// The contract the side holds.
    #[must_use]
    pub fn contract(&self) -> contracts::check::Contract {
        self.0.contract()
    }

    /// The session the side runs over, to watch its state.
    #[must_use]
    pub fn session(&self) -> &S {
        self.0.session()
    }

    /// The kind of an open conversation.
    #[must_use]
    pub fn kind_of(&self, id: ConversationId) -> Option<String> {
        self.0.kind_of(id)
    }

    /// Whether a conversation is open.
    #[must_use]
    pub fn is_open(&self, id: ConversationId) -> bool {
        self.0.is_open(id)
    }

    /// Whether the session has finished.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.0.is_finished()
    }

    /// The violations of the session found so far.
    #[must_use]
    pub fn violations(&self) -> Vec<contracts::SessionViolation> {
        self.0.violations()
    }
}

/// Bindings running over a side.
pub struct Running<S: Session, C> {
    side: Arc<Contracted<S>>,
    driver: Arc<Mutex<Driver<C>>>,
    demand: mpsc::UnboundedSender<ConversationId>,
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
        side.follow();
        let side = Arc::new(side);
        let (behavior_finished, behaviors_finished) = mpsc::unbounded_channel();
        let driver = Arc::new(Mutex::new(Driver {
            bindings,
            conversations: HashMap::new(),
            due: BTreeSet::new(),
            #[cfg(test)]
            visited: 0,
            finished: behavior_finished,
        }));
        let (done, finished) = watch::channel(false);
        let (demand, demands) = mpsc::unbounded_channel();
        tokio::spawn(drive(
            side.clone(),
            driver.clone(),
            done,
            behaviors_finished,
            demands,
        ));
        Self {
            side,
            driver,
            demand,
            finished,
        }
    }

    /// Opens a conversation, and keeps it with its context; one the action awaits gets where
    /// its entries go. The driver does not see the conversation's first entry before then.
    fn try_open(
        &self,
        kind: &str,
        message: &Message,
        context: &mut Option<C>,
        awaited: bool,
    ) -> Result<(ConversationId, Option<Awaiting>), Refusal> {
        let mut driver = lock(&self.driver);
        let id = self
            .side
            .open(kind, &message.label, message.values.clone())?;
        let mut conversation =
            Conversation::new(kind.to_owned(), context.take().expect("opened once"));
        let awaiting = awaited.then(|| {
            let (to, taken) = mpsc::unbounded_channel();
            conversation.awaited = Some(Awaiter { to, wanted: false });
            Awaiting {
                id,
                taken,
                demand: self.demand.clone(),
                asked: false,
                end: None,
            }
        });
        driver.conversations.insert(id, conversation);
        Ok((id, awaiting))
    }

    /// As [`Running::try_open`], waiting while the kind is at its limit.
    async fn open_waiting(
        &self,
        kind: &str,
        message: Message,
        context: C,
        awaited: bool,
    ) -> Result<(ConversationId, Option<Awaiting>), Refusal> {
        let mut context = Some(context);
        self.side
            .when_room(kind, || {
                match self.try_open(kind, &message, &mut context, awaited) {
                    Err(Refusal::AtLimit(_)) => None,
                    opened => Some(opened),
                }
            })
            .await
    }

    /// Opens a conversation of `kind` with its first message, and `context`, which each of its
    /// bindings reads. Its entries go to the kind's behaviors.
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
        self.try_open(kind, &message, &mut Some(context), false)
            .map(|(id, _)| id)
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
        self.open_waiting(kind, message, context, false)
            .await
            .map(|(id, _)| id)
    }

    /// Opens a conversation as [`Running::open`] does, whose entries the caller awaits in
    /// order, rather than the kind's behaviors taking them. Its sources are asked as in any
    /// other conversation.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`.
    pub fn open_awaited(
        &self,
        kind: &str,
        message: Message,
        context: C,
    ) -> Result<Awaiting, Refusal> {
        self.try_open(kind, &message, &mut Some(context), true)
            .map(|(_, awaiting)| awaiting.expect("awaited"))
    }

    /// Opens a conversation as [`Running::open_awaited`] does, waiting while its kind is at
    /// its limit, as [`Running::open_when_room`] does.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`, except that its kind being at its limit is waited out.
    pub async fn open_awaited_when_room(
        &self,
        kind: &str,
        message: Message,
        context: C,
    ) -> Result<Awaiting, Refusal> {
        self.open_waiting(kind, message, context, true)
            .await
            .map(|(_, awaiting)| awaiting.expect("awaited"))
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

    /// The side the bindings run over, to read its state. The runner takes its journals, learns
    /// of what settles, and grants where the bindings say, so the view offers none of these.
    #[must_use]
    pub fn side(&self) -> SideView<'_, S> {
        SideView(&self.side)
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
    mut demands: mpsc::UnboundedReceiver<ConversationId>,
) {
    let mut changes = side.subscribe();
    let (answers, mut returned) = mpsc::unbounded_channel();
    loop {
        changes.borrow_and_update();
        // Read first, so that what settled before the session was over is learned of in this step.
        let over = side.is_finished();
        lock(&driver).step(&side, &answers);
        if over && side.journaled().is_empty() {
            // Those that waited to settle won't.
            lock(&driver).conversations.clear();
            let _ = done.send(true);
            return;
        }
        tokio::select! {
            changed = changes.changed() => if changed.is_err() { return },
            Some(back) = returned.recv() => lock(&driver).returned(back),
            Some(id) = behaviors_finished.recv() => lock(&driver).behavior_finished(id),
            Some(id) = demands.recv() => lock(&driver).want(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use contracts::check::Session as Settings;
    use contracts_portal::memory::pair;

    use super::*;

    /// So what the runner does for a change follows from the change, and not from what is open.
    /// It starts after the conversations have begun, and goes through all of those first.
    #[tokio::test(start_paused = true)]
    async fn a_step_goes_through_only_what_changed() {
        let text = "\
kind ask = asker:Ask answering
answering = answerer:Answer
limit ask 40
";
        let compiled = contracts::check::notation::compile(text).expect("contract");
        let contract = compiled.contract().clone();
        let sides = ["asker", "answerer"].map(|side| compiled.side(side).expect("side"));
        let (a, b) = pair();
        let settings = Settings::default();
        let asker = Contracted::start_with(a, contract.clone(), sides[0], &settings)
            .await
            .expect("asker");
        let answerer = Contracted::start_with(b, contract.clone(), sides[1], &settings)
            .await
            .expect("answerer");
        let idle = || tokio::time::sleep(Duration::from_secs(1));
        let mut ids = Vec::new();
        for _ in 0..30 {
            ids.push(asker.open("ask", "Ask", vec![]).expect("open"));
        }
        idle().await;
        let mut bindings = Bindings::<()>::new(&contract, sides[0]);
        let (told, mut answered) = mpsc::unbounded_channel();
        bindings.on("ask", "Answer", move |_, _| {
            let _ = told.send(());
            async {}
        });
        let running = bindings.run(asker).expect("complete");
        idle().await;
        let visited = || std::mem::take(&mut lock(&running.driver).visited);
        assert!((30..100).contains(&visited()));

        let theirs = ConversationId {
            opener: Who::Peer,
            number: ids[7].number,
        };
        answerer.send(theirs, "Answer", vec![]).expect("answer");
        idle().await;
        assert!(answered.try_recv().is_ok(), "the behavior starts");
        let visited = visited();
        assert!((1..15).contains(&visited), "{visited} for one conversation");
    }
}
