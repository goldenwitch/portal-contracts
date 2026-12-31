// SPDX-License-Identifier: BUSL-1.1
//! The conversation engine: one member's side of a session, held to a checked contract, with no
//! I/O. Each conversation travels on a stream of its own, and the session's own frames on this
//! side's control stream. Frames the peer sent go in through [`Engine::receive`], with what
//! became of the peer's half of a stream through [`Engine::peer_ended`] and
//! [`Engine::peer_reset`]; this side's moves go in through [`Engine::open`], [`Engine::send`],
//! and [`Engine::cancel`]; what to do on the streams comes out of [`Engine::transmit`], and what
//! each conversation did comes out of its journal.
//!
//! What runs an engine does this after each change:
//!
//! - It carries out what [`Engine::transmit`] gives, until that gives nothing, and calls
//!   [`Engine::written`] for each conversation's frame once it was written, or never will be:
//!   until then the conversation's next frame is held.
//! - It takes [`Engine::take_changed`] and [`Engine::take_freed`], which say whom to tell. The
//!   engine keeps both until they are taken.
//!
//! The engine reads a conversation's stream as its journal is taken: [`Engine::wants`] says
//! whether to give it the stream's next frame. A conversation counts against its kind's limit
//! until it has ended here, its journal has been taken, its half of the stream has been ended
//! or reset, and its stream is done, which [`Engine::done`] reports; and, in a kind whose
//! settling the application learns of, until the application has learned that it settled. An opening that arrives while this side counts its kind at the limit
//! waits, unread past its first frame, until one of them has been let go.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;

use contracts_check::{Contract, Field, FieldType, Machine, Session, Side};

pub use contracts_check::FRAGMENT;

use crate::conversations::{
    Conversation, Conversations, Due, Now, Open, Paced, Pacing, Partial, Place, Sending, Waiting,
};

/// Which member did something, from this side's view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Who {
    /// This side.
    Me,
    /// The peer.
    Peer,
}

/// A conversation, from this side's view: who opened it, and its number among the conversations
/// its opener opened. This side numbers the conversations it opens, upward from 0; the caller
/// numbers the peer's, upward from 0 in the order the peer opened their streams, and gives the
/// number with each of a stream's frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversationId {
    /// Who opened it.
    pub opener: Who,
    /// Its number among the conversations its opener opened.
    pub number: u64,
}

/// A stream of the session, as the engine names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stream {
    /// A side's control stream, which carries the session's own frames: this side's, going out,
    /// and the peer's, coming in.
    Control,
    /// The stream a conversation travels on.
    Conversation(ConversationId),
}

/// What one side sends the other on a stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// The start of a message of the stream's conversation. Its values follow, concatenated, in
    /// [`Frame::Part`]s; a message whose values total 0 bytes has none. The first frame on a
    /// conversation's stream is the message that opens it, which names its kind.
    Message {
        /// The kind of conversation this message opens, on the conversation's first message.
        opens: Option<String>,
        /// The message's label.
        label: String,
        /// The length of each of the message's values, one for each of its fields.
        lengths: Vec<u64>,
    },
    /// Part of the values of the message in progress: at most [`FRAGMENT`] bytes, and at least
    /// one.
    Part(Vec<u8>),
    /// The sender cancelled the conversation. It can follow part of a message, which the
    /// receiver then discards.
    Cancel {
        /// Why.
        reason: Vec<u8>,
    },
    /// The pacing side grants the paced side credit: the paced side may send messages up to
    /// this total, counted from the conversation's first.
    Credit {
        /// The total number of messages the paced side may send in the conversation.
        total: u64,
    },
    /// On a control stream: the sender has closed. It opens no more conversations, and lets
    /// those open end. Streams are not ordered with one another, so it says how many
    /// conversations the sender opened, some of which may arrive after it.
    Close {
        /// How many conversations the sender opened.
        opened: u64,
    },
    /// On a control stream: the sender found a violation no single conversation answers for,
    /// and has ended the session.
    Fatal,
}

/// What this side does on the session's streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    /// Write a frame on a stream. The first frame for a conversation this side opened is the
    /// one that opens its stream.
    Frame(Stream, Frame),
    /// End this side's half of a conversation's stream, and let the stream go: what of the
    /// peer's half still arrives is discarded.
    Finish(ConversationId),
    /// Reset a conversation's stream with the code the specification gives violations, 1.
    Reset(ConversationId),
    /// Close the session.
    CloseSession,
}

/// A message a conversation carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    /// Who sent it.
    pub by: Who,
    /// Its label.
    pub label: String,
    /// Its values, one for each of its fields.
    pub values: Vec<Vec<u8>>,
}

/// Where a journal entry says a conversation went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    /// A state of the conversation's machine, by number. The state no message leaves is the
    /// kind's end.
    State(usize),
    /// The conversation was cancelled.
    Cancelled {
        /// Who cancelled it.
        by: Who,
        /// Why.
        reason: Vec<u8>,
    },
    /// The conversation ended as a violation of the contract.
    Violation {
        /// Who found the violation.
        found_by: Who,
    },
    /// The session ended with the conversation open.
    Lost,
}

/// An entry in a conversation's journal: where the conversation went, and the message that
/// took it there, if a message did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Where it went.
    pub to: Position,
    /// The message that took it there.
    pub message: Option<Sent>,
}

/// Why this side could not do what it asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The contract has no kind of conversation of this name.
    UnknownKind(String),
    /// This side does not send first in conversations of this kind, so it cannot open one.
    NotOpener(String),
    /// The message is not one that can open a conversation of this kind, so none was opened.
    NotFirst {
        /// The kind of conversation.
        kind: String,
        /// The message's label.
        label: String,
    },
    /// The opening message's values do not match its fields, in their number or with a value
    /// its field does not allow, so none was opened.
    OpeningDoesNotMatch {
        /// The kind of conversation.
        kind: String,
        /// The message's label.
        label: String,
    },
    /// No conversation has this id.
    UnknownConversation(ConversationId),
    /// The conversation has ended.
    Ended(ConversationId),
    /// This side has closed, so it opens no more conversations.
    Closed,
    /// The session has ended.
    SessionOver,
    /// The message was not one the conversation's position allows, so the conversation has
    /// ended as a violation found by this side.
    Violated(ConversationId),
    /// The peer has granted no credit for another message in this conversation yet; nothing was
    /// sent.
    NoCredit(ConversationId),
    /// This side does not pace the peer's messages in this conversation, so it grants no credit.
    NotPaced(ConversationId),
    /// The contract does not let this side cancel this conversation; nothing was sent.
    MayNotCancel(ConversationId),
    /// The reason is not text of at most the bytes the contract lets this side give; nothing
    /// was sent.
    ReasonDoesNotMatch(ConversationId),
    /// The values do not match the message's fields, in their number or with a value its field
    /// does not allow; nothing was sent.
    ValuesDoNotMatch(ConversationId),
    /// As many conversations of this kind are open as the contract allows; none was opened.
    AtLimit(String),
    /// This side has opened as many streams as its session allows over its life; none was
    /// opened.
    OutOfStreams,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKind(kind) => write!(f, "the contract has no kind `{kind}`"),
            Self::NotOpener(kind) => write!(f, "this side does not open conversations of `{kind}`"),
            Self::NotFirst { kind, label } => {
                write!(f, "`{label}` cannot open a conversation of `{kind}`")
            }
            Self::OpeningDoesNotMatch { kind, label } => write!(
                f,
                "the values do not match `{label}`'s fields, so no conversation of `{kind}` opened"
            ),
            Self::UnknownConversation(id) => write!(f, "no conversation is {id:?}"),
            Self::Ended(id) => write!(f, "conversation {id:?} has ended"),
            Self::Closed => f.write_str("this side has closed"),
            Self::SessionOver => f.write_str("the session has ended"),
            Self::Violated(id) => {
                write!(
                    f,
                    "conversation {id:?} did not allow that message, and has ended"
                )
            }
            Self::NoCredit(id) => write!(f, "conversation {id:?} has no credit for a message"),
            Self::NotPaced(id) => {
                write!(f, "this side does not pace the peer in conversation {id:?}")
            }
            Self::MayNotCancel(id) => write!(f, "this side may not cancel conversation {id:?}"),
            Self::ReasonDoesNotMatch(id) => {
                write!(
                    f,
                    "the reason is not text the contract lets conversation {id:?} be cancelled with"
                )
            }
            Self::ValuesDoNotMatch(id) => {
                write!(
                    f,
                    "the values do not match the message's fields in conversation {id:?}"
                )
            }
            Self::AtLimit(kind) => {
                write!(f, "as many conversations of `{kind}` are open as may be")
            }
            Self::OutOfStreams => {
                f.write_str("this side has opened as many streams as its session allows")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// What the peer did that no single conversation can answer for, which ends the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionViolation {
    /// A stream of the peer's began with a frame other than a message that opens a conversation.
    NotOpened(ConversationId),
    /// A message opened a conversation of a kind the contract does not have.
    UnknownKind(String),
    /// A message opened a conversation of a kind whose first message is not the peer's to send.
    NotOpener(String),
    /// A message opened a conversation past the number the peer's close said it opened.
    OpenedAfterClose(ConversationId),
    /// The peer's control stream carried a frame of a conversation's.
    ConversationFrameOnControl,
    /// The peer sent a second close.
    SecondClose,
    /// The peer's control stream carried bytes that do not read as frames.
    UnreadableControl,
    /// The peer ended its control stream before sending its close.
    ControlEndedBeforeClose,
}

impl fmt::Display for SessionViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOpened(id) => {
                write!(
                    f,
                    "the peer's stream for {id:?} did not open a conversation"
                )
            }
            Self::UnknownKind(kind) => {
                write!(f, "a conversation of an unknown kind `{kind}` was opened")
            }
            Self::NotOpener(kind) => {
                write!(
                    f,
                    "a conversation of `{kind}` was opened by the side that does not send first"
                )
            }
            Self::OpenedAfterClose(id) => {
                write!(f, "a conversation was opened after the peer closed, {id:?}")
            }
            Self::SecondClose => f.write_str("the peer closed twice"),
            Self::ConversationFrameOnControl => {
                f.write_str("the peer's control stream carried a conversation's frame")
            }
            Self::UnreadableControl => f.write_str("the peer's control stream was unreadable"),
            Self::ControlEndedBeforeClose => {
                f.write_str("the peer's control stream ended before its close")
            }
        }
    }
}

impl std::error::Error for SessionViolation {}

/// Who grants the credit for the peer's messages in a kind of conversation this side paces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granting {
    /// The engine grants as the journal's entries for the peer's messages are taken, up to the
    /// kind's credit window. This is the default.
    Library,
    /// The application grants, through [`Engine::grant`].
    Application,
}

/// What it means for a conversation that its stream is done.
enum Done {
    NotLetGo,
    LetGo,
    Settles,
}

/// One member's side of a session.
#[derive(Clone, Debug)]
pub struct Engine {
    contract: Contract,
    me: Side,
    conversations: Conversations,
    /// The next number this side gives a conversation it opens.
    next_mine: u64,
    /// Every conversation of the peer's numbered below this has arrived.
    peer_below: u64,
    /// The numbers of the peer's conversations that arrived, at and above `peer_below`.
    peer_seen: BTreeSet<u64>,
    /// Frames for this side's control stream not yet written.
    control: VecDeque<Frame>,
    /// What this side does once the session has ended as a violation, done before anything
    /// else.
    last: VecDeque<Out>,
    /// The kinds of conversation whose credit the application grants.
    granted_by_application: BTreeSet<usize>,
    /// The conversation whose frame was written last, so that the next write goes to the one
    /// after it.
    cursor: Option<ConversationId>,
    closed: bool,
    /// How many conversations the peer opened, once its close said.
    peer_closed: Option<u64>,
    session_closed: bool,
    over: bool,
    /// How many streams this side can open for conversations over the session's life.
    conversation_streams: u64,
    /// The kinds whose conversations' settling the application learns of.
    settling: BTreeSet<usize>,
    /// Conversations that have settled, in order, for the application to learn of.
    settled: VecDeque<ConversationId>,
}

impl Engine {
    /// An engine for side `me` of `contract`.
    #[must_use]
    pub fn new(contract: Contract, me: Side) -> Self {
        Self {
            conversations: Conversations::new(contract.kinds().len()),
            contract,
            me,
            next_mine: 0,
            peer_below: 0,
            peer_seen: BTreeSet::new(),
            control: VecDeque::new(),
            last: VecDeque::new(),
            granted_by_application: BTreeSet::new(),
            cursor: None,
            closed: false,
            peer_closed: None,
            session_closed: false,
            over: false,
            conversation_streams: u64::MAX,
            settling: BTreeSet::new(),
            settled: VecDeque::new(),
        }
    }

    /// Whether each value matches its field of the message: one the field's type and size
    /// allow.
    fn matches(&self, label: &str, values: &[Vec<u8>]) -> bool {
        self.contract.message(label).is_some_and(|message| {
            message.fields.len() == values.len()
                && message
                    .fields
                    .iter()
                    .zip(values)
                    .all(|(field, value)| field.matches(value))
        })
    }

    /// Lets the application learn when conversations of `kind` settle ([`Engine::settled`]). A
    /// conversation of the kind then counts against its limit until the application has learned
    /// of it, or it ends without settling.
    ///
    /// # Errors
    ///
    /// A kind the contract does not have is refused.
    pub fn learn_settled(&mut self, kind: &str) -> Result<(), Refusal> {
        let index = self
            .kind_index(kind)
            .ok_or_else(|| Refusal::UnknownKind(kind.to_owned()))?;
        self.settling.insert(index);
        Ok(())
    }

    /// The next conversation to have settled, of the kinds the application learns of: its
    /// stream is done, and neither side reset it. Each side then has ended the conversation and
    /// taken its journal, so the peer has taken the end of the conversation from its journal.
    pub fn settled(&mut self) -> Option<ConversationId> {
        let id = self.settled.pop_front()?;
        self.conversations.remove(id);
        self.admit_waiting();
        Some(id)
    }

    /// Gives the engine its community's `[session]` settings, so that it refuses to open a
    /// conversation once this side has opened `stream_total` streams, its control stream among
    /// them. Until it is given them, it sets no such number.
    pub fn set_session(&mut self, session: &Session) {
        self.conversation_streams = session.stream_total.saturating_sub(1);
    }

    /// The contract this engine holds the session to.
    #[must_use]
    pub fn contract(&self) -> &Contract {
        &self.contract
    }

    fn who(&self, side: Side) -> Who {
        if side == self.me { Who::Me } else { Who::Peer }
    }

    /// Whether this side has given a conversation this id, or a conversation of the peer's with
    /// it has arrived.
    fn given(&self, id: ConversationId) -> bool {
        match id.opener {
            Who::Me => id.number < self.next_mine,
            Who::Peer => id.number < self.peer_below || self.peer_seen.contains(&id.number),
        }
    }

    /// A conversation of the peer's arrived.
    fn seen(&mut self, number: u64) {
        self.peer_seen.insert(number);
        while self.peer_seen.remove(&self.peer_below) {
            self.peer_below += 1;
        }
    }

    /// The conversation of this id that goes on, and its machine.
    fn live(&self, id: ConversationId) -> Result<(&Machine, &Open), Refusal> {
        let conversation = self.conversations.get(id);
        match conversation.and_then(|c| Some((self.machine(c), c.open()?))) {
            Some(live) => Ok(live),
            None if self.given(id) => Err(Refusal::Ended(id)),
            None => Err(Refusal::UnknownConversation(id)),
        }
    }

    fn machine(&self, conversation: &Conversation) -> &Machine {
        &self.contract.kinds()[conversation.kind]
    }

    /// The other side.
    fn peer_side(&self) -> Side {
        self.me.other()
    }

    /// A conversation of a kind, with the credit each side starts with.
    fn fresh(&self, kind: usize, state: usize, sending: Sending) -> Open {
        let machine = &self.contract.kinds()[kind];
        let paced = machine.pace(self.me).map(|window| Paced {
            window: window.into(),
            sent: 0,
            total: window.into(),
        });
        let pacing = machine.pace(self.peer_side()).map(|window| Pacing {
            window: window.into(),
            received: 0,
            consumed: 0,
            granted: window.into(),
            announced: window.into(),
        });
        Open {
            state,
            paced,
            pacing,
            partial: None,
            sending,
        }
    }

    /// Whether this side counts as many conversations of a kind as its limit allows. A
    /// conversation counts for as long as the engine holds it: until it has ended here, its
    /// journal has been taken, its half of the stream has been ended or reset, and its stream is
    /// done; and, in a kind whose settling the application learns of, until the application has
    /// learned that it settled. A reset makes a stream done at once, so counting only to done
    /// would let a peer that answers and resets keep its answers held past the limit.
    fn at_limit(&self, kind: usize) -> bool {
        self.conversations.count(kind) >= self.contract.kinds()[kind].limit() as usize
    }

    /// The conversations of which something that this engine tells differs since the last call: an
    /// entry was added or taken, it is this side's move, more of its stream is wanted or no more
    /// is, all there was is written, or it was taken or let go. The engine keeps them until this is
    /// called, so a caller calls it as it goes.
    pub fn take_changed(&mut self) -> BTreeSet<ConversationId> {
        self.conversations.take_changed()
    }

    /// Every conversation the engine holds.
    #[must_use]
    pub fn held_ids(&self) -> Vec<ConversationId> {
        self.conversations.ids()
    }

    /// Whether this side can still open conversations: it has not closed, and the session goes on.
    #[must_use]
    pub fn takes_openings(&self) -> bool {
        !self.closed && !self.over
    }

    /// Whether [`Engine::take_changed`] would give any.
    #[must_use]
    pub fn has_changed(&self) -> bool {
        self.conversations.has_changed()
    }

    /// Whether [`Engine::transmit`] has something to do for a conversation, for which it may have
    /// nothing to give.
    #[must_use]
    pub fn has_due(&self) -> bool {
        self.conversations.has_due()
    }

    /// The names of the kinds that a conversation stopped counting in since the last call, which
    /// leaves room in them.
    pub fn take_freed(&mut self) -> Vec<String> {
        let name = |kind: usize| self.contract.kinds()[kind].name().to_owned();
        let freed = self.conversations.take_freed();
        freed.into_iter().map(name).collect()
    }

    /// Where a conversation is on this side, by the name that `design/what-is-done-next.md` gives
    /// it: for the tests that hold the two to each other.
    #[doc(hidden)]
    #[must_use]
    pub fn place(&self, id: ConversationId) -> &'static str {
        match self.conversations.get(id) {
            Some(conversation) => conversation.name(),
            None if self.conversations.waits(id) => "Waiting",
            None if self.given(id) => "Gone",
            None => "New",
        }
    }

    fn kind_index(&self, kind: &str) -> Option<usize> {
        self.contract
            .kinds()
            .iter()
            .position(|machine| machine.name() == kind)
    }

    /// Says who grants the credit for the peer's messages in conversations of `kind`.
    ///
    /// # Errors
    ///
    /// Refuses a kind the contract does not have.
    pub fn set_granting(&mut self, kind: &str, granting: Granting) -> Result<(), Refusal> {
        let index = self
            .kind_index(kind)
            .ok_or_else(|| Refusal::UnknownKind(kind.to_owned()))?;
        match granting {
            Granting::Library => self.granted_by_application.remove(&index),
            Granting::Application => self.granted_by_application.insert(index),
        };
        Ok(())
    }

    /// Grants the peer credit for up to `count` more messages in a conversation this side paces,
    /// within the kind's credit window beyond the peer's messages whose entries have been taken from the
    /// journal. Returns how many it granted.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over, the conversation is unknown or has ended, or this side
    /// does not pace the peer in it.
    pub fn grant(&mut self, id: ConversationId, count: u64) -> Result<u64, Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        self.live(id)?;
        let grant = |c: &mut Conversation| {
            let pacing = c.open_mut()?.pacing.as_mut()?;
            let most = pacing.consumed + pacing.window;
            let granted = count.min(most.saturating_sub(pacing.granted));
            pacing.granted += granted;
            Some(granted)
        };
        let granted = self.conversations.change(id, grant).flatten();
        granted.ok_or(Refusal::NotPaced(id))
    }

    /// Opens a conversation of `kind` by sending its first message.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over, this side has closed, the contract has no such kind,
    /// this side does not send first in it, as many of the kind are open as its limit allows, or
    /// the message is not one its first state allows, or its values do not match its fields; in
    /// each case no conversation is opened.
    pub fn open(
        &mut self,
        kind: &str,
        label: &str,
        values: Vec<Vec<u8>>,
    ) -> Result<ConversationId, Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        if self.closed {
            return Err(Refusal::Closed);
        }
        let index = self
            .kind_index(kind)
            .ok_or_else(|| Refusal::UnknownKind(kind.to_owned()))?;
        let machine = &self.contract.kinds()[index];
        if machine.states()[0].sender().map(|side| self.who(side)) != Some(Who::Me) {
            return Err(Refusal::NotOpener(kind.to_owned()));
        }
        if self.at_limit(index) {
            return Err(Refusal::AtLimit(kind.to_owned()));
        }
        // A conversation counted in this side's close is one the peer waits for, so it opens
        // only where Portal will give it a stream.
        if self.next_mine >= self.conversation_streams {
            return Err(Refusal::OutOfStreams);
        }
        let Some(to) = machine.step(0, label) else {
            return Err(Refusal::NotFirst {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        };
        if !self.matches(label, &values) {
            return Err(Refusal::OpeningDoesNotMatch {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        }
        let id = ConversationId {
            opener: Who::Me,
            number: self.next_mine,
        };
        self.next_mine += 1;
        let mut frames = message(Some(kind.to_owned()), label, &values);
        let sending = Sending::Unopened {
            opening: frames.pop_front().expect("a message has a first frame"),
            rest: frames,
        };
        let mut open = self.fresh(index, 0, sending);
        // A credit window is at least one message, so the first is within the credit.
        if let Some(paced) = &mut open.paced {
            paced.sent = 1;
        }
        self.conversations
            .insert(id, Conversation::new(index, open));
        self.advance(id, to, Who::Me, label.to_owned(), values);
        Ok(id)
    }

    /// The state a message leads to from `from`, if `from` allows it and a value of each of its
    /// lengths can match its field.
    fn allowed(
        &self,
        machine: &Machine,
        from: usize,
        label: &str,
        lengths: &[u64],
    ) -> Option<usize> {
        let to = machine.step(from, label)?;
        self.lengths_can_match(label, lengths).then_some(to)
    }

    /// Whether a value of each of these lengths can match its field of the message, which is
    /// known from a message's lengths, before its values arrive.
    fn lengths_can_match(&self, label: &str, lengths: &[u64]) -> bool {
        self.contract.message(label).is_some_and(|message| {
            message.fields.len() == lengths.len()
                && message
                    .fields
                    .iter()
                    .zip(lengths)
                    .all(|(field, &length)| field.allows_length(length))
        })
    }

    /// Sends a message in a conversation where it is this side's move.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over or the conversation is unknown or has ended, and, with
    /// nothing sent, when the values do not match the message's fields, or when the peer paces this
    /// side and has granted no credit for the message. When the message is not one the
    /// conversation's state allows, including when this side does not send in that state, the
    /// conversation ends as a violation this side found, the peer is told, and the refusal says
    /// so.
    pub fn send(
        &mut self,
        id: ConversationId,
        label: &str,
        values: Vec<Vec<u8>>,
    ) -> Result<(), Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        let (machine, open) = self.live(id)?;
        let state = &machine.states()[open.state];
        let mine = state.sender().map(|side| self.who(side)) == Some(Who::Me);
        let to = if mine {
            machine.step(open.state, label)
        } else {
            None
        };
        let has_credit = open.has_credit();
        let Some(to) = to else {
            self.violate(id);
            return Err(Refusal::Violated(id));
        };
        // Values that do not match are the application's mistake, caught before anything leaves.
        if !self.matches(label, &values) {
            return Err(Refusal::ValuesDoNotMatch(id));
        }
        if !has_credit {
            return Err(Refusal::NoCredit(id));
        }
        let frames = message(None, label, &values);
        self.conversations.change(id, |c| {
            if let Some(open) = c.open_mut() {
                if let Some(paced) = &mut open.paced {
                    paced.sent += 1;
                }
                open.sending.frames().extend(frames);
            }
        });
        self.advance(id, to, Who::Me, label.to_owned(), values);
        Ok(())
    }

    /// Abandons an open conversation this side cannot keep to: it ends as a violation this
    /// side found, and its stream is reset, as for a message its state does not allow. An
    /// application that may cancel the conversation cancels it instead, which tells the peer
    /// why.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over, or the conversation is unknown or has ended.
    pub fn abandon(&mut self, id: ConversationId) -> Result<(), Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        self.live(id)?;
        self.violate(id);
        Ok(())
    }

    /// Cancels an open conversation, and tells the peer why. A message of this side's whose
    /// frames have not all been written when it cancels is cut after its last part written,
    /// which the peer then discards; a message none of whose frames was written is not sent,
    /// unless it opens the conversation, whose first frame is sent so that the stream names the
    /// conversation's kind.
    ///
    /// # Errors
    ///
    /// Refuses, with nothing sent, when the session is over, the conversation is unknown or has
    /// ended, the contract does not let this side cancel it, or the reason is longer than the
    /// contract allows.
    pub fn cancel(&mut self, id: ConversationId, reason: Vec<u8>) -> Result<(), Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        let (machine, _) = self.live(id)?;
        let most = machine.cancel(self.me).ok_or(Refusal::MayNotCancel(id))?;
        if !reason_matches(most, &reason) {
            return Err(Refusal::ReasonDoesNotMatch(id));
        }
        let to = Position::Cancelled {
            by: Who::Me,
            reason: reason.clone(),
        };
        self.end(id, to, |mut sending| {
            // An opening that has yet to be written still is, so that the stream names its kind.
            let frames = sending.frames();
            frames.clear();
            frames.push_back(Frame::Cancel { reason });
            Now::Ended(sending)
        });
        Ok(())
    }

    /// Closes this side: it opens no more conversations, those open go on to their
    /// ends, and the peer is told.
    pub fn close(&mut self) {
        if self.closed || self.over {
            return;
        }
        self.closed = true;
        self.control.push_back(Frame::Close {
            opened: self.next_mine,
        });
    }

    /// Whether the session has finished: both sides have closed, every conversation the peer
    /// opened has arrived, and the engine holds no conversation; or the session has ended.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.over || self.quiet()
    }

    /// Both sides have closed, every conversation the peer opened has arrived, and the engine
    /// holds no conversation.
    fn quiet(&self) -> bool {
        self.closed
            && self
                .peer_closed
                .is_some_and(|opened| self.peer_below >= opened)
            && self.conversations.is_empty()
    }

    /// The session is over: each conversation still open ends so, and nothing more is written.
    fn all_over(&mut self, to: &Position) {
        for id in self.conversations.ids() {
            self.end(id, to.clone(), |_| Now::Over);
            self.conversations.change(id, |c| match &mut c.place {
                Place::Held { now, .. } => *now = Now::Over,
                Place::LetGo { writing } => *writing = false,
                Place::LetGoReset | Place::Settled => {}
            });
        }
        self.conversations.drain_waiting();
        self.control.clear();
        self.over = true;
    }

    /// Ends the session: each conversation still open ends as lost. The caller gives the engine
    /// the frames that had reached this side before it calls this, so that each conversation
    /// takes the whole messages that reached it; a message whose values had not all arrived is
    /// discarded.
    pub fn lose(&mut self) {
        if !self.over {
            self.all_over(&Position::Lost);
        }
    }

    /// Takes a frame the peer sent on a stream: its control stream, or a conversation's. A
    /// frame on a stream of the peer's that the engine has not seen opens a conversation.
    ///
    /// A frame a conversation's position does not allow ends that conversation as a violation
    /// this side found, and the peer is told. A frame for a conversation that has ended on this
    /// side is dropped: it may have crossed this side's end on its way.
    ///
    /// A [`Frame::Fatal`] ends the session: each open conversation ends as a violation the peer
    /// found.
    ///
    /// # Errors
    ///
    /// When the frame is one no conversation can answer for, the session ends: each open
    /// conversation ends as a violation this side found, the peer is told, and the problem is
    /// returned.
    pub fn receive(&mut self, stream: Stream, frame: Frame) -> Result<(), SessionViolation> {
        if self.over {
            return Ok(());
        }
        let result = match stream {
            Stream::Control => self.take_control(frame),
            Stream::Conversation(id) => self.take(id, frame),
        };
        if result.is_err() {
            self.fatal(Who::Me);
        }
        result
    }

    /// The bytes of a stream did not read as frames. On a conversation's stream, the
    /// conversation ends as a violation this side found.
    ///
    /// # Errors
    ///
    /// On the control stream, or on a stream of the peer's that has not opened a conversation,
    /// the session ends as [`Engine::receive`] says for a violation of the session.
    pub fn unreadable(&mut self, stream: Stream) -> Result<(), SessionViolation> {
        if self.over {
            return Ok(());
        }
        let problem = match stream {
            Stream::Control => SessionViolation::UnreadableControl,
            Stream::Conversation(id) if self.conversations.get(id).is_some() => {
                self.violate(id);
                return Ok(());
            }
            Stream::Conversation(id) => {
                if self
                    .conversations
                    .take_waiting(|_, waiting| waiting.id == id)
                    .is_some()
                {
                    // The opening is no longer the peer's to take: answer its stream with a
                    // reset, as for a conversation's violation.
                    self.last.push_back(Out::Reset(id));
                    return Ok(());
                }
                SessionViolation::NotOpened(id)
            }
        };
        self.fatal(Who::Me);
        Err(problem)
    }

    /// The peer ended its half of its control stream. A peer that has closed has nothing more to
    /// say on it.
    ///
    /// # Errors
    ///
    /// Ending it before the peer's close leaves this side unable to learn how many conversations
    /// the peer opened, so it is a violation of the session, which ends as [`Engine::receive`]
    /// says.
    pub fn control_ended(&mut self) -> Result<(), SessionViolation> {
        if self.over || self.peer_closed.is_some() {
            return Ok(());
        }
        self.fatal(Who::Me);
        Err(SessionViolation::ControlEndedBeforeClose)
    }

    /// The peer ended its half of a conversation's stream. A conversation that is open here
    /// then cannot go on, so it ends as a violation this side found. A stream of the peer's
    /// ended before its first frame has arrived, and holds no conversation.
    ///
    /// # Errors
    ///
    /// A stream of the peer's past what its close allows is a violation of the session.
    pub fn peer_ended(&mut self, id: ConversationId) -> Result<(), SessionViolation> {
        if self.over {
            return Ok(());
        }
        self.violate(id);
        self.arrived_empty(id)
    }

    /// The peer reset a conversation's stream. A conversation that is open here ends at once, as
    /// a violation the peer found, and what of the stream was read and not yet given to it is
    /// dropped. A stream of the peer's reset before its first frame has arrived, and holds no
    /// conversation; an opening that waits is dropped.
    ///
    /// # Errors
    ///
    /// A stream of the peer's past what its close allows is a violation of the session.
    pub fn peer_reset(&mut self, id: ConversationId) -> Result<(), SessionViolation> {
        if self.over {
            return Ok(());
        }
        let waited = self
            .conversations
            .take_waiting(|_, waiting| waiting.id == id);
        if waited.is_some() {
            // Its stream holds nothing of this side's to end, but the caller holds the stream.
            self.last.push_back(Out::Finish(id));
            return Ok(());
        }
        // A reset makes the stream done at once; Portal has nothing more to report of it.
        let found_by = Who::Peer;
        self.end(id, Position::Violation { found_by }, |_| Now::Reset {
            done: true,
        });
        let let_go = self.conversations.change(id, |c| match &mut c.place {
            Place::Held { now, .. } => {
                *now = Now::Reset { done: true };
                false
            }
            Place::LetGo { .. } | Place::LetGoReset => true,
            Place::Settled => false,
        });
        if let_go == Some(true) {
            self.gone(id);
        }
        self.arrived_empty(id)
    }

    /// A stream of the peer's that ended or was reset before its first frame: it has arrived,
    /// so a close that counts it can be met, and it holds no conversation.
    fn arrived_empty(&mut self, id: ConversationId) -> Result<(), SessionViolation> {
        if id.opener == Who::Me || self.given(id) {
            return Ok(());
        }
        if self.peer_closed.is_some_and(|opened| id.number >= opened) {
            let problem = SessionViolation::OpenedAfterClose(id);
            self.fatal(Who::Me);
            return Err(problem);
        }
        self.seen(id.number);
        // No conversation will end this side's half, so it is ended here: a stream left open
        // keeps the session from ending.
        self.last.push_back(Out::Finish(id));
        Ok(())
    }

    /// Whether this side has frames of a conversation it has not yet written, one that is being
    /// written among them.
    #[must_use]
    pub fn has_unwritten(&self, id: ConversationId) -> bool {
        self.conversations
            .get(id)
            .is_some_and(Conversation::has_unwritten)
    }

    /// The stream of a conversation is done, as Portal reports. Once the conversation has been
    /// let go here, it stops counting against its kind's limit, or, where the application learns
    /// of its kind's settling and neither side reset the stream, it has settled.
    pub fn done(&mut self, id: ConversationId) {
        let settling = &self.settling;
        let done = self.conversations.change(id, |c| match &mut c.place {
            Place::Held {
                now: Now::Reset { done },
                ..
            } => {
                *done = true;
                Done::NotLetGo
            }
            Place::LetGo { .. } if settling.contains(&c.kind) => {
                c.place = Place::Settled;
                Done::Settles
            }
            Place::LetGo { .. } | Place::LetGoReset => Done::LetGo,
            // Portal says so of a stream that both sides ended, or that was reset.
            Place::Held { .. } | Place::Settled => Done::NotLetGo,
        });
        match done {
            Some(Done::Settles) => self.settled.push_back(id),
            Some(Done::LetGo) => self.gone(id),
            Some(Done::NotLetGo) | None => {}
        }
    }

    /// A conversation stops counting, which leaves room for an opening that waits.
    fn gone(&mut self, id: ConversationId) {
        self.conversations.remove(id);
        self.admit_waiting();
    }

    /// Whether to give the engine the next frame of a conversation's stream: the stream's
    /// conversation has not ended here, and its journal holds no entry for a message of the
    /// peer's, or a message of the peer's is in progress; or it has ended, and what still
    /// arrives is discarded. An opening that waits for its kind's count to fall is read no
    /// further until it is taken.
    #[must_use]
    pub fn wants(&self, id: ConversationId) -> bool {
        self.conversations.get(id).is_some_and(Conversation::wants)
    }

    /// Whether to give the engine `frame`, the next frame of a conversation's stream: where
    /// [`Engine::wants`] says so, or where the frame is a `Credit` for a conversation this side
    /// has taken. A credit does not wait behind a message of the peer's the application has yet
    /// to take, or a paced side could wait for credit while its peer waits for it.
    #[must_use]
    pub fn wants_frame(&self, id: ConversationId, frame: &Frame) -> bool {
        self.wants(id) || (matches!(frame, Frame::Credit { .. }) && self.reads(id))
    }

    /// Whether a conversation's stream is still read.
    fn reads(&self, id: ConversationId) -> bool {
        let conversation = self.conversations.get(id);
        conversation.is_some_and(|c| matches!(c.place, Place::Held { .. }))
    }

    /// Whether the engine still holds anything for a conversation's stream: the conversation,
    /// until it has been let go here, or an opening that waits. Once it does not, the stream is
    /// read no further, and what was read of it ahead can be let go.
    #[must_use]
    pub fn holds(&self, id: ConversationId) -> bool {
        self.reads(id) || self.conversations.waits(id)
    }

    /// Ends the session as a violation found by `found_by`.
    fn fatal(&mut self, found_by: Who) {
        if found_by == Who::Me {
            self.last
                .push_back(Out::Frame(Stream::Control, Frame::Fatal));
        }
        // Portal's close lets open streams carry on, so each side resets what it holds: a stream
        // left open would keep the session from ending.
        let streams = self.conversations.iter().filter(|(_, c)| match &c.place {
            Place::Held { now, .. } => match now {
                Now::Open(Open { sending, .. }) | Now::Ended(sending) => sending.exists(),
                Now::Violated { exists } => *exists,
                Now::Reset { .. } | Now::Over => false,
            },
            Place::LetGo { .. } | Place::LetGoReset | Place::Settled => false,
        });
        let resets: Vec<_> = streams.map(|(id, _)| Out::Reset(id)).collect();
        self.last.extend(resets);
        let waiting = self.conversations.drain_waiting();
        self.last.extend(waiting.into_iter().map(Out::Reset));
        if !self.session_closed {
            self.session_closed = true;
            self.last.push_back(Out::CloseSession);
        }
        self.all_over(&Position::Violation { found_by });
    }

    fn take_control(&mut self, frame: Frame) -> Result<(), SessionViolation> {
        match frame {
            Frame::Close { opened } => {
                if self.peer_closed.is_some() {
                    return Err(SessionViolation::SecondClose);
                }
                if self
                    .peer_below
                    .max(self.peer_seen.last().map_or(0, |n| n + 1))
                    > opened
                {
                    return Err(SessionViolation::OpenedAfterClose(ConversationId {
                        opener: Who::Peer,
                        number: opened,
                    }));
                }
                self.peer_closed = Some(opened);
                Ok(())
            }
            Frame::Fatal => {
                self.fatal(Who::Peer);
                Ok(())
            }
            _ => Err(SessionViolation::ConversationFrameOnControl),
        }
    }

    fn take(&mut self, id: ConversationId, frame: Frame) -> Result<(), SessionViolation> {
        let Some(frame) = self.conversations.keep(id, frame) else {
            return Ok(());
        };
        let Some(conversation) = self.conversations.get(id) else {
            if id.opener == Who::Peer && !self.given(id) {
                return self.arrive(id, frame);
            }
            // The conversation has been let go here; a frame that crossed its end changes nothing.
            return Ok(());
        };
        // One that has ended takes nothing more, and one without a stream has nothing to take.
        let Some(open) = conversation.open().filter(|open| open.sending.exists()) else {
            return Ok(());
        };
        match frame {
            Frame::Message {
                opens: None,
                label,
                lengths,
            } if open.partial.is_none() => self.begin(id, label, lengths),
            Frame::Part(bytes) => self.take_part(id, &bytes),
            Frame::Cancel { reason } => {
                let most = self.machine(conversation).cancel(self.peer_side());
                if most.is_some_and(|most| reason_matches(most, &reason)) {
                    let to = Position::Cancelled {
                        by: Who::Peer,
                        reason,
                    };
                    self.end(id, to, |mut sending| {
                        // The peer will read nothing more of the conversation's.
                        sending.frames().clear();
                        Now::Ended(sending)
                    });
                } else {
                    self.violate(id);
                }
            }
            Frame::Credit { total } => self.take_credit(id, total),
            Frame::Message { .. } | Frame::Close { .. } | Frame::Fatal => self.violate(id),
        }
        Ok(())
    }

    /// The first frame of a stream of the peer's.
    fn arrive(&mut self, id: ConversationId, frame: Frame) -> Result<(), SessionViolation> {
        let Frame::Message {
            opens: Some(kind),
            label,
            lengths,
        } = frame
        else {
            return Err(SessionViolation::NotOpened(id));
        };
        if self.peer_closed.is_some_and(|opened| id.number >= opened) {
            return Err(SessionViolation::OpenedAfterClose(id));
        }
        let index = self
            .kind_index(&kind)
            .ok_or_else(|| SessionViolation::UnknownKind(kind.clone()))?;
        let machine = &self.contract.kinds()[index];
        if machine.states()[0].sender().map(|side| self.who(side)) != Some(Who::Peer) {
            return Err(SessionViolation::NotOpener(kind));
        }
        self.seen(id.number);
        let opening = Frame::Message {
            opens: None,
            label,
            lengths,
        };
        if self.at_limit(index) {
            self.conversations.wait(Waiting {
                id,
                kind: index,
                frames: vec![opening],
            });
            return Ok(());
        }
        self.admit(id, index, vec![opening]);
        Ok(())
    }

    /// Starts a conversation of the peer's and gives it the frames that came for it.
    fn admit(&mut self, id: ConversationId, kind: usize, frames: Vec<Frame>) {
        let sending = Sending::Exists {
            frames: VecDeque::new(),
            writing: false,
        };
        let conversation = Conversation::new(kind, self.fresh(kind, 0, sending));
        self.conversations.insert(id, conversation);
        for frame in frames {
            // The opening has been checked; what follows it answers for its own conversation.
            let _ = self.take(id, frame);
        }
    }

    /// Takes openings that waited, as their kinds' counts allow.
    fn admit_waiting(&mut self) {
        let limits: Vec<_> = self.contract.kinds().iter().map(Machine::limit).collect();
        let has_room = |all: &Conversations, waiting: &Waiting| {
            all.count(waiting.kind) < limits[waiting.kind] as usize
        };
        while let Some(waiting) = self.conversations.take_waiting(has_room) {
            self.admit(waiting.id, waiting.kind, waiting.frames);
        }
    }

    /// A message of the peer's begins.
    fn begin(&mut self, id: ConversationId, label: String, lengths: Vec<u64>) {
        let Ok((machine, open)) = self.live(id) else {
            return;
        };
        let state = &machine.states()[open.state];
        let theirs = state.sender().map(|side| self.who(side)) == Some(Who::Peer);
        let to = if theirs {
            self.allowed(machine, open.state, &label, &lengths)
        } else {
            None
        };
        let total = lengths.iter().try_fold(0u64, |sum, &n| sum.checked_add(n));
        let credit = open.pacing.as_ref().is_none_or(|p| p.received < p.granted);
        let (Some(to), Some(total), true) = (to, total, credit) else {
            self.violate(id);
            return;
        };
        self.conversations.change(id, |c| {
            if let Some(open) = c.open_mut() {
                if let Some(pacing) = &mut open.pacing {
                    pacing.received += 1;
                }
                open.partial = Some(Partial {
                    to,
                    label,
                    lengths,
                    bytes: Vec::new(),
                    total,
                });
            }
        });
        if total == 0 {
            self.complete(id);
        }
    }

    fn take_part(&mut self, id: ConversationId, bytes: &[u8]) {
        let whole = self.conversations.change(id, |c| {
            let partial = c.open_mut()?.partial.as_mut()?;
            let length = partial.bytes.len() as u64 + bytes.len() as u64;
            if bytes.is_empty() || bytes.len() > FRAGMENT || length > partial.total {
                return None;
            }
            partial.bytes.extend_from_slice(bytes);
            Some(length == partial.total)
        });
        match whole.flatten() {
            Some(true) => self.complete(id),
            Some(false) => {}
            None => self.violate(id),
        }
    }

    /// The peer's message in progress has all its values.
    fn complete(&mut self, id: ConversationId) {
        let partial = self
            .conversations
            .change(id, |c| c.open_mut()?.partial.take());
        let Some(partial) = partial.flatten() else {
            return;
        };
        let mut values = Vec::with_capacity(partial.lengths.len());
        let mut at = 0usize;
        for length in partial.lengths {
            let end = at + length as usize;
            values.push(partial.bytes[at..end].to_vec());
            at = end;
        }
        if self.matches(&partial.label, &values) {
            self.advance(id, partial.to, Who::Peer, partial.label, values);
        } else {
            self.violate(id);
        }
    }

    /// Credit the peer grants must grow, and stay within what it could have granted: its window
    /// beyond each message this side has sent.
    fn take_credit(&mut self, id: ConversationId, total: u64) {
        let taken = self.conversations.change(id, |c| {
            let paced = c.open_mut()?.paced.as_mut()?;
            let grows = total > paced.total && total <= paced.sent + paced.window;
            if grows {
                paced.total = total;
            }
            grows.then_some(())
        });
        if taken.flatten().is_none() {
            self.violate(id);
        }
    }

    /// A message leads an open conversation to a state.
    fn advance(
        &mut self,
        id: ConversationId,
        to: usize,
        by: Who,
        label: String,
        values: Vec<Vec<u8>>,
    ) {
        let kinds = self.contract.kinds();
        let entry = Entry {
            to: Position::State(to),
            message: Some(Sent { by, label, values }),
        };
        self.conversations.change(id, |c| {
            let end = kinds[c.kind].states()[to].is_end();
            c.enter(to, end, entry);
        });
    }

    /// Ends a conversation, if it is open, at one of the library's ends.
    fn end(&mut self, id: ConversationId, to: Position, then: impl FnOnce(Sending) -> Now) {
        let entry = Entry { to, message: None };
        self.conversations.change(id, |c| c.end(entry, then));
    }

    /// Ends a conversation, if it is open, as a violation this side found. Its frames not yet written are
    /// dropped, and its stream is reset at once: a reset needs nothing of the peer, so a peer in
    /// violation cannot hold the stream, its slot, or room in the session's window. A
    /// conversation of this side's whose stream does not exist yet still gets one, reset, so
    /// that its number is used and the peer's count of this side's streams stays right.
    fn violate(&mut self, id: ConversationId) {
        let found_by = Who::Me;
        self.end(id, Position::Violation { found_by }, |sending| {
            let exists = sending.exists();
            Now::Violated { exists }
        });
    }

    /// The next thing to do on the session's streams. After a violation of the session, what
    /// ends it comes first; otherwise this side's control frames, then the resets of
    /// conversations this side found in violation, then the first output of the next of this
    /// side's conversations whose stream does not exist yet, so that streams are opened in the
    /// order of the conversations' numbers, then grants of credit, one for each conversation with
    /// the total granted so far, then the end of each conversation's stream whose conversation
    /// has ended and whose journal has been taken, then the conversations' frames, a frame from
    /// each in turn, then the close of the session once both sides have closed and the engine
    /// holds no conversation.
    ///
    /// It gives one frame of a conversation at a time: the next only after [`Engine::written`] says
    /// that the last was written. What has not been written then stays here, where
    /// [`Engine::has_unwritten`] tells of it, and a cancellation or a violation drops it.
    pub fn transmit(&mut self) -> Option<Out> {
        if let Some(out) = self.last.pop_front() {
            return Some(out);
        }
        if self.over {
            return None;
        }
        if let Some(frame) = self.control.pop_front() {
            return Some(Out::Frame(Stream::Control, frame));
        }
        // A reset comes first; then this side's streams that don't exist yet, in the order of their
        // conversations' numbers, which are the streams'; then the rest.
        let next = |due| self.conversations.due(due, None);
        if let Some(id) = next(Due::Reset).or_else(|| next(Due::Stream)) {
            return Some(self.give(id));
        }
        if let Some(id) = next(Due::Credit) {
            let total = self.conversations.change(id, |c| {
                let open = c.open_mut()?;
                let pacing = open.pacing.as_mut()?;
                pacing.announced = pacing.granted;
                let total = pacing.granted;
                if let Sending::Exists { writing, .. } = &mut open.sending {
                    *writing = true;
                }
                Some(total)
            });
            let total = total.flatten().expect("credit is due where it is paced");
            let frame = Frame::Credit { total };
            return Some(Out::Frame(Stream::Conversation(id), frame));
        }
        while let Some(id) = self.conversations.due(Due::LetGo, None) {
            if let Some(out) = self.release(id) {
                return Some(out);
            }
        }
        if let Some(id) = self.conversations.due(Due::Frame, self.cursor) {
            return Some(self.give(id));
        }
        if !self.session_closed && self.quiet() {
            self.session_closed = true;
            return Some(Out::CloseSession);
        }
        None
    }

    /// The next frame of a conversation, or its reset.
    fn give(&mut self, id: ConversationId) -> Out {
        let frame = self.conversations.change(id, |c| {
            if let Place::Held {
                now: now @ Now::Violated { .. },
                ..
            } = &mut c.place
            {
                *now = Now::Reset { done: false };
                return None;
            }
            c.give()
        });
        match frame.flatten() {
            Some(frame) => {
                self.cursor = Some(id);
                Out::Frame(Stream::Conversation(id), frame)
            }
            None => Out::Reset(id),
        }
    }

    /// The next frame of a conversation that [`Engine::transmit`] gave one of, to be written
    /// together with it.
    pub fn transmit_with_it(&mut self, id: ConversationId) -> Option<Frame> {
        let next = |c: &mut Conversation| match c.sending()? {
            Sending::Exists {
                frames,
                writing: true,
            } => frames.pop_front(),
            _ => None,
        };
        self.conversations.change(id, next).flatten()
    }

    /// What [`Engine::transmit`] gave of a conversation was written, or never will be.
    pub fn written(&mut self, id: ConversationId) {
        self.conversations.change(id, |c| {
            if let Place::LetGo { writing } = &mut c.place {
                *writing = false;
            } else if let Some(Sending::Exists { writing, .. }) = c.sending() {
                *writing = false;
            }
        });
    }

    /// Lets go of a conversation that has ended, whose journal has been taken and whose frames have
    /// all been given to be written. It counts until its stream is done, on both sides: each side
    /// can then learn that it settled. A stream that was reset has nothing to end.
    fn release(&mut self, id: ConversationId) -> Option<Out> {
        let done = self.conversations.change(id, |c| {
            let now = match &c.place {
                Place::Held { now, .. } => now,
                _ => return None,
            };
            let (place, done) = match now {
                Now::Reset { done } => (Place::LetGoReset, Some(*done)),
                Now::Ended(Sending::Exists { writing, .. }) => {
                    (Place::LetGo { writing: *writing }, None)
                }
                _ => return None,
            };
            c.place = place;
            done
        })?;
        if done == Some(true) {
            self.gone(id);
        }
        done.is_none().then_some(Out::Finish(id))
    }

    /// The next entry in a conversation's journal, in order. Taking an entry for a peer's
    /// message in a conversation this side paces lets the peer be granted one more, which the
    /// engine grants unless the application grants for the kind.
    pub fn journal(&mut self, id: ConversationId) -> Option<Entry> {
        let by_application = &self.granted_by_application;
        self.conversations
            .change(id, |c| {
                let by_application = by_application.contains(&c.kind);
                let Place::Held { journal, now } = &mut c.place else {
                    return None;
                };
                let entry = journal.pop_front()?;
                let theirs = entry.message.as_ref().is_some_and(|m| m.by == Who::Peer);
                if let Now::Open(Open {
                    pacing: Some(pacing),
                    ..
                }) = now
                    && theirs
                {
                    pacing.consumed += 1;
                    if !by_application {
                        pacing.granted = pacing.consumed + pacing.window;
                    }
                }
                Some(entry)
            })
            .flatten()
    }

    /// The next entry of a conversation's journal, without taking it.
    #[must_use]
    pub fn peek_next(&self, id: ConversationId) -> Option<&Entry> {
        self.conversations.get(id)?.journal()?.front()
    }

    /// The last entry in a conversation's journal, without taking any.
    #[must_use]
    pub fn peek_last(&self, id: ConversationId) -> Option<&Entry> {
        self.conversations.get(id)?.journal()?.back()
    }

    /// The conversations whose journals have entries waiting.
    #[must_use]
    pub fn journaled(&self) -> Vec<ConversationId> {
        self.conversations
            .iter()
            .filter(|(_, c)| c.journal().is_some_and(|journal| !journal.is_empty()))
            .map(|(id, _)| id)
            .collect()
    }

    /// The open conversations where it is this side's move and the peer's credit allows a
    /// message, each with the state it is in.
    #[must_use]
    pub fn awaiting_me(&self) -> Vec<(ConversationId, usize)> {
        self.conversations
            .iter()
            .filter_map(|(id, _)| Some((id, self.awaits_me(id)?)))
            .collect()
    }

    /// The state a conversation is in, where it is this side's move and the peer's credit allows a
    /// message.
    #[must_use]
    pub fn awaits_me(&self, id: ConversationId) -> Option<usize> {
        let (machine, open) = self.live(id).ok()?;
        let sender = machine.states()[open.state].sender();
        let mine = sender.map(|side| self.who(side)) == Some(Who::Me);
        (mine && open.has_credit()).then_some(open.state)
    }

    /// The bytes of the peer's values, and of its reasons for cancelling, in the journals'
    /// entries not yet taken, with those of its messages in progress: the engine's part of what
    /// [`Contract::bound`](contracts_check::Contract::bound) counts.
    #[must_use]
    pub fn held(&self) -> u64 {
        let bytes = |entry: &Entry| -> usize {
            match entry {
                Entry {
                    message: Some(sent),
                    ..
                } if sent.by == Who::Peer => sent.values.iter().map(Vec::len).sum(),
                Entry {
                    to:
                        Position::Cancelled {
                            by: Who::Peer,
                            reason,
                        },
                    ..
                } => reason.len(),
                _ => 0,
            }
        };
        let journals: u64 = self
            .conversations
            .iter()
            .filter_map(|(_, c)| c.journal())
            .flatten()
            .map(|entry| bytes(entry) as u64)
            .sum();
        let partial: u64 = self
            .conversations
            .iter()
            .filter_map(|(_, c)| c.open()?.partial.as_ref())
            .map(|p| p.bytes.len() as u64)
            .sum();
        journals + partial
    }

    /// Whether a conversation is open: opened, and not yet ended on this side.
    #[must_use]
    pub fn is_open(&self, id: ConversationId) -> bool {
        self.conversations
            .get(id)
            .is_some_and(|c| c.open().is_some())
    }

    /// The side of the contract this engine holds.
    #[must_use]
    pub fn side(&self) -> Side {
        self.me
    }

    /// The kind of a conversation, while the engine holds it.
    #[must_use]
    pub fn kind_of(&self, id: ConversationId) -> Option<&str> {
        self.conversations.get(id).map(|c| self.machine(c).name())
    }
}

/// Whether a reason is one a side may give where the contract allows `most` bytes: text, as a
/// `text` field of that size carries.
fn reason_matches(most: u32, reason: &[u8]) -> bool {
    Field {
        ty: FieldType::Text,
        size: most,
    }
    .matches(reason)
}

/// A message's frames: its start, then its values in parts.
fn message(opens: Option<String>, label: &str, values: &[Vec<u8>]) -> VecDeque<Frame> {
    let start = Frame::Message {
        opens,
        label: label.to_owned(),
        lengths: values.iter().map(|value| value.len() as u64).collect(),
    };
    let bytes: Vec<u8> = values.concat();
    let parts = bytes
        .chunks(FRAGMENT)
        .map(|part| Frame::Part(part.to_vec()));
    std::iter::once(start).chain(parts).collect()
}
