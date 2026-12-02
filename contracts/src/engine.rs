// SPDX-License-Identifier: BUSL-1.1
//! The conversation engine: one member's side of a session, held to a checked contract, with no
//! I/O. Frames the peer sent go in through [`Engine::receive`]; this side's moves go in through
//! [`Engine::open`], [`Engine::send`], and [`Engine::cancel`]; the frames to send come out of
//! [`Engine::transmit`], and what each conversation did comes out of its journal.

use std::collections::{BTreeMap, VecDeque};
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
        }
    }
}

impl std::error::Error for SessionViolation {}

struct Conversation {
    kind: usize,
    state: usize,
    journal: VecDeque<Entry>,
    ended: bool,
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
            .contract
            .kinds()
            .iter()
            .position(|machine| machine.name() == kind)
            .ok_or_else(|| Refusal::UnknownKind(kind.to_owned()))?;
        let machine = &self.contract.kinds()[index];
        if machine.states()[0].sender().map(|side| self.who(side)) != Some(Who::Me) {
            return Err(Refusal::NotOpener(kind.to_owned()));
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
        let mut conversation = Conversation {
            kind: index,
            state: to,
            journal: VecDeque::new(),
            ended: false,
        };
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
    /// message's fields.
    fn allowed(
        &self,
        machine: &Machine,
        from: usize,
        label: &str,
        values: &[Vec<u8>],
    ) -> Option<usize> {
        let to = machine.step(from, label)?;
        let fields = self.contract.message(label)?.fields.len();
        (fields == values.len()).then_some(to)
    }

    /// Sends a message in a conversation where it is this side's move.
    ///
    /// # Errors
    ///
    /// Refuses when the session is over or the conversation is unknown or has ended. When the
    /// message is not one the conversation's position allows, including when it is not this
    /// side's move, the conversation ends as a violation this side found, the peer is told, and
    /// the refusal says so.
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
    /// Refuses when the session is over or the conversation is unknown or has ended.
    pub fn cancel(&mut self, id: ConversationId, reason: Vec<u8>) -> Result<(), Refusal> {
        if self.over {
            return Err(Refusal::SessionOver);
        }
        self.live(id)?;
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
            Frame::Message { id, .. } | Frame::Cancel { id, .. } | Frame::Violation { id } => id,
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
                .contract
                .kinds()
                .iter()
                .position(|machine| machine.name() == kind)
                .ok_or_else(|| SessionViolation::UnknownKind(kind.clone()))?;
            let machine = &self.contract.kinds()[index];
            if machine.states()[0].sender().map(|side| self.who(side)) != Some(Who::Peer) {
                return Err(SessionViolation::NotOpener(kind.clone()));
            }
            self.next_peers = id.number + 1;
            self.conversations.insert(
                id,
                Conversation {
                    kind: index,
                    state: 0,
                    journal: VecDeque::new(),
                    ended: false,
                },
            );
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
            Frame::Cancel { reason, .. } => self.end(
                id,
                Position::Cancelled {
                    by: Who::Peer,
                    reason,
                },
            ),
            Frame::Violation { .. } => self.end(
                id,
                Position::Violation {
                    found_by: Who::Peer,
                },
            ),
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

    /// The next frame to send the peer, in order.
    pub fn transmit(&mut self) -> Option<Frame> {
        self.outgoing.pop_front()
    }

    /// The next entry in a conversation's journal, in order. Once a conversation has ended and
    /// its last entry is taken, the engine holds nothing more for it.
    pub fn journal(&mut self, id: ConversationId) -> Option<Entry> {
        let conversation = self.conversations.get_mut(&id)?;
        let entry = conversation.journal.pop_front();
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

    /// The open conversations where it is this side's move, each with the state it is in.
    #[must_use]
    pub fn awaiting_me(&self) -> Vec<(ConversationId, &str)> {
        self.conversations
            .iter()
            .filter(|(_, c)| !c.ended)
            .filter_map(|(id, c)| {
                let state = &self.machine(c).states()[c.state];
                (state.sender().map(|side| self.who(side)) == Some(Who::Me))
                    .then_some((*id, state.name()))
            })
            .collect()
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
