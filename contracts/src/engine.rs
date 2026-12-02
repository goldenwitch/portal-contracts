// SPDX-License-Identifier: BUSL-1.1
//! The conversation engine: one member's side of a session, held to a checked contract, with no
//! I/O. Frames the peer sent go in through [`Engine::receive`]; this side's moves go in through
//! [`Engine::open`], [`Engine::send`], and [`Engine::cancel`]; the frames to send come out of
//! [`Engine::transmit`], and what each conversation did comes out of its journal.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use contracts_check::{Contract, Machine};

/// Which member did something, from this side's view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Who {
    /// This side.
    Me,
    /// The peer.
    Peer,
}

/// A conversation, from this side's view: who opened it, and the number its opener gave it.
/// Each side numbers the conversations it opens, upward, so the two never collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConversationId {
    /// Who opened it.
    pub opener: Who,
    /// The number its opener gave it.
    pub number: u64,
}

/// A conversation as a frame names it: whether the frame's sender opened it, and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WireId {
    /// Whether the side sending the frame opened the conversation.
    pub opened_by_sender: bool,
    /// The number its opener gave it.
    pub number: u64,
}

impl ConversationId {
    fn to_wire(self) -> WireId {
        WireId {
            opened_by_sender: self.opener == Who::Me,
            number: self.number,
        }
    }

    fn from_wire(id: WireId) -> Self {
        let opener = if id.opened_by_sender {
            Who::Peer
        } else {
            Who::Me
        };
        Self {
            opener,
            number: id.number,
        }
    }
}

/// What one side sends the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    /// A message of a conversation. The message that opens a conversation names its kind.
    Message {
        /// The conversation.
        id: WireId,
        /// The kind of conversation this message opens, on its first message.
        opens: Option<String>,
        /// The message's label.
        label: String,
        /// The message's values, one for each of its fields.
        values: Vec<Vec<u8>>,
    },
    /// The sender cancelled the conversation.
    Cancel {
        /// The conversation.
        id: WireId,
        /// Why.
        reason: Vec<u8>,
    },
    /// The sender ended the conversation as a violation of the contract.
    Violation {
        /// The conversation.
        id: WireId,
    },
    /// The sender grants credit for the receiver's messages in a conversation it paces: the
    /// receiver may send messages up to this total, counted from the conversation's first.
    Credit {
        /// The conversation.
        id: WireId,
        /// The total number of messages the receiver may send in it.
        limit: u64,
    },
    /// The sender has closed: it opens no more conversations, and lets those open end.
    Close,
    /// The sender found a violation no single conversation answers for, and has ended the
    /// session.
    Fatal,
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
    /// A state of the conversation's machine, by name. A state with no messages leaving it is an
    /// end the protocol defines.
    State(String),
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
    /// The reason is longer than the contract lets this side give; nothing was sent.
    ReasonTooLong(ConversationId),
    /// As many conversations of this kind are open as the contract allows; none was opened.
    AtLimit(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKind(kind) => write!(f, "the contract has no kind `{kind}`"),
            Self::NotOpener(kind) => write!(f, "this side does not open conversations of `{kind}`"),
            Self::NotFirst { kind, label } => {
                write!(f, "`{label}` cannot open a conversation of `{kind}`")
            }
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
            Self::ReasonTooLong(id) => {
                write!(
                    f,
                    "the reason is too long to cancel conversation {id:?} with"
                )
            }
            Self::AtLimit(kind) => {
                write!(f, "as many conversations of `{kind}` are open as may be")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// The side an engine was asked to hold is not one the contract names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownSide(pub String);

impl fmt::Display for UnknownSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the contract names no side `{}`", self.0)
    }
}

impl std::error::Error for UnknownSide {}

/// What the peer did that no single conversation can answer for, which ends the session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionViolation {
    /// A frame named a conversation that was never opened.
    UnopenedConversation(WireId),
    /// A message opened a conversation with a number other than the next the peer may give.
    BadNumber(WireId),
    /// A message opened a conversation of a kind the contract does not have.
    UnknownKind(String),
    /// A message opened a conversation of a kind whose first message is not the peer's to send.
    NotOpener(String),
    /// A message opened a conversation after the peer had closed.
    OpenedAfterClose(WireId),
    /// A message opened a conversation of this kind when as many were open as the contract
    /// allows.
    PastLimit(String),
}

impl fmt::Display for SessionViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnopenedConversation(id) => {
                write!(f, "a frame named an unopened conversation, {id:?}")
            }
            Self::BadNumber(id) => {
                write!(
                    f,
                    "a conversation was opened with a number other than the next, {id:?}"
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
            Self::PastLimit(kind) => {
                write!(f, "a conversation of `{kind}` was opened past its limit")
            }
        }
    }
}

impl std::error::Error for SessionViolation {}

/// Who grants the credit for the peer's messages in a kind of conversation this side paces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granting {
    /// The engine grants as the journal's entries for the peer's messages are taken, up to the
    /// kind's window. This is the default.
    Library,
    /// The application grants, through [`Engine::grant`].
    Application,
}

struct Conversation {
    kind: usize,
    state: usize,
    journal: VecDeque<Entry>,
    ended: bool,
    /// Credit for this side's messages, where the peer paces them.
    paced: Option<Paced>,
    /// Credit this side grants for the peer's messages, where it paces them.
    pacing: Option<Pacing>,
}

/// This side's messages, paced by the peer.
struct Paced {
    window: u64,
    sent: u64,
    limit: u64,
}

/// The peer's messages, paced by this side.
struct Pacing {
    window: u64,
    received: u64,
    consumed: u64,
    granted: u64,
    /// The most this side has told the peer it may send.
    announced: u64,
}

/// One member's side of a session.
pub struct Engine {
    contract: Contract,
    me: String,
    conversations: BTreeMap<ConversationId, Conversation>,
    /// The next number this side gives a conversation it opens.
    next_mine: u64,
    /// The next number the peer may give a conversation it opens; numbers below it the peer has
    /// used.
    next_peers: u64,
    outgoing: VecDeque<Frame>,
    /// Conversations whose credit has grown past what the peer has been told.
    credit_due: BTreeSet<ConversationId>,
    /// The kinds of conversation whose credit the application grants.
    granted_by_application: BTreeSet<usize>,
    closed: bool,
    peer_closed: bool,
    over: bool,
}

impl Engine {
    /// An engine for the side of `contract` named `me`. In a contract that names one side, the
    /// side it does not name is any other.
    ///
    /// # Errors
    ///
    /// Refuses a side the contract does not name, unless the contract names only one.
    pub fn new(contract: Contract, me: &str) -> Result<Self, UnknownSide> {
        if contract.sides().len() > 1 && !contract.sides().iter().any(|side| side == me) {
            return Err(UnknownSide(me.to_owned()));
        }
        Ok(Self {
            contract,
            me: me.to_owned(),
            conversations: BTreeMap::new(),
            next_mine: 0,
            next_peers: 0,
            outgoing: VecDeque::new(),
            credit_due: BTreeSet::new(),
            granted_by_application: BTreeSet::new(),
            closed: false,
            peer_closed: false,
            over: false,
        })
    }

    /// The contract this engine holds the session to.
    #[must_use]
    pub fn contract(&self) -> &Contract {
        &self.contract
    }

    fn who(&self, side: &str) -> Who {
        if side == self.me { Who::Me } else { Who::Peer }
    }

    /// Whether this side or the peer has given a conversation this id.
    fn given(&self, id: ConversationId) -> bool {
        match id.opener {
            Who::Me => id.number < self.next_mine,
            Who::Peer => id.number < self.next_peers,
        }
    }

    /// The open conversation of this id.
    fn live(&self, id: ConversationId) -> Result<&Conversation, Refusal> {
        match self.conversations.get(&id) {
            Some(conversation) if !conversation.ended => Ok(conversation),
            _ if self.given(id) => Err(Refusal::Ended(id)),
            _ => Err(Refusal::UnknownConversation(id)),
        }
    }

    fn machine(&self, conversation: &Conversation) -> &Machine {
        &self.contract.kinds()[conversation.kind]
    }

    /// The side the contract names that is not this one, if it names one.
    fn peer_side(&self) -> Option<&str> {
        self.contract
            .sides()
            .iter()
            .map(String::as_str)
            .find(|side| *side != self.me)
    }

    /// A conversation of a kind, in its initial state, with the credit each side starts with.
    fn fresh(&self, kind: usize) -> Conversation {
        let machine = &self.contract.kinds()[kind];
        let paced = machine.pace(&self.me).map(|window| Paced {
            window: window.into(),
            sent: 0,
            limit: window.into(),
        });
        let pacing = self
            .peer_side()
            .and_then(|side| machine.pace(side))
            .map(|window| Pacing {
                window: window.into(),
                received: 0,
                consumed: 0,
                granted: window.into(),
                announced: window.into(),
            });
        Conversation {
            kind,
            state: 0,
            journal: VecDeque::new(),
            ended: false,
            paced,
            pacing,
        }
    }

    /// Whether as many conversations of a kind are open as its limit allows. Each side counts
    /// a conversation open until it has ended there; because the stream is ordered, the side
    /// that opens never counts fewer than its peer when it opens another.
    fn at_limit(&self, kind: usize) -> bool {
        self.contract.kinds()[kind].limit().is_some_and(|most| {
            let open = self
                .conversations
                .values()
                .filter(|c| c.kind == kind && !c.ended)
                .count();
            open >= most as usize
        })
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
    /// within the kind's window beyond the peer's messages whose entries have been taken from the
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
        let conversation = self.conversations.get_mut(&id).expect("live");
        let pacing = conversation.pacing.as_mut().ok_or(Refusal::NotPaced(id))?;
        let most = pacing.consumed + pacing.window;
        let granted = count.min(most - pacing.granted);
        pacing.granted += granted;
        if pacing.granted > pacing.announced {
            self.credit_due.insert(id);
        }
        Ok(granted)
    }

    /// Opens a conversation of `kind` by sending its first message.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over, this side has closed, the contract has no such kind,
    /// this side does not send first in it, or the message is not one its first state allows;
    /// in the last case no conversation is opened.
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
        let Some(to) = self.allowed(machine, 0, label, &values) else {
            return Err(Refusal::NotFirst {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        };
        let id = ConversationId {
            opener: Who::Me,
            number: self.next_mine,
        };
        self.next_mine += 1;
        let state = self.contract.kinds()[index].states()[to].name().to_owned();
        let mut conversation = self.fresh(index);
        conversation.state = to;
        // A window is at least one message, so the first is always within the credit.
        if let Some(paced) = &mut conversation.paced {
            paced.sent = 1;
        }
        conversation.journal.push_back(Entry {
            to: Position::State(state),
            message: Some(Sent {
                by: Who::Me,
                label: label.to_owned(),
                values: values.clone(),
            }),
        });
        conversation.ended = self.contract.kinds()[index].states()[to].is_end();
        self.conversations.insert(id, conversation);
        self.outgoing.push_back(Frame::Message {
            id: id.to_wire(),
            opens: Some(kind.to_owned()),
            label: label.to_owned(),
            values,
        });
        Ok(id)
    }

    /// The state a message leads to from `from`, if `from` allows it and its values match the
    /// message's fields, in number and within their sizes.
    fn allowed(
        &self,
        machine: &Machine,
        from: usize,
        label: &str,
        values: &[Vec<u8>],
    ) -> Option<usize> {
        let to = machine.step(from, label)?;
        let fields = &self.contract.message(label)?.fields;
        let fit = fields.len() == values.len()
            && fields
                .iter()
                .zip(values)
                .all(|(field, value)| field.size.is_none_or(|most| value.len() <= most as usize));
        fit.then_some(to)
    }

    /// Sends a message in a conversation where it is this side's move.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over or the conversation is unknown or has ended, and, with
    /// nothing sent, when the peer paces this side and has granted no credit for the message.
    /// When the message is not one the conversation's position allows, including when it is not
    /// this side's move, the conversation ends as a violation this side found, the peer is told,
    /// and the refusal says so.
    pub fn send(
        &mut self,
        id: ConversationId,
        label: &str,
        values: Vec<Vec<u8>>,
    ) -> Result<(), Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        let conversation = self.live(id)?;
        let machine = self.machine(conversation);
        let state = &machine.states()[conversation.state];
        let mine = state.sender().map(|side| self.who(side)) == Some(Who::Me);
        let to = if mine {
            self.allowed(machine, conversation.state, label, &values)
        } else {
            None
        };
        let Some(to) = to else {
            self.violate(id, Who::Me);
            return Err(Refusal::Violated(id));
        };
        let conversation = self.conversations.get_mut(&id).expect("live");
        if let Some(paced) = &mut conversation.paced {
            if paced.sent == paced.limit {
                return Err(Refusal::NoCredit(id));
            }
            paced.sent += 1;
        }
        self.advance(
            id,
            to,
            Sent {
                by: Who::Me,
                label: label.to_owned(),
                values: values.clone(),
            },
        );
        self.outgoing.push_back(Frame::Message {
            id: id.to_wire(),
            opens: None,
            label: label.to_owned(),
            values,
        });
        Ok(())
    }

    /// Cancels an open conversation, and tells the peer why.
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
        let conversation = self.live(id)?;
        let most = self
            .machine(conversation)
            .cancel(&self.me)
            .ok_or(Refusal::MayNotCancel(id))?;
        if reason.len() > most as usize {
            return Err(Refusal::ReasonTooLong(id));
        }
        self.end(
            id,
            Position::Cancelled {
                by: Who::Me,
                reason: reason.clone(),
            },
        );
        self.outgoing.push_back(Frame::Cancel {
            id: id.to_wire(),
            reason,
        });
        Ok(())
    }

    /// Closes this side: it opens no more conversations, those already open go on to their
    /// ends, and the peer is told.
    pub fn close(&mut self) {
        if self.closed || self.over {
            return;
        }
        self.closed = true;
        self.outgoing.push_back(Frame::Close);
    }

    /// Whether the session has finished: both sides have closed and no conversation is open, or
    /// the session has ended.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.over
            || (self.closed && self.peer_closed && self.conversations.values().all(|c| c.ended))
    }

    fn open_ids(&self) -> Vec<ConversationId> {
        self.conversations
            .iter()
            .filter(|(_, c)| !c.ended)
            .map(|(id, _)| *id)
            .collect()
    }

    /// Ends the session: each conversation still open ends as lost.
    pub fn lose(&mut self) {
        for id in self.open_ids() {
            self.end(id, Position::Lost);
        }
        self.over = true;
    }

    /// Takes a frame the peer sent.
    ///
    /// A message a conversation's position does not allow ends that conversation as a violation
    /// this side found, and the peer is told. A frame for a conversation that has ended on this
    /// side is dropped: it may have crossed this side's end on its way.
    ///
    /// A [`Frame::Fatal`] ends the session: each open conversation ends as a violation the peer
    /// found.
    ///
    /// # Errors
    ///
    /// When the frame is one no conversation can answer for, the session ends: each open
    /// conversation ends as a violation this side found, the peer is sent [`Frame::Fatal`], and
    /// the problem is returned.
    pub fn receive(&mut self, frame: Frame) -> Result<(), SessionViolation> {
        if self.over {
            return Ok(());
        }
        let result = self.take(frame);
        if result.is_err() {
            self.fatal(Who::Me);
            self.outgoing.push_back(Frame::Fatal);
        }
        result
    }

    /// Ends the session as a violation found by `found_by`.
    fn fatal(&mut self, found_by: Who) {
        for id in self.open_ids() {
            self.end(id, Position::Violation { found_by });
        }
        self.over = true;
    }

    fn take(&mut self, frame: Frame) -> Result<(), SessionViolation> {
        let wire = match frame {
            Frame::Message { id, .. }
            | Frame::Cancel { id, .. }
            | Frame::Violation { id }
            | Frame::Credit { id, .. } => id,
            Frame::Close => {
                self.peer_closed = true;
                return Ok(());
            }
            Frame::Fatal => {
                self.fatal(Who::Peer);
                return Ok(());
            }
        };
        let id = ConversationId::from_wire(wire);

        if let Frame::Message {
            opens: Some(kind),
            label,
            values,
            ..
        } = &frame
        {
            if self.peer_closed {
                return Err(SessionViolation::OpenedAfterClose(wire));
            }
            if id.opener != Who::Peer || id.number != self.next_peers {
                return Err(SessionViolation::BadNumber(wire));
            }
            let index = self
                .kind_index(kind)
                .ok_or_else(|| SessionViolation::UnknownKind(kind.clone()))?;
            let machine = &self.contract.kinds()[index];
            if machine.states()[0].sender().map(|side| self.who(side)) != Some(Who::Peer) {
                return Err(SessionViolation::NotOpener(kind.clone()));
            }
            if self.at_limit(index) {
                return Err(SessionViolation::PastLimit(kind.clone()));
            }
            self.next_peers = id.number + 1;
            let conversation = self.fresh(index);
            self.conversations.insert(id, conversation);
            self.take_message(id, label, values);
            return Ok(());
        }

        if !self.given(id) {
            return Err(SessionViolation::UnopenedConversation(wire));
        }
        let Some(conversation) = self.conversations.get(&id) else {
            return Ok(());
        };
        if conversation.ended {
            return Ok(());
        }
        match frame {
            Frame::Message { label, values, .. } => self.take_message(id, &label, &values),
            Frame::Cancel { reason, .. } => {
                let conversation = &self.conversations[&id];
                let most = self
                    .peer_side()
                    .and_then(|side| self.machine(conversation).cancel(side));
                if most.is_some_and(|most| reason.len() <= most as usize) {
                    self.end(
                        id,
                        Position::Cancelled {
                            by: Who::Peer,
                            reason,
                        },
                    );
                } else {
                    self.violate(id, Who::Me);
                }
            }
            Frame::Violation { .. } => self.end(
                id,
                Position::Violation {
                    found_by: Who::Peer,
                },
            ),
            Frame::Credit { limit, .. } => self.take_credit(id, limit),
            Frame::Close | Frame::Fatal => unreachable!("taken above"),
        }
        Ok(())
    }

    fn take_message(&mut self, id: ConversationId, label: &str, values: &[Vec<u8>]) {
        let conversation = &self.conversations[&id];
        let machine = self.machine(conversation);
        let state = &machine.states()[conversation.state];
        let theirs = state.sender().map(|side| self.who(side)) == Some(Who::Peer);
        let to = if theirs {
            self.allowed(machine, conversation.state, label, values)
        } else {
            None
        };
        let conversation = self.conversations.get_mut(&id).expect("open");
        if let (Some(_), Some(pacing)) = (to, &mut conversation.pacing) {
            if pacing.received == pacing.granted {
                self.violate(id, Who::Me);
                return;
            }
            pacing.received += 1;
        }
        match to {
            Some(to) => self.advance(
                id,
                to,
                Sent {
                    by: Who::Peer,
                    label: label.to_owned(),
                    values: values.to_vec(),
                },
            ),
            None => self.violate(id, Who::Me),
        }
    }

    /// Credit the peer grants must grow, and stay within what it could have granted: its window
    /// beyond each message this side has sent.
    fn take_credit(&mut self, id: ConversationId, limit: u64) {
        let conversation = self.conversations.get_mut(&id).expect("open");
        match &mut conversation.paced {
            Some(paced) if limit > paced.limit && limit <= paced.sent + paced.window => {
                paced.limit = limit;
            }
            _ => self.violate(id, Who::Me),
        }
    }

    fn advance(&mut self, id: ConversationId, to: usize, sent: Sent) {
        let kind = self.conversations[&id].kind;
        let target = &self.contract.kinds()[kind].states()[to];
        let (name, end) = (target.name().to_owned(), target.is_end());
        let conversation = self.conversations.get_mut(&id).expect("conversation");
        conversation.state = to;
        conversation.ended = end;
        conversation.journal.push_back(Entry {
            to: Position::State(name),
            message: Some(sent),
        });
    }

    fn end(&mut self, id: ConversationId, to: Position) {
        // Credit is settled when a conversation ends: nothing more is owed in it.
        self.credit_due.remove(&id);
        let conversation = self.conversations.get_mut(&id).expect("conversation");
        conversation.ended = true;
        conversation.journal.push_back(Entry { to, message: None });
    }

    fn violate(&mut self, id: ConversationId, found_by: Who) {
        self.end(id, Position::Violation { found_by });
        if found_by == Who::Me {
            self.outgoing
                .push_back(Frame::Violation { id: id.to_wire() });
        }
    }

    /// The next frame to send the peer. Grants of credit come first, one for each conversation
    /// with the total granted so far; then the other frames, in order.
    pub fn transmit(&mut self) -> Option<Frame> {
        while let Some(id) = self.credit_due.pop_first() {
            let Some(pacing) = self
                .conversations
                .get_mut(&id)
                .filter(|c| !c.ended)
                .and_then(|c| c.pacing.as_mut())
            else {
                continue;
            };
            if pacing.granted > pacing.announced {
                pacing.announced = pacing.granted;
                return Some(Frame::Credit {
                    id: id.to_wire(),
                    limit: pacing.granted,
                });
            }
        }
        self.outgoing.pop_front()
    }

    /// The next entry in a conversation's journal, in order. Taking an entry for a peer's
    /// message in a conversation this side paces lets the peer be granted one more, which the
    /// engine grants unless the application grants for the kind. Once a conversation has ended
    /// and its last entry is taken, the engine holds nothing more for it.
    pub fn journal(&mut self, id: ConversationId) -> Option<Entry> {
        let by_application = self
            .granted_by_application
            .contains(&self.conversations.get(&id)?.kind);
        let conversation = self.conversations.get_mut(&id)?;
        let entry = conversation.journal.pop_front();
        if let (
            Some(pacing),
            Some(Entry {
                message: Some(sent),
                ..
            }),
        ) = (&mut conversation.pacing, &entry)
            && sent.by == Who::Peer
        {
            pacing.consumed += 1;
            if !by_application && !conversation.ended {
                pacing.granted = pacing.consumed + pacing.window;
                self.credit_due.insert(id);
            }
        }
        if conversation.ended && conversation.journal.is_empty() {
            self.conversations.remove(&id);
        }
        entry
    }

    /// The conversations whose journals have entries waiting.
    #[must_use]
    pub fn journaled(&self) -> Vec<ConversationId> {
        self.conversations
            .iter()
            .filter(|(_, c)| !c.journal.is_empty())
            .map(|(id, _)| *id)
            .collect()
    }

    /// The open conversations where it is this side's move and the peer's credit allows a
    /// message, each with the state it is in.
    #[must_use]
    pub fn awaiting_me(&self) -> Vec<(ConversationId, &str)> {
        self.conversations
            .iter()
            .filter(|(_, c)| !c.ended)
            .filter(|(_, c)| c.paced.as_ref().is_none_or(|p| p.sent < p.limit))
            .filter_map(|(id, c)| {
                let state = &self.machine(c).states()[c.state];
                (state.sender().map(|side| self.who(side)) == Some(Who::Me))
                    .then_some((*id, state.name()))
            })
            .collect()
    }

    /// The bytes of the peer's values, and of its reasons for cancelling, in the journals'
    /// entries not yet taken: what the contract's *Capped* bound, where it has one, is about.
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
        self.conversations
            .values()
            .flat_map(|c| &c.journal)
            .map(|entry| bytes(entry) as u64)
            .sum()
    }

    /// Whether a conversation is open: opened, and not yet ended on this side.
    #[must_use]
    pub fn is_open(&self, id: ConversationId) -> bool {
        self.conversations.get(&id).is_some_and(|c| !c.ended)
    }

    /// The kind of a conversation, while the engine holds it.
    #[must_use]
    pub fn kind_of(&self, id: ConversationId) -> Option<&str> {
        self.conversations.get(&id).map(|c| self.machine(c).name())
    }
}
