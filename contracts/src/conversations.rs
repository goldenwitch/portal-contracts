// SPDX-License-Identifier: BUSL-1.1
//! The conversations that a side holds, and what follows from a change to one.
//!
//! Where a conversation is, is one value, [`Now`], which holds what there is at that point and
//! nothing else. The engine changes a conversation in one way, [`Conversations::change`]. What the
//! engine has to do for it next, and what others can see of it, are worked out from what it is
//! before and after, so neither can be forgotten. `design/what-is-done-next.md` has the picture.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::engine::{ConversationId, Entry, Frame, Who};

/// Where a conversation is on this side.
#[derive(Clone, Debug)]
pub(crate) enum Now {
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

/// A conversation that this side counts against its kind's limit.
#[derive(Clone, Debug)]
pub(crate) struct Conversation {
    pub kind: usize,
    pub place: Place,
}

#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "nearly every conversation is held"
)]
pub(crate) enum Place {
    /// It goes on, or the application has entries to take, or there is something to write.
    Held { journal: VecDeque<Entry>, now: Now },
    /// This side has ended its half, after a frame that may be `writing` yet, and Portal has yet to
    /// say that the stream is done.
    LetGo { writing: bool },
    /// The stream was reset, and Portal has yet to say that it is done.
    LetGoReset,
    /// It has settled, and the application has yet to learn of it.
    Settled,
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

    pub(crate) fn open_mut(&mut self) -> Option<&mut Open> {
        match &mut self.place {
            Place::Held {
                now: Now::Open(open),
                ..
            } => Some(open),
            _ => None,
        }
    }

    pub(crate) fn journal(&self) -> Option<&VecDeque<Entry>> {
        match &self.place {
            Place::Held { journal, .. } => Some(journal),
            Place::LetGo { .. } | Place::LetGoReset | Place::Settled => None,
        }
    }

    /// This side's half of the stream, where there can be something to write on it.
    pub(crate) fn sending(&mut self) -> Option<&mut Sending> {
        match &mut self.place {
            Place::Held {
                now: Now::Open(Open { sending, .. }) | Now::Ended(sending),
                ..
            } => Some(sending),
            _ => None,
        }
    }

    /// Enters a state of its machine, and goes on unless that is its `end`.
    pub(crate) fn enter(&mut self, to: usize, end: bool, entry: Entry) {
        let Some(open) = self.open_mut() else { return };
        open.state = to;
        if end {
            self.end(entry, Now::Ended);
        } else if let Place::Held { journal, .. } = &mut self.place {
            journal.push_back(entry);
        }
    }

    /// Ends it, if it goes on: `then` says what comes of what there was to write.
    pub(crate) fn end(&mut self, entry: Entry, then: impl FnOnce(Sending) -> Now) {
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

    /// The next frame to be written, which makes the stream if there is none.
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
            _ => false,
        }
    }

    /// What this side has to do for it.
    fn owes(&self) -> Owes {
        let Place::Held { journal, now } = &self.place else {
            return Owes::default();
        };
        let mut owes = Owes::default();
        let sending = match now {
            Now::Open(open) => Some(&open.sending),
            Now::Ended(sending) => Some(sending),
            Now::Violated { .. } | Now::Reset { .. } | Now::Over => None,
        };
        match sending {
            Some(Sending::Unopened { .. }) => owes[Due::Stream as usize] = true,
            Some(Sending::Exists { frames, writing }) => {
                owes[Due::Frame as usize] = !writing && !frames.is_empty();
                let credit = |p: &Pacing| p.granted > p.announced;
                let pacing = self.open().and_then(|open| open.pacing.as_ref());
                owes[Due::Credit as usize] = !writing && pacing.is_some_and(credit);
            }
            None => {}
        }
        let taken = journal.is_empty();
        match now {
            Now::Violated { exists: true } => owes[Due::Reset as usize] = true,
            Now::Violated { exists: false } => owes[Due::Stream as usize] = true,
            Now::Reset { .. } => owes[Due::LetGo as usize] = taken,
            Now::Ended(Sending::Exists { frames, .. }) => {
                owes[Due::LetGo as usize] = taken && frames.is_empty();
            }
            Now::Open(_) | Now::Ended(_) | Now::Over => {}
        }
        owes
    }

    /// What others can see of it, by which they decide what to do.
    fn seen(&self) -> Seen {
        Seen {
            held: matches!(self.place, Place::Held { .. }),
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
#[derive(Clone, Copy, Debug)]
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

/// Whether each of [`Due`] is.
type Owes = [bool; 5];

struct Seen {
    held: bool,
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
        (self.held, self.over, self.open) != (before.held, before.over, before.open)
            || (self.wants, self.entries) != (before.wants, before.entries)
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
    /// The conversations for which each of [`Due`] is due.
    due: [BTreeSet<ConversationId>; 5],
    /// How many there are of each kind.
    counts: Vec<usize>,
    /// Those of which others see something else than when [`Conversations::take_changed`] was last
    /// called.
    changed: BTreeSet<ConversationId>,
    /// The kinds that one stopped counting in since [`Conversations::take_freed`] was last called.
    freed: BTreeSet<usize>,
}

impl Conversations {
    pub(crate) fn new(kinds: usize) -> Self {
        Self {
            all: BTreeMap::new(),
            waiting: VecDeque::new(),
            due: Default::default(),
            counts: vec![0; kinds],
            changed: BTreeSet::new(),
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

    /// The first conversation for which this is due, or the first after another.
    pub(crate) fn due(&self, due: Due, after: Option<ConversationId>) -> Option<ConversationId> {
        use std::ops::Bound::{Excluded, Unbounded};
        let due = &self.due[due as usize];
        let next = after.and_then(|after| due.range((Excluded(after), Unbounded)).next());
        next.or_else(|| due.first()).copied()
    }

    pub(crate) fn has_due(&self) -> bool {
        self.due.iter().any(|due| !due.is_empty())
    }

    pub(crate) fn insert(&mut self, id: ConversationId, conversation: Conversation) {
        debug_assert!(is_move("New", conversation.name()), "{conversation:?}");
        self.counts[conversation.kind] += 1;
        self.file(id, Owes::default(), conversation.owes());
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
        debug_assert!(
            is_move(from, conversation.name()),
            "{from}: {conversation:?}"
        );
        let owes = conversation.owes();
        if conversation.seen().is_news(&seen) {
            self.changed.insert(id);
        }
        self.file(id, owed, owes);
        Some(result)
    }

    pub(crate) fn remove(&mut self, id: ConversationId) {
        if let Some(conversation) = self.all.remove(&id) {
            debug_assert!(is_move(conversation.name(), "Gone"), "{conversation:?}");
            self.counts[conversation.kind] -= 1;
            self.freed.insert(conversation.kind);
            self.file(id, conversation.owes(), Owes::default());
            self.changed.insert(id);
        }
    }

    fn file(&mut self, id: ConversationId, before: Owes, now: Owes) {
        for (due, (before, now)) in self.due.iter_mut().zip(before.into_iter().zip(now)) {
            if now && !before {
                due.insert(id);
            } else if before && !now {
                due.remove(&id);
            }
        }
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
