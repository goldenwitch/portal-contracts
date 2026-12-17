// SPDX-License-Identifier: BUSL-1.1
//! Two engines joined as Portal joins them: a stream for each conversation, ordered and
//! reliable each way, and a control stream for each side. Every frame goes through the wire
//! format. A side reads a conversation's stream as its engine wants, and a stream is done for
//! each side once each side has ended its half, or once it is reset.
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};

use contracts::check::notation::{self, Compiled};
use contracts::wire::{Decoder, encode, longest_frame};
use contracts::{ConversationId, Engine, Entry, Frame, Out, SessionViolation, Stream, Who};

/// A contract written in the notation.
pub fn compile(text: &str) -> Compiled {
    notation::compile(text).expect("contract")
}

/// The number of the side a writing names, or side 1 for a side it does not name, which sends
/// nothing.
pub fn side(compiled: &Compiled, name: &str) -> contracts::Side {
    compiled.side(name).unwrap_or(contracts::Side::One)
}

/// An engine for the side of a writing's contract named `name`.
pub fn engine(text: &str, name: &str) -> Engine {
    let compiled = compile(text);
    let side = side(&compiled, name);
    Engine::new(compiled.into_contract(), side)
}

/// The number of the state a writing names `state` in kind `kind`.
pub fn state(text: &str, kind: &str, state: &str) -> usize {
    compile(text).state(kind, state).expect("state")
}

/// One of the two sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    A,
    B,
}

impl Side {
    fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

enum Item {
    Frame(Frame),
    End,
}

/// One half of a stream: what its writer sent that its reader has not read.
#[derive(Default)]
struct Half {
    items: VecDeque<Item>,
    /// The reader let the stream go: what still arrives is discarded.
    gone: bool,
}

#[derive(Default)]
struct Pipe {
    /// The half the opener writes, and the half the other side writes.
    from_opener: Half,
    from_other: Half,
    finished_by_opener: bool,
    finished_by_other: bool,
    reset: bool,
    done: bool,
    /// The reader of the opener's half has read its first frame.
    arrived: bool,
}

/// Two engines, joined.
pub struct Link {
    pub a: Engine,
    pub b: Engine,
    pipes: BTreeMap<(Side, u64), Pipe>,
    longest: u64,
    /// Violations of the session each side found, in order.
    pub violations: Vec<(Side, SessionViolation)>,
    /// The sides that closed the session.
    pub closed: Vec<Side>,
}

/// The id the other side gives a conversation.
pub fn flip(id: ConversationId) -> ConversationId {
    ConversationId {
        opener: match id.opener {
            Who::Me => Who::Peer,
            Who::Peer => Who::Me,
        },
        number: id.number,
    }
}

/// Every entry of a conversation's journal.
pub fn journal(engine: &mut Engine, id: ConversationId) -> Vec<Entry> {
    std::iter::from_fn(|| engine.journal(id)).collect()
}

/// A frame as it reads back from the wire.
fn through_wire(frame: &Frame, longest: u64) -> Frame {
    let mut bytes = Vec::new();
    encode(frame, &mut bytes);
    let mut decoder = Decoder::new(longest);
    decoder.push(&bytes);
    let read = decoder.next_frame().expect("a frame").expect("whole");
    assert_eq!(&read, frame);
    read
}

impl Link {
    pub fn new(contract: &str, a: &str, b: &str) -> Self {
        let compiled = compile(contract);
        let (a, b) = (side(&compiled, a), side(&compiled, b));
        let contract = compiled.into_contract();
        Self {
            longest: longest_frame(&contract),
            a: Engine::new(contract.clone(), a),
            b: Engine::new(contract, b),
            pipes: BTreeMap::new(),
            violations: Vec::new(),
            closed: Vec::new(),
        }
    }

    fn engine(&mut self, side: Side) -> &mut Engine {
        match side {
            Side::A => &mut self.a,
            Side::B => &mut self.b,
        }
    }

    /// The pipe of a conversation, as `side` names it.
    fn key(side: Side, id: ConversationId) -> (Side, u64) {
        let opener = match id.opener {
            Who::Me => side,
            Who::Peer => side.other(),
        };
        (opener, id.number)
    }

    /// The id `side` gives the conversation of a pipe.
    fn id(side: Side, key: (Side, u64)) -> ConversationId {
        ConversationId {
            opener: if key.0 == side { Who::Me } else { Who::Peer },
            number: key.1,
        }
    }

    /// Carries out what `from` has to do on the streams, then lets the other side read what
    /// it wants of them. Returns whether anything happened.
    pub fn flow(&mut self, from: Side) -> bool {
        let wrote = self.write(from);
        self.read(from.other()) | wrote
    }

    /// Carries out what `from` has to do on the streams, and reads nothing: what it writes on a
    /// conversation's stream stays on the wire. Returns whether anything happened.
    pub fn write(&mut self, from: Side) -> bool {
        let to = from.other();
        let mut moved = false;
        while let Some(out) = self.engine(from).transmit() {
            moved = true;
            match out {
                Out::Frame(Stream::Control, frame) => {
                    let frame = through_wire(&frame, self.longest);
                    if let Err(problem) = self.engine(to).receive(Stream::Control, frame) {
                        self.violations.push((to, problem));
                    }
                }
                Out::Frame(Stream::Conversation(id), frame) => {
                    let frame = through_wire(&frame, self.longest);
                    let key = Self::key(from, id);
                    let pipe = self.pipes.entry(key).or_default();
                    let half = if key.0 == from {
                        &mut pipe.from_opener
                    } else {
                        &mut pipe.from_other
                    };
                    if !pipe.reset && !half.gone {
                        half.items.push_back(Item::Frame(frame));
                    }
                }
                Out::Finish(id) => {
                    let key = Self::key(from, id);
                    let pipe = self.pipes.entry(key).or_default();
                    let (mine, theirs) = if key.0 == from {
                        pipe.finished_by_opener = true;
                        (&mut pipe.from_opener, &mut pipe.from_other)
                    } else {
                        pipe.finished_by_other = true;
                        (&mut pipe.from_other, &mut pipe.from_opener)
                    };
                    mine.items.push_back(Item::End);
                    theirs.gone = true;
                    theirs.items.clear();
                }
                Out::Reset(id) => {
                    let key = Self::key(from, id);
                    let pipe = self.pipes.entry(key).or_default();
                    if !pipe.reset {
                        pipe.reset = true;
                        pipe.from_opener.items.clear();
                        pipe.from_other.items.clear();
                        let id = Self::id(to, key);
                        if let Err(problem) = self.engine(to).peer_reset(id) {
                            self.violations.push((to, problem));
                        }
                    }
                }
                Out::CloseSession => self.closed.push(from),
            }
        }
        // Report each stream done to both sides.
        let done: Vec<(Side, u64)> = self
            .pipes
            .iter_mut()
            .filter(|(_, p)| !p.done && (p.reset || (p.finished_by_opener && p.finished_by_other)))
            .map(|(key, p)| {
                p.done = true;
                *key
            })
            .collect();
        for key in done {
            for side in [Side::A, Side::B] {
                let id = Self::id(side, key);
                self.engine(side).done(id);
            }
        }
        moved
    }

    /// Lets `to` read what it wants of what the other side wrote on the conversations' streams.
    /// Returns whether it read anything.
    pub fn read(&mut self, to: Side) -> bool {
        let from = to.other();
        let mut moved = false;
        let keys: Vec<(Side, u64)> = self.pipes.keys().copied().collect();
        for key in keys {
            let id = Self::id(to, key);
            loop {
                let pipe = self.pipes.get_mut(&key).expect("pipe");
                let first = key.0 == from && !pipe.arrived;
                let half = if key.0 == from {
                    &mut pipe.from_opener
                } else {
                    &mut pipe.from_other
                };
                if half.items.is_empty() {
                    break;
                }
                let engine = match to {
                    Side::A => &self.a,
                    Side::B => &self.b,
                };
                let wants = match half.items.front() {
                    Some(Item::Frame(frame)) => engine.wants_frame(id, frame),
                    _ => engine.wants(id),
                };
                if !first && !wants {
                    break;
                }
                let pipe = self.pipes.get_mut(&key).expect("pipe");
                pipe.arrived |= key.0 == from;
                let half = if key.0 == from {
                    &mut pipe.from_opener
                } else {
                    &mut pipe.from_other
                };
                let item = half.items.pop_front().expect("not empty");
                moved = true;
                match item {
                    Item::Frame(frame) => {
                        if let Err(problem) =
                            self.engine(to).receive(Stream::Conversation(id), frame)
                        {
                            self.violations.push((to, problem));
                        }
                    }
                    Item::End => {
                        if let Err(problem) = self.engine(to).peer_ended(id) {
                            self.violations.push((to, problem));
                        }
                    }
                }
            }
        }
        moved
    }

    /// Lets both sides act and read until neither has anything more to do.
    pub fn run(&mut self) {
        while self.flow(Side::A) | self.flow(Side::B) {}
    }

    /// The frames, and the end, on a conversation's stream, as `to` names it, that the other
    /// side wrote and `to` has not read.
    pub fn in_flight(&self, to: Side, id: ConversationId) -> usize {
        let key = Self::key(to, id);
        self.pipes.get(&key).map_or(0, |pipe| {
            if key.0 == to {
                pipe.from_other.items.len()
            } else {
                pipe.from_opener.items.len()
            }
        })
    }

    /// Whether the conversation's stream, as `side` names it, is done.
    pub fn done(&self, side: Side, id: ConversationId) -> bool {
        self.pipes.get(&Self::key(side, id)).is_some_and(|p| p.done)
    }

    /// Ends the session, as Portal does once the peer has been gone too long: each side first
    /// takes what its adapter had read ahead of each stream, as many whole frames as fit in the
    /// longest frame, then loses the rest.
    pub fn lose(&mut self) {
        for side in [Side::A, Side::B] {
            let keys: Vec<(Side, u64)> = self.pipes.keys().copied().collect();
            for key in keys {
                let id = Self::id(side, key);
                let pipe = self.pipes.get_mut(&key).expect("pipe");
                let half = if key.0 == side {
                    &mut pipe.from_other
                } else {
                    &mut pipe.from_opener
                };
                let mut read = Vec::new();
                let mut ahead = 0u64;
                while let Some(Item::Frame(frame)) = half.items.front() {
                    let mut bytes = Vec::new();
                    encode(frame, &mut bytes);
                    ahead += bytes.len() as u64;
                    if ahead > self.longest {
                        break;
                    }
                    let Some(Item::Frame(frame)) = half.items.pop_front() else {
                        unreachable!("a frame is at the front")
                    };
                    read.push(frame);
                }
                half.items.clear();
                for frame in read {
                    let _ = self.engine(side).receive(Stream::Conversation(id), frame);
                }
            }
            self.engine(side).lose();
        }
    }
}

impl Link {
    /// Takes every entry of a conversation's journal at `side`, letting it read more of the
    /// conversation's stream as it takes them, until nothing more arrives.
    pub fn drain(&mut self, side: Side, id: ConversationId) -> Vec<Entry> {
        let mut entries = Vec::new();
        loop {
            entries.extend(journal(self.engine(side), id));
            if !self.flow(side.other()) {
                entries.extend(journal(self.engine(side), id));
                return entries;
            }
        }
    }
}
