// SPDX-License-Identifier: BUSL-1.1
//! The conversations that a side holds, and what follows from a change to one.
//!
//! Where a conversation is, is one value, [`Now`], which holds what there is at that point and
//! nothing else. Its moves are the methods of [`Conversation`], and the engine makes them in one
//! way, [`Conversations::change`]. What the engine has to do for it next, and what others can see of it, are worked out from what it is
//! before and after, so neither can be forgotten. `design/what-is-done-next.md` has the picture.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use contracts_check::Machine;

use crate::engine::{ConversationId, Entry, FRAGMENT, Frame, Who};

/// Where a conversation is on this side.
#[derive(Clone, Debug)]
enum Now {
    /// It goes on.
    Open(Open),
    /// It has ended here. What this side had to write is still written, unless one side
    /// cancelled.
    Ended(Sending),
    /// It has ended as a violation that this side found, and its stream is to be reset: opened
    /// first, if it does not `exist`.
    Violated { exists: bool },
    /// Its stream was reset, and is done if Portal has said so.
    Reset { done: bool },
    /// The session is over.
    Over,
}

/// This side's half of a stream.
#[derive(Clone, Debug)]
pub(crate) enum Sending {
    /// This side's conversation, whose stream does not exist yet: its opening makes it.
    Unopened {
        opening: Frame,
        rest: VecDeque<Frame>,
    },
    /// The frames not yet given to be written, and whether one that was is `writing` yet.
    Exists {
        frames: VecDeque<Frame>,
        writing: bool,
    },
}

impl Sending {
    pub(crate) fn frames(&mut self) -> &mut VecDeque<Frame> {
        match self {
            Self::Unopened { rest, .. } => rest,
            Self::Exists { frames, .. } => frames,
        }
    }

    pub(crate) fn exists(&self) -> bool {
        matches!(self, Self::Exists { .. })
    }
}

/// A conversation that goes on.
#[derive(Clone, Debug)]
pub(crate) struct Open {
    pub state: usize,
    /// Credit for this side's messages, where the peer paces them.
    pub paced: Option<Paced>,
    /// Credit this side grants for the peer's messages, where it paces them.
    pub pacing: Option<Pacing>,
    /// The peer's message in progress.
    pub partial: Option<Partial>,
    pub sending: Sending,
}

impl Open {
    /// Whether the peer lets this side send a message, where it is this side's move.
    pub(crate) fn has_credit(&self) -> bool {
        self.paced.as_ref().is_none_or(|p| p.sent < p.total)
    }
}

/// This side's messages, paced by the peer.
#[derive(Clone, Debug)]
pub(crate) struct Paced {
    pub window: u64,
    pub sent: u64,
    /// The credit total: how many messages this side may send in all.
    pub total: u64,
}

/// The peer's messages, paced by this side.
#[derive(Clone, Debug)]
pub(crate) struct Pacing {
    pub window: u64,
    pub received: u64,
    pub consumed: u64,
    pub granted: u64,
    /// The most this side has told the peer it may send.
    pub announced: u64,
}

/// A message of the peer's whose values are still arriving.
#[derive(Clone, Debug)]
pub(crate) struct Partial {
    pub to: usize,
    pub label: String,
    pub lengths: Vec<u64>,
    pub bytes: Vec<u8>,
    pub total: u64,
}

/// A conversation that this side counts against its kind's limit. Where it is changes only here, in
/// the methods that make its moves.
#[derive(Clone, Debug)]
pub(crate) struct Conversation {
    kind: usize,
    place: Place,
}

#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "nearly every conversation is held"
)]
enum Place {
    /// It goes on, or the application has entries to take, or there is something to write.
    Held { journal: VecDeque<Entry>, now: Now },
    /// This side has ended its half, after a frame that may be `writing` yet, and Portal has yet to
    /// say that the stream is done.
    LetGo { writing: bool },
    /// The stream was reset, and Portal has yet to say that it is done.
    LetGoReset,
    /// It has settled, and the application has yet to learn of it.
    Settled,
    /// Nothing is left of it, and [`Conversations::change`] takes it out.
    Gone,
}

impl Conversation {
    pub(crate) fn new(kind: usize, open: Open) -> Self {
        let journal = VecDeque::new();
        let now = Now::Open(open);
        let place = Place::Held { journal, now };
        Self { kind, place }
    }

    /// What there is of a conversation that goes on.
    pub(crate) fn open(&self) -> Option<&Open> {
        match &self.place {
            Place::Held {
                now: Now::Open(open),
                ..
            } => Some(open),
            _ => None,
        }
    }

    fn open_mut(&mut self) -> Option<&mut Open> {
        match &mut self.place {
            Place::Held {
                now: Now::Open(open),
                ..
            } => Some(open),
            _ => None,
        }
    }

    pub(crate) fn kind(&self) -> usize {
        self.kind
    }

    pub(crate) fn journal(&self) -> Option<&VecDeque<Entry>> {
        match &self.place {
            Place::Held { journal, .. } => Some(journal),
            Place::LetGo { .. } | Place::LetGoReset | Place::Settled | Place::Gone => None,
        }
    }

    /// Whether its stream is still read.
    pub(crate) fn is_held(&self) -> bool {
        self.journal().is_some()
    }

    /// This side's half of the stream, where there can be something to write on it.
    fn sending(&mut self) -> Option<&mut Sending> {
        let Place::Held { now, .. } = &mut self.place else {
            return None;
        };
        match now {
            Now::Open(Open { sending, .. }) | Now::Ended(sending) => Some(sending),
            Now::Violated { .. } | Now::Reset { .. } | Now::Over => None,
        }
    }

    /// A message of this side's that it has credit for, and may send.
    pub(crate) fn send(&mut self, frames: VecDeque<Frame>) {
        if let Some(open) = self.open_mut() {
            if let Some(paced) = &mut open.paced {
                paced.sent += 1;
            }
            open.sending.frames().extend(frames);
        }
    }

    /// A message of the peer's that it may send begins.
    pub(crate) fn begin(&mut self, message: Partial) {
        if let Some(open) = self.open_mut() {
            if let Some(pacing) = &mut open.pacing {
                pacing.received += 1;
            }
            open.partial = Some(message);
        }
    }

    /// More of the peer's message in progress: whether that is the whole of it, or `None` where it
    /// can't be of one.
    pub(crate) fn take_part(&mut self, bytes: &[u8]) -> Option<bool> {
        let partial = self.open_mut()?.partial.as_mut()?;
        let length = partial.bytes.len() as u64 + bytes.len() as u64;
        if bytes.is_empty() || bytes.len() > FRAGMENT || length > partial.total {
            return None;
        }
        partial.bytes.extend_from_slice(bytes);
        Some(length == partial.total)
    }

    /// The peer's message in progress, which has come whole.
    pub(crate) fn take_message(&mut self) -> Option<Partial> {
        self.open_mut()?.partial.take()
    }

    /// The peer grants credit. It must grow, and stay within what the peer could have granted: its
    /// window beyond each message this side has sent. Whether it does.
    pub(crate) fn take_credit(&mut self, total: u64) -> bool {
        let Some(paced) = self.open_mut().and_then(|open| open.paced.as_mut()) else {
            return false;
        };
        let grows = total > paced.total && total <= paced.sent + paced.window;
        if grows {
            paced.total = total;
        }
        grows
    }

    /// Lets the peer send as many more messages, as far as its window allows: how many that is, or
    /// `None` where this side doesn't pace it.
    pub(crate) fn grant(&mut self, count: u64) -> Option<u64> {
        let pacing = self.open_mut()?.pacing.as_mut()?;
        let most = pacing.consumed + pacing.window;
        let granted = count.min(most.saturating_sub(pacing.granted));
        pacing.granted += granted;
        Some(granted)
    }

    /// The application takes the next entry. One for a message of the peer's, where this side paces
    /// it, lets the peer send one more, unless the application grants that itself.
    pub(crate) fn take_entry(&mut self, granted_by_application: bool) -> Option<Entry> {
        let Place::Held { journal, now } = &mut self.place else {
            return None;
        };
        let entry = journal.pop_front()?;
        if let Now::Open(Open {
            pacing: Some(pacing),
            ..
        }) = now
            && entry.message.as_ref().is_some_and(|m| m.by == Who::Peer)
        {
            pacing.consumed += 1;
            if !granted_by_application {
                pacing.granted = pacing.consumed + pacing.window;
            }
        }
        Some(entry)
    }

    /// A message leads it to a state of its machine, which can be an end.
    pub(crate) fn enter(&mut self, machine: &Machine, to: usize, entry: Entry) {
        let Some(open) = self.open_mut() else { return };
        open.state = to;
        if machine.states()[to].is_end() {
            self.end(entry, Now::Ended);
        } else if let Place::Held { journal, .. } = &mut self.place {
            journal.push_back(entry);
        }
    }

    /// Ends it, if it goes on: `then` says what comes of what there was to write.
    fn end(&mut self, entry: Entry, then: impl FnOnce(Sending) -> Now) {
        if let Place::Held { journal, now } = &mut self.place {
            *now = match std::mem::replace(now, Now::Over) {
                Now::Open(open) => {
                    journal.push_back(entry);
                    then(open.sending)
                }
                ended => ended,
            };
        }
    }

    /// One side cancelled it. What this side has yet to write is dropped, but for an opening, so
    /// that the stream names its kind, and the cancellation, if it is this side's to `tell`.
    pub(crate) fn cancel(&mut self, entry: Entry, tell: Option<Frame>) {
        self.end(entry, |mut sending| {
            *sending.frames() = tell.into_iter().collect();
            Now::Ended(sending)
        });
    }

    /// This side found a violation in it, or can't keep to it.
    pub(crate) fn violate(&mut self, entry: Entry) {
        self.end(entry, |sending| {
            let exists = sending.exists();
            Now::Violated { exists }
        });
    }

    /// The peer reset its stream, which is done with that.
    pub(crate) fn reset_by_peer(&mut self, entry: Entry) {
        self.end(entry, |_| Now::Reset { done: true });
        match &mut self.place {
            Place::Held { now, .. } => *now = Now::Reset { done: true },
            Place::LetGo { .. } | Place::LetGoReset => self.place = Place::Gone,
            Place::Settled | Place::Gone => {}
        }
    }

    /// The session is over, and nothing more is written.
    pub(crate) fn over(&mut self, entry: Entry) {
        self.end(entry, |_| Now::Over);
        match &mut self.place {
            Place::Held { now, .. } => *now = Now::Over,
            Place::LetGo { writing } => *writing = false,
            Place::LetGoReset | Place::Settled | Place::Gone => {}
        }
    }

    /// This side lets go of it: all was taken, and given to be written. Whether its stream is to be
    /// ended, which one that was reset is not.
    pub(crate) fn let_go(&mut self) -> bool {
        let Place::Held { now, .. } = &self.place else {
            return false;
        };
        self.place = match now {
            Now::Reset { done: true } => Place::Gone,
            Now::Reset { done: false } => Place::LetGoReset,
            Now::Ended(Sending::Exists { writing, .. }) => Place::LetGo { writing: *writing },
            Now::Open(_)
            | Now::Ended(Sending::Unopened { .. })
            | Now::Violated { .. }
            | Now::Over => {
                return false;
            }
        };
        matches!(self.place, Place::LetGo { .. })
    }

    /// Portal says that its stream is done: that both sides ended it, or that it was reset. It has
    /// settled if neither side reset it, where the application `learns` of that.
    pub(crate) fn stream_done(&mut self, learns: bool) {
        match &mut self.place {
            Place::Held {
                now: Now::Reset { done },
                ..
            } => *done = true,
            Place::LetGo { .. } if learns => self.place = Place::Settled,
            Place::LetGo { .. } | Place::LetGoReset => self.place = Place::Gone,
            Place::Held { .. } | Place::Settled | Place::Gone => {}
        }
    }

    /// The reset of its stream, which this side found a violation in, is given to be carried out.
    /// Whether there is one.
    pub(crate) fn give_reset(&mut self) -> bool {
        let Place::Held { now, .. } = &mut self.place else {
            return false;
        };
        let due = matches!(now, Now::Violated { .. });
        if due {
            *now = Now::Reset { done: false };
        }
        due
    }

    /// The credit that the peer has yet to be told of, to be written.
    pub(crate) fn give_credit(&mut self) -> Option<Frame> {
        let open = self.open_mut()?;
        let pacing = open.pacing.as_mut()?;
        if let Sending::Exists { writing, .. } = &mut open.sending {
            *writing = true;
        }
        pacing.announced = pacing.granted;
        let total = pacing.granted;
        Some(Frame::Credit { total })
    }

    /// The next frame, to be written together with one that is being written.
    pub(crate) fn give_with_it(&mut self) -> Option<Frame> {
        match self.sending()? {
            Sending::Exists {
                frames,
                writing: true,
            } => frames.pop_front(),
            Sending::Exists { .. } | Sending::Unopened { .. } => None,
        }
    }

    /// What was given was written.
    pub(crate) fn written(&mut self) {
        if let Place::LetGo { writing } = &mut self.place {
            *writing = false;
        } else if let Some(Sending::Exists { writing, .. }) = self.sending() {
            *writing = false;
        }
    }

    /// The next frame, to be written. It makes the stream if there is none.
    pub(crate) fn give(&mut self) -> Option<Frame> {
        let sending = self.sending()?;
        if let Sending::Exists { frames, writing } = sending {
            let frame = frames.pop_front()?;
            *writing = true;
            return Some(frame);
        }
        let given = Sending::Exists {
            frames: std::mem::take(sending.frames()),
            writing: true,
        };
        match std::mem::replace(sending, given) {
            Sending::Unopened { opening, .. } => Some(opening),
            Sending::Exists { .. } => None,
        }
    }

    /// Whether the stream's next frame is wanted: no entry for a message of the peer's waits to be
    /// taken, or a message of the peer's is in progress; or the conversation has ended, and what
    /// still arrives is discarded.
    pub(crate) fn wants(&self) -> bool {
        let Place::Held { journal, now } = &self.place else {
            return false;
        };
        let Now::Open(open) = now else { return true };
        let theirs = |entry: &Entry| entry.message.as_ref().is_some_and(|m| m.by == Who::Peer);
        open.partial.is_some() || !journal.iter().any(theirs)
    }

    pub(crate) fn has_unwritten(&self) -> bool {
        match &self.place {
            Place::Held {
                now: Now::Open(Open { sending, .. }) | Now::Ended(sending),
                ..
            } => match sending {
                Sending::Unopened { .. } => true,
                Sending::Exists { frames, writing } => *writing || !frames.is_empty(),
            },
            Place::LetGo { writing } => *writing,
            Place::Held {
                now: Now::Violated { .. } | Now::Reset { .. } | Now::Over,
                ..
            }
            | Place::LetGoReset
            | Place::Settled
            | Place::Gone => false,
        }
    }

    /// What this side has to do for it.
    fn owes(&self) -> BTreeSet<Due> {
        let mut owes = BTreeSet::new();
        let Place::Held { journal, now } = &self.place else {
            return owes;
        };
        let taken = journal.is_empty();
        match now {
            Now::Open(Open {
                sending: Sending::Unopened { .. },
                ..
            })
            | Now::Ended(Sending::Unopened { .. })
            | Now::Violated { exists: false } => {
                owes.insert(Due::Stream);
            }
            Now::Open(open) => {
                if let Sending::Exists {
                    frames,
                    writing: false,
                } = &open.sending
                {
                    if !frames.is_empty() {
                        owes.insert(Due::Frame);
                    }
                    if open
                        .pacing
                        .as_ref()
                        .is_some_and(|p| p.granted > p.announced)
                    {
                        owes.insert(Due::Credit);
                    }
                }
            }
            Now::Ended(Sending::Exists { frames, writing }) => {
                if !frames.is_empty() {
                    if !writing {
                        owes.insert(Due::Frame);
                    }
                } else if taken {
                    owes.insert(Due::LetGo);
                }
            }
            Now::Violated { exists: true } => {
                owes.insert(Due::Reset);
            }
            Now::Reset { .. } => {
                if taken {
                    owes.insert(Due::LetGo);
                }
            }
            Now::Over => {}
        }
        owes
    }

    /// What others can see of it, by which they decide what to do.
    fn seen(&self) -> Seen {
        Seen {
            held: self.is_held(),
            gone: matches!(self.place, Place::Gone),
            over: matches!(self.place, Place::Held { now: Now::Over, .. }),
            open: self.open().map(|open| (open.state, open.has_credit())),
            wants: self.wants(),
            unwritten: self.has_unwritten(),
            entries: self.journal().map_or(0, VecDeque::len),
        }
    }

    /// The name of where it is, for the tests that hold the documentation to it.
    pub(crate) fn name(&self) -> &'static str {
        match &self.place {
            Place::Held { now, .. } => match now {
                Now::Open(open) if open.sending.exists() => "Open",
                Now::Open(_) => "Open, without a stream",
                Now::Ended(Sending::Exists { .. }) => "Ended",
                Now::Ended(Sending::Unopened { .. }) => "Ended, without a stream",
                Now::Violated { .. } => "Violated",
                Now::Reset { .. } => "Reset",
                Now::Over => "Over",
            },
            Place::LetGo { .. } => "Let go",
            Place::LetGoReset => "Let go, reset",
            Place::Settled => "Settled",
            Place::Gone => "Gone",
        }
    }
}

/// Every move that a conversation can make on this side, in one change. A build with debug
/// assertions checks each change against it; the explorer comes across every one, and the
/// documentation has the same list.
#[rustfmt::skip]
pub const MOVES: &[(&str, &str)] = &[
    ("New", "Open, without a stream"),
    ("New", "Open"),
    ("New", "Waiting"),
    ("Waiting", "Open"),
    ("Waiting", "Gone"),
    ("Open, without a stream", "Open"),
    ("Open, without a stream", "Ended, without a stream"),
    ("Open, without a stream", "Violated"),
    ("Open, without a stream", "Over"),
    ("Open", "Ended"),
    ("Open", "Violated"),
    ("Open", "Reset"),
    ("Open", "Over"),
    ("Ended, without a stream", "Ended"),
    ("Ended, without a stream", "Over"),
    ("Ended", "Let go"),
    ("Ended", "Reset"),
    ("Ended", "Over"),
    ("Violated", "Reset"),
    ("Violated", "Over"),
    ("Reset", "Let go, reset"),
    ("Reset", "Gone"),
    ("Reset", "Over"),
    ("Let go", "Settled"),
    ("Let go", "Gone"),
    ("Let go, reset", "Gone"),
    ("Settled", "Gone"),
];

fn is_move(from: &str, to: &str) -> bool {
    from == to || MOVES.contains(&(from, to))
}

/// What can be due for a conversation, in the order that it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Due {
    /// To reset its stream, which exists.
    Reset,
    /// To make its stream, with its opening or to reset it.
    Stream,
    /// To tell the peer of credit.
    Credit,
    /// To end the stream, or to let go of one that was reset.
    LetGo,
    /// To write a frame.
    Frame,
}

struct Seen {
    held: bool,
    /// Nothing is left of it.
    gone: bool,
    /// The session is, so what is left is taken without waiting.
    over: bool,
    open: Option<(usize, bool)>,
    wants: bool,
    unwritten: bool,
    entries: usize,
}

impl Seen {
    /// Whether someone has use for the change since `before`. Whoever gives something to write knows
    /// of it, so only that all was written is news.
    fn is_news(&self, before: &Self) -> bool {
        (self.held, self.gone, self.over) != (before.held, before.gone, before.over)
            || (self.open, self.wants, self.entries) != (before.open, before.wants, before.entries)
            || (before.unwritten && !self.unwritten)
    }
}

/// An opening of the peer's that waits while this side counts its kind at the limit, and the
/// frames of its stream given to the engine since.
#[derive(Clone, Debug)]
pub(crate) struct Waiting {
    pub id: ConversationId,
    pub kind: usize,
    pub frames: Vec<Frame>,
}

/// Every conversation that a side counts, and the peer's openings that wait.
#[derive(Clone, Debug)]
pub(crate) struct Conversations {
    all: BTreeMap<ConversationId, Conversation>,
    /// In the order they came.
    waiting: VecDeque<Waiting>,
    /// What is due for which conversation, in the order that it is done.
    due: BTreeSet<(Due, ConversationId)>,
    /// How many there are of each kind.
    counts: Vec<usize>,
    /// Those of which others see something else than when [`Conversations::take_changed`] was last
    /// called.
    changed: BTreeSet<ConversationId>,
    /// Those that have settled, in order, for the application to learn of.
    settled: VecDeque<ConversationId>,
    /// The kinds that one stopped counting in since [`Conversations::take_freed`] was last called.
    freed: BTreeSet<usize>,
}

impl Conversations {
    pub(crate) fn new(kinds: usize) -> Self {
        Self {
            all: BTreeMap::new(),
            waiting: VecDeque::new(),
            due: BTreeSet::new(),
            counts: vec![0; kinds],
            changed: BTreeSet::new(),
            settled: VecDeque::new(),
            freed: BTreeSet::new(),
        }
    }

    pub(crate) fn get(&self, id: ConversationId) -> Option<&Conversation> {
        self.all.get(&id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (ConversationId, &Conversation)> {
        self.all
            .iter()
            .map(|(id, conversation)| (*id, conversation))
    }

    pub(crate) fn ids(&self) -> Vec<ConversationId> {
        self.all.keys().copied().collect()
    }

    /// How many of a kind there are.
    pub(crate) fn count(&self, kind: usize) -> usize {
        self.counts[kind]
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty() && self.waiting.is_empty()
    }

    /// What is to be done next, and for which conversation.
    pub(crate) fn due(&self) -> Option<(Due, ConversationId)> {
        self.due.first().copied()
    }

    /// One begins that is `New`, or that was `Waiting`.
    pub(crate) fn insert(&mut self, id: ConversationId, from: &str, conversation: Conversation) {
        debug_assert!(is_move(from, conversation.name()), "{conversation:?}");
        self.counts[conversation.kind] += 1;
        self.file(id, &BTreeSet::new(), &conversation.owes());
        self.changed.insert(id);
        self.all.insert(id, conversation);
    }

    /// Changes a conversation, and works out what follows. None if there is none of this id.
    pub(crate) fn change<R>(
        &mut self,
        id: ConversationId,
        change: impl FnOnce(&mut Conversation) -> R,
    ) -> Option<R> {
        let conversation = self.all.get_mut(&id)?;
        let (owed, seen, from) = (
            conversation.owes(),
            conversation.seen(),
            conversation.name(),
        );
        let result = change(conversation);
        let (kind, now) = (conversation.kind, conversation.name());
        debug_assert!(is_move(from, now), "{from}: {conversation:?}");
        let owes = conversation.owes();
        if conversation.seen().is_news(&seen) {
            self.changed.insert(id);
        }
        let settles = matches!(conversation.place, Place::Settled) && from != now;
        if matches!(conversation.place, Place::Gone) {
            self.all.remove(&id);
            self.counts[kind] -= 1;
            self.freed.insert(kind);
        }
        if settles {
            self.settled.push_back(id);
        }
        self.file(id, &owed, &owes);
        Some(result)
    }

    /// The application learns of the next that settled, which is the last of it.
    pub(crate) fn take_settled(&mut self) -> Option<ConversationId> {
        let id = self.settled.pop_front()?;
        self.change(id, |c| c.place = Place::Gone);
        Some(id)
    }

    fn file(&mut self, id: ConversationId, before: &BTreeSet<Due>, now: &BTreeSet<Due>) {
        for &due in before.difference(now) {
            self.due.remove(&(due, id));
        }
        self.due
            .extend(now.difference(before).map(|&due| (due, id)));
    }

    /// An opening waits until its kind has room.
    pub(crate) fn wait(&mut self, waiting: Waiting) {
        self.waiting.push_back(waiting);
    }

    pub(crate) fn waits(&self, id: ConversationId) -> bool {
        self.waiting.iter().any(|waiting| waiting.id == id)
    }

    /// Keeps a frame for an opening that waits. Gives it back if the opening doesn't.
    pub(crate) fn keep(&mut self, id: ConversationId, frame: Frame) -> Option<Frame> {
        match self.waiting.iter_mut().find(|waiting| waiting.id == id) {
            Some(waiting) => {
                waiting.frames.push(frame);
                None
            }
            None => Some(frame),
        }
    }

    /// Takes the first opening that waits of which this holds.
    pub(crate) fn take_waiting(&mut self, is: impl Fn(&Self, &Waiting) -> bool) -> Option<Waiting> {
        let at = self.waiting.iter().position(|waiting| is(self, waiting))?;
        let waiting = self.waiting.remove(at)?;
        self.changed.insert(waiting.id);
        Some(waiting)
    }

    /// The openings that wait, which wait no more.
    pub(crate) fn drain_waiting(&mut self) -> Vec<ConversationId> {
        let ids: Vec<_> = self.waiting.drain(..).map(|waiting| waiting.id).collect();
        self.changed.extend(&ids);
        ids
    }

    pub(crate) fn take_changed(&mut self) -> BTreeSet<ConversationId> {
        std::mem::take(&mut self.changed)
    }

    pub(crate) fn has_changed(&self) -> bool {
        !self.changed.is_empty()
    }

    pub(crate) fn take_freed(&mut self) -> BTreeSet<usize> {
        std::mem::take(&mut self.freed)
    }
}
