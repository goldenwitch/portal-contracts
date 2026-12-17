// SPDX-License-Identifier: BUSL-1.1
//! Every interleaving of two honest sides of a small contract, over a model of Portal's streams,
//! checked against the invariants the protocol layer promises. Where an invariant fails, the
//! explorer reports a trace that leads there: the shortest of those its walk followed. The walk is
//! depth-first and visits each state once, so a shorter trace to the same failure can exist
//! through a state it reached first by a longer path.
//!
//! The model of Portal: each conversation's stream carries each side's frames in order, then
//! that side's end; a reset drops what is still in flight both ways, and reaches the peer's
//! engine whether or not it is reading, even where the peer reset the stream too, crossing it; a side learns of the frames and the end that arrive on a
//! stream as the adapter would, reading a conversation's stream while the engine wants its
//! frames, and a stream of the peer's first frame whatever the engine says. A stream is
//! done for its opener once both halves have ended, or once it has been reset. The session can
//! be lost at any moment, once.

mod support;

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

use contracts::check::{FieldType, Session};
use contracts::{ConversationId, Engine, Entry, Frame, Out, Position, Stream, Who};

/// One of the two engines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum S {
    A,
    B,
}

impl S {
    fn other(self) -> Self {
        match self {
            S::A => S::B,
            S::B => S::A,
        }
    }
    fn i(self) -> usize {
        match self {
            S::A => 0,
            S::B => 1,
        }
    }
}

/// A conversation's stream: the engine that opened it, and its number.
type Key = (S, u64);

#[derive(Clone, Debug)]
enum Item {
    Frame(Frame),
    End,
}

#[derive(Clone, Debug, Default)]
struct Pipe {
    /// What each side has written and the other has not yet read, by writer.
    flight: [VecDeque<Item>; 2],
    /// Each side has ended its half.
    ended: [bool; 2],
    /// Each side has reset the stream: one, or both, crossing.
    resets: [bool; 2],
    /// The kind its opening names.
    kind: Option<String>,
    /// Each side has been told of the peer's reset.
    told_reset: [bool; 2],
    /// The side that did not open it has read its first frame.
    first_read: bool,
    /// Each side has been told the stream is done.
    done: [bool; 2],
}

#[derive(Clone, Debug)]
struct App {
    /// The kinds it opens, each with how many more it opens.
    opens: Vec<(&'static str, u32)>,
    cancels: u32,
    /// Messages the application may still send, so that loops end.
    sends: u32,
    /// Mistakes the application may still make: a message its state does not allow.
    missteps: u32,
    /// How many conversations it has opened.
    opened: u64,
    closed: bool,
    /// The entries taken, by conversation.
    taken: BTreeMap<ConversationId, Vec<Entry>>,
    /// Each conversation's kind, noted when its first entry is taken.
    kinds: BTreeMap<ConversationId, String>,
    /// The conversations it learned have settled.
    settled: Vec<ConversationId>,
    /// The conversations in which it made a mistake.
    misstepped: Vec<ConversationId>,
    /// The peer's openings, in the order their first frames were read.
    arrivals: Vec<Key>,
    /// The peer's openings it has taken in.
    admitted: BTreeSet<Key>,
}

#[derive(Clone, Debug)]
struct World {
    engines: [Engine; 2],
    pipes: BTreeMap<Key, Pipe>,
    control: [VecDeque<Frame>; 2],
    apps: [App; 2],
    lost: bool,
    may_lose: bool,
    /// An application made a mistake, so violations are expected.
    misstepped: bool,
}

#[derive(Clone, Debug)]
enum Event {
    Transmit(S),
    Deliver(S, Key),
    Done(S, Key),
    Settled(S),
    Control(S),
    Open(S, &'static str, String),
    Send(S, ConversationId, String),
    Cancel(S, ConversationId),
    Misstep(S, ConversationId),
    Take(S, ConversationId),
    Close(S),
    Lose,
}

fn key_of(s: S, id: ConversationId) -> Key {
    match id.opener {
        Who::Me => (s, id.number),
        Who::Peer => (s.other(), id.number),
    }
}

fn id_for(s: S, key: Key) -> ConversationId {
    ConversationId {
        opener: if key.0 == s { Who::Me } else { Who::Peer },
        number: key.1,
    }
}

/// Values for a message: for each field, the shortest value that matches it, of at least one
/// byte, or, where the scenario says, the longest.
fn values(engine: &Engine, label: &str) -> Vec<Vec<u8>> {
    let full = FULL.with(std::cell::Cell::get);
    engine
        .contract()
        .message(label)
        .expect("a message")
        .fields
        .iter()
        .map(|field| {
            let length = match field.ty {
                FieldType::Bytes | FieldType::Text if full => field.size as usize,
                FieldType::Bytes | FieldType::Text => 1,
                FieldType::Exact | FieldType::U64 | FieldType::Bool => field.size as usize,
            };
            // The byte 1 is a value of every type: a bool, and one character of text.
            vec![1; length]
        })
        .collect()
}

struct Scenario {
    contract: &'static str,
    /// The kinds each side opens, and how many of each.
    opens: [&'static [(&'static str, u32)]; 2],
    /// Values take their fields' full sizes, rather than one byte.
    full: bool,
    cancels: [u32; 2],
    sends: [u32; 2],
    missteps: [u32; 2],
    may_lose: bool,
}

struct Explorer {
    seen: HashSet<u64>,
    findings: BTreeMap<String, Vec<String>>,
    outcomes: BTreeSet<String>,
    states: usize,
    bound: [u64; 2],
    /// The most each side held at once, anywhere in the walk.
    peak: [u64; 2],
}

impl World {
    fn events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        for s in [S::A, S::B] {
            let engine = &self.engines[s.i()];
            if engine.clone().transmit().is_some() {
                out.push(Event::Transmit(s));
            }
            if !self.control[s.other().i()].is_empty() {
                out.push(Event::Control(s));
            }
            let app = &self.apps[s.i()];
            if self.lost {
                // Nothing more travels; the application can still take its entries.
            }
            if !app.closed && !self.lost {
                for (kind, left) in &app.opens {
                    if *left == 0 {
                        continue;
                    }
                    let machine = engine.contract().kind(kind).expect("kind");
                    for m in machine.states()[0].transitions() {
                        out.push(Event::Open(s, kind, m.label.clone()));
                    }
                }
            }
            if !self.lost {
                for (id, state) in engine.awaiting_me() {
                    let kind = engine.kind_of(id).expect("kind");
                    let machine = engine.contract().kind(kind).expect("kind");
                    if app.sends > 0 {
                        for m in machine.states()[state].transitions() {
                            out.push(Event::Send(s, id, m.label.clone()));
                        }
                    }
                }
                if app.missteps > 0 {
                    // A mistake can be made in any open conversation, whoever's turn it is.
                    let own = (0..app.opened).map(|number| ConversationId {
                        opener: Who::Me,
                        number,
                    });
                    let theirs = self
                        .pipes
                        .keys()
                        .filter(|key| key.0 != s)
                        .map(|key| id_for(s, *key));
                    for id in own.chain(theirs) {
                        if engine.is_open(id) {
                            out.push(Event::Misstep(s, id));
                        }
                    }
                }
                if app.cancels > 0 {
                    for key in self.pipes.keys() {
                        let id = id_for(s, *key);
                        if engine.is_open(id) {
                            out.push(Event::Cancel(s, id));
                        }
                    }
                    // An own conversation whose stream is not yet written.
                    for number in 0..app.opened {
                        let id = ConversationId {
                            opener: Who::Me,
                            number,
                        };
                        if engine.is_open(id) && !self.pipes.contains_key(&key_of(s, id)) {
                            out.push(Event::Cancel(s, id));
                        }
                    }
                }
            }
            for id in engine.journaled() {
                out.push(Event::Take(s, id));
            }
            if engine.clone().settled().is_some() {
                out.push(Event::Settled(s));
            }
            if !app.closed && !self.lost {
                out.push(Event::Close(s));
            }
        }
        if !self.lost {
            for (key, pipe) in &self.pipes {
                for reader in [S::A, S::B] {
                    let writer = reader.other();
                    let reset = pipe.resets[writer.i()] && !pipe.told_reset[reader.i()];
                    let frames = !pipe.flight[writer.i()].is_empty() && self.reads(reader, *key);
                    if reset || frames {
                        out.push(Event::Deliver(reader, *key));
                    }
                }
                // Ending a half acknowledges, and discards, what the peer still sends on it.
                let both_ended = pipe.ended[0] && pipe.ended[1];
                for s in [S::A, S::B] {
                    if !pipe.done[s.i()] && (both_ended || pipe.reset()) {
                        out.push(Event::Done(s, *key));
                    }
                }
            }
            if self.may_lose {
                out.push(Event::Lose);
            }
        }
        out
    }

    /// Whether the reader's adapter reads this stream now: its own conversations while the
    /// engine wants their frames, and a stream of the peer's for its first frame whatever the
    /// engine says, then as the engine wants. A side that has ended or reset its half reads no
    /// more.
    fn reads(&self, reader: S, key: Key) -> bool {
        let pipe = &self.pipes[&key];
        if pipe.ended[reader.i()] || pipe.resets[reader.i()] {
            return false;
        }
        let id = id_for(reader, key);
        let engine = &self.engines[reader.i()];
        if key.0 != reader && !pipe.first_read {
            return true;
        }
        match pipe.flight[reader.other().i()].front() {
            Some(Item::Frame(frame)) => engine.wants_frame(id, frame),
            _ => engine.wants(id),
        }
    }

    fn apply(&mut self, event: &Event) -> Result<(), String> {
        match event {
            Event::Transmit(s) => {
                let out = self.engines[s.i()].transmit().expect("enabled");
                match out {
                    Out::Frame(Stream::Control, frame) => self.control[s.i()].push_back(frame),
                    Out::Frame(Stream::Conversation(id), frame) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        if let Frame::Message {
                            opens: Some(kind), ..
                        } = &frame
                        {
                            pipe.kind = Some(kind.clone());
                        }
                        if !pipe.reset() && !pipe.ended[s.i()] {
                            pipe.flight[s.i()].push_back(Item::Frame(frame));
                        }
                    }
                    Out::Finish(id) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        if !pipe.reset() && !pipe.ended[s.i()] {
                            pipe.ended[s.i()] = true;
                            pipe.flight[s.i()].push_back(Item::End);
                        }
                    }
                    Out::Reset(id) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        // A side resets a stream at most once; the peer may reset it too, before
                        // it hears of this reset, and each then hears of the other's.
                        if !pipe.resets[s.i()] {
                            pipe.resets[s.i()] = true;
                            pipe.flight = Default::default();
                        }
                    }
                    Out::CloseSession => {}
                }
            }
            Event::Control(reader) => {
                let frame = self.control[reader.other().i()]
                    .pop_front()
                    .expect("enabled");
                self.engines[reader.i()]
                    .receive(Stream::Control, frame)
                    .map_err(|v| format!("a violation of the session between honest sides: {v}"))?;
            }
            Event::Deliver(reader, key) => {
                let writer = reader.other();
                let id = id_for(*reader, *key);
                let pipe = self.pipes.get_mut(key).expect("pipe");
                if key.0 != *reader && !pipe.first_read {
                    pipe.first_read = true;
                    self.apps[reader.i()].arrivals.push(*key);
                }
                let item = pipe.flight[writer.i()].pop_front();
                let engine = &mut self.engines[reader.i()];
                match item {
                    Some(Item::Frame(frame)) => engine
                        .receive(Stream::Conversation(id), frame)
                        .map_err(|v| {
                            format!("a violation of the session between honest sides: {v}")
                        })?,
                    Some(Item::End) => engine.peer_ended(id).map_err(|v| {
                        format!("a violation of the session between honest sides: {v}")
                    })?,
                    None => {
                        pipe.told_reset[reader.i()] = true;
                        engine.peer_reset(id).map_err(|v| {
                            format!("a violation of the session between honest sides: {v}")
                        })?;
                    }
                }
            }
            Event::Done(s, key) => {
                let pipe = self.pipes.get_mut(key).expect("pipe");
                pipe.done[s.i()] = true;
                let id = id_for(*s, *key);
                // Portal says how the stream ended: a reset by the peer is reported as one, even
                // to a side that had let the stream go, or had reset it too.
                if pipe.resets[s.other().i()] {
                    pipe.told_reset[s.i()] = true;
                    self.engines[s.i()].peer_reset(id).map_err(|v| {
                        format!("a violation of the session between honest sides: {v}")
                    })?;
                } else {
                    self.engines[s.i()].done(id);
                }
            }
            Event::Settled(s) => {
                let id = self.engines[s.i()].settled().expect("settled");
                let key = key_of(*s, id);
                let pipe = &self.pipes[&key];
                if pipe.reset() {
                    return Err(format!("{s:?} learns a reset conversation settled"));
                }
                // Settling means the peer has taken the conversation's end from its journal.
                let peer = s.other();
                let theirs = id_for(peer, key);
                let app = &self.apps[peer.i()];
                let ended = app.taken.get(&theirs).is_some_and(|entries| {
                    entries
                        .last()
                        .is_some_and(|e| is_end(&self.engines[peer.i()], &app.kinds[&theirs], e))
                });
                if !ended {
                    return Err(format!(
                        "{s:?} learns a conversation settled before the peer took its end"
                    ));
                }
                if self.apps[s.i()].settled.contains(&id) {
                    return Err(format!("{s:?} learns a conversation settled twice"));
                }
                self.apps[s.i()].settled.push(id);
            }
            Event::Open(s, kind, label) => {
                let v = values(&self.engines[s.i()], label);
                if self.engines[s.i()].open(kind, label, v).is_ok() {
                    let app = &mut self.apps[s.i()];
                    let left = app
                        .opens
                        .iter_mut()
                        .find(|(k, _)| k == kind)
                        .expect("a kind it opens");
                    left.1 -= 1;
                    app.opened += 1;
                }
            }
            Event::Send(s, id, label) => {
                let v = values(&self.engines[s.i()], label);
                self.engines[s.i()]
                    .send(*id, label, v)
                    .map_err(|r| format!("an honest send was refused: {r}"))?;
                self.apps[s.i()].sends -= 1;
            }
            Event::Misstep(s, id) => {
                // A label the conversation's kind has, sent where the state does not allow it:
                // the conversation's first message again.
                let engine = &mut self.engines[s.i()];
                let kind = engine.kind_of(*id).expect("kind").to_owned();
                let machine = engine.contract().kind(&kind).expect("kind");
                let label = machine.states()[0].transitions()[0].label.clone();
                let v = values(engine, &label);
                // It ends the conversation, as a violation this side found.
                if engine.send(*id, &label, v) != Err(contracts::Refusal::Violated(*id)) {
                    return Err(format!("{s:?}'s misstep is not refused as a violation"));
                }
                if engine.peek_last(*id).map(|e| &e.to)
                    != Some(&Position::Violation { found_by: Who::Me })
                {
                    return Err(format!(
                        "{s:?}'s misstep does not end the conversation as its violation"
                    ));
                }
                self.apps[s.i()].missteps -= 1;
                self.apps[s.i()].misstepped.push(*id);
                self.misstepped = true;
            }
            Event::Cancel(s, id) => {
                if self.engines[s.i()].cancel(*id, vec![1]).is_ok() {
                    self.apps[s.i()].cancels -= 1;
                }
            }
            Event::Take(s, id) => {
                let kind = self.engines[s.i()].kind_of(*id).expect("held").to_owned();
                self.apps[s.i()].kinds.entry(*id).or_insert(kind);
                let entry = self.engines[s.i()].journal(*id).expect("an entry");
                self.apps[s.i()].taken.entry(*id).or_default().push(entry);
            }
            Event::Close(s) => {
                self.engines[s.i()].close();
                self.apps[s.i()].closed = true;
            }
            Event::Lose => {
                self.lost = true;
                for engine in &mut self.engines {
                    engine.lose();
                }
            }
        }
        for s in [S::A, S::B] {
            let held = self.engines[s.i()].held();
            if held > BOUND.with(|b| b.borrow()[s.i()]) {
                return Err(format!("{s:?} holds {held} bytes, past its bound"));
            }
            // Tighter: a message or reason for each conversation the limits count, and a frame
            // for each opening that waits. The rest of the bound is what an adapter reads ahead.
            let waiting = self.waiting(s);
            let most = HOLDS.with(|h| h.borrow()[s.i()])
                + waiting.len() as u64 * LONGEST.with(std::cell::Cell::get);
            if held > most {
                return Err(format!(
                    "{s:?} holds {held} bytes, past one message for each conversation and a frame for each of {} openings that wait",
                    waiting.len()
                ));
            }
            PEAK.with(|p| {
                let peak = &mut p.borrow_mut()[s.i()];
                *peak = (*peak).max(held);
            });
            self.check_openings(s)?;
        }
        Ok(())
    }

    /// The peer's openings that `s` holds, waiting for their kinds' counts to fall.
    fn waiting(&self, s: S) -> Vec<Key> {
        let engine = &self.engines[s.i()];
        self.apps[s.i()]
            .arrivals
            .iter()
            .filter(|key| {
                let id = id_for(s, **key);
                engine.holds(id) && engine.kind_of(id).is_none()
            })
            .copied()
            .collect()
    }

    /// An opening waits only while its kind is at its limit, so that one of another kind does
    /// not wait behind it, and openings of one kind are taken in the order they arrived.
    fn check_openings(&mut self, s: S) -> Result<(), String> {
        let waiting = self.waiting(s);
        let engine = &self.engines[s.i()];
        let own = (0..self.apps[s.i()].opened).map(|number| ConversationId {
            opener: Who::Me,
            number,
        });
        let theirs = self
            .pipes
            .keys()
            .filter(|key| key.0 != s)
            .map(|key| id_for(s, *key));
        let counted: Vec<&str> = own
            .chain(theirs)
            .filter_map(|id| engine.kind_of(id))
            .collect();
        for key in &waiting {
            let kind = self.pipes[key]
                .kind
                .as_deref()
                .expect("an opening names its kind");
            let limit = engine.contract().kind(kind).expect("kind").limit() as usize;
            let count = counted.iter().filter(|k| **k == kind).count();
            if count < limit {
                return Err(format!(
                    "{s:?} holds an opening of {kind} waiting, with {count} of {limit} counted"
                ));
            }
        }
        let arrivals = self.apps[s.i()].arrivals.clone();
        for key in &arrivals {
            if engine.kind_of(id_for(s, *key)).is_some() {
                self.apps[s.i()].admitted.insert(*key);
            }
        }
        let app = &self.apps[s.i()];
        for (at, key) in arrivals.iter().enumerate() {
            if !waiting.contains(key) {
                continue;
            }
            let kind = &self.pipes[key].kind;
            if arrivals[at + 1..]
                .iter()
                .any(|later| self.pipes[later].kind == *kind && app.admitted.contains(later))
            {
                return Err(format!(
                    "{s:?} took an opening of {kind:?} before one that arrived first"
                ));
            }
        }
        Ok(())
    }

    /// Checks a state no event leaves.
    fn check_end(&self, explorer: &mut Explorer) -> Vec<String> {
        let mut problems = Vec::new();
        for s in [S::A, S::B] {
            let engine = &self.engines[s.i()];
            if !self.lost && !engine.is_finished() {
                problems.push(format!(
                    "{s:?} never finishes its session, though both sides closed"
                ));
            }
            for (id, entries) in &self.apps[s.i()].taken {
                let kind = &self.apps[s.i()].kinds[id];
                let ends: Vec<&Entry> =
                    entries.iter().filter(|e| is_end(engine, kind, e)).collect();
                if ends.len() != 1 || !is_end(engine, kind, entries.last().expect("an entry")) {
                    problems.push(format!(
                        "{s:?}'s conversation does not end exactly once, last: {entries:?}"
                    ));
                }
                if !self.misstepped
                    && entries
                        .iter()
                        .any(|e| matches!(e.to, Position::Violation { .. }))
                {
                    problems.push(format!(
                        "{s:?} records a violation between honest sides: {entries:?}"
                    ));
                }
            }
            // A conversation in which a side made a mistake ends there as a violation it found.
            for id in &self.apps[s.i()].misstepped {
                let last = self.apps[s.i()].taken.get(id).and_then(|e| e.last());
                if last.map(|e| &e.to) != Some(&Position::Violation { found_by: Who::Me }) {
                    problems.push(format!(
                        "{s:?}'s misstep in {id:?} does not end there as its violation: {last:?}"
                    ));
                }
            }
        }
        // A conversation whose stream ended both ways without a reset settles on each side.
        if !self.lost {
            for (key, pipe) in &self.pipes {
                if !pipe.reset() && pipe.ended[0] && pipe.ended[1] {
                    for s in [S::A, S::B] {
                        if !self.apps[s.i()].settled.contains(&id_for(s, *key)) {
                            problems.push(format!("{s:?} never learns {key:?} settled"));
                        }
                    }
                }
            }
        }
        // The two sides agree on what was said: each conversation's messages, by whom, with
        // what label and values, are the same on both sides, except that one side can lack the
        // last of them, which a cancellation or the session's loss cut off.
        let mut ids: BTreeSet<Key> = BTreeSet::new();
        for s in [S::A, S::B] {
            for id in self.apps[s.i()].taken.keys() {
                ids.insert(key_of(s, *id));
            }
        }
        for key in &ids {
            let said = |s: S| -> Vec<(S, String, Vec<Vec<u8>>)> {
                self.apps[s.i()]
                    .taken
                    .get(&id_for(s, *key))
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.message.as_ref())
                    .map(|sent| {
                        let by = if sent.by == Who::Me { s } else { s.other() };
                        (by, sent.label.clone(), sent.values.clone())
                    })
                    .collect()
            };
            let (a, b) = (said(S::A), said(S::B));
            let (short, long) = if a.len() <= b.len() {
                (&a, &b)
            } else {
                (&b, &a)
            };
            if !long.starts_with(short) {
                problems.push(format!(
                    "the sides disagree on what was said in {key:?}: A {a:?}, B {b:?}"
                ));
            }
        }
        // Each conversation's two ends, as an outcome.
        let mut keys: BTreeSet<Key> = BTreeSet::new();
        for s in [S::A, S::B] {
            for id in self.apps[s.i()].taken.keys() {
                keys.insert(key_of(s, *id));
            }
        }
        for key in keys {
            let end = |s: S| -> String {
                self.apps[s.i()]
                    .taken
                    .get(&id_for(s, key))
                    .and_then(|e| e.last())
                    .map_or("none".into(), |e| describe(&e.to, s))
            };
            explorer.outcomes.insert(format!(
                "opener {:?}: {:?} records {}, {:?} records {}{}",
                key.0,
                S::A,
                end(S::A),
                S::B,
                end(S::B),
                if self.lost { " (lost)" } else { "" }
            ));
        }
        problems
    }
}

fn is_end(engine: &Engine, kind: &str, entry: &Entry) -> bool {
    match &entry.to {
        Position::State(n) => engine.contract().kind(kind).expect("kind").end() == *n,
        _ => true,
    }
}

fn describe(position: &Position, s: S) -> String {
    let who = |w: Who| {
        if w == Who::Me {
            format!("{s:?}")
        } else {
            format!("{:?}", s.other())
        }
    };
    match position {
        Position::State(n) => format!("state {n}"),
        Position::Cancelled { by, .. } => format!("cancelled by {}", who(*by)),
        Position::Violation { found_by } => format!("violation found by {}", who(*found_by)),
        Position::Lost => "lost".into(),
    }
}

impl Pipe {
    fn reset(&self) -> bool {
        self.resets[0] || self.resets[1]
    }
}

thread_local! {
    static FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BOUND: std::cell::RefCell<[u64; 2]> = const { std::cell::RefCell::new([0, 0]) };
    /// For each side, one of the peer's messages or reasons, the largest, for each conversation
    /// the limits count.
    static HOLDS: std::cell::RefCell<[u64; 2]> = const { std::cell::RefCell::new([0, 0]) };
    static LONGEST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PEAK: std::cell::RefCell<[u64; 2]> = const { std::cell::RefCell::new([0, 0]) };
}

/// One of the peer's messages or reasons, the largest, for each conversation the limits count:
/// what a side's engine may hold for its conversations.
fn holds(contract: &contracts::Contract, side: contracts::Side) -> u64 {
    let peer = side.other();
    contract
        .kinds()
        .iter()
        .map(|machine| {
            let message = machine
                .states()
                .iter()
                .flat_map(|state| state.transitions())
                .filter_map(|t| contract.message(&t.label))
                .filter(|m| m.side == peer)
                .map(|m| m.fields.iter().map(|f| u64::from(f.size)).sum::<u64>())
                .max()
                .unwrap_or(0);
            let reason = machine.cancel(peer).map_or(0, u64::from);
            u64::from(machine.limit()) * message.max(reason)
        })
        .sum()
}

fn fingerprint(world: &World) -> u64 {
    let mut hasher = DefaultHasher::new();
    format!("{world:?}").hash(&mut hasher);
    hasher.finish()
}

impl Explorer {
    fn walk(&mut self, world: &World, trace: &mut Vec<String>) {
        if !self.seen.insert(fingerprint(world)) {
            return;
        }
        self.states += 1;
        let events = world.events();
        if events.is_empty() {
            for problem in world.check_end(self) {
                self.record(problem, trace);
            }
            return;
        }
        for event in events {
            let mut next = world.clone();
            trace.push(format!("{event:?}"));
            match next.apply(&event) {
                Ok(()) => self.walk(&next, trace),
                Err(problem) => self.record(problem, trace),
            }
            trace.pop();
        }
    }

    fn record(&mut self, problem: String, trace: &[String]) {
        let entry = self.findings.entry(problem).or_default();
        if entry.is_empty() || trace.len() < entry.len() {
            *entry = trace.to_vec();
        }
    }
}

fn explore_one(scenario: &Scenario) -> Explorer {
    let compiled = support::compile(scenario.contract);
    let a = compiled.side("a").unwrap_or(contracts::Side::Zero);
    let contract = compiled.into_contract();
    // The fewest streams the contract fits in, so that the bound is as tight as its rule allows.
    let session = Session {
        stream_limit: contract
            .kinds()
            .iter()
            .map(|k| u64::from(k.limit()))
            .sum::<u64>()
            + 1,
        ..Session::default()
    };
    let bound = [
        contract.bound(a, &session).expect("bounded").most_held,
        contract
            .bound(a.other(), &session)
            .expect("bounded")
            .most_held,
    ];
    FULL.with(|f| f.set(scenario.full));
    BOUND.with(|b| *b.borrow_mut() = bound);
    HOLDS.with(|h| *h.borrow_mut() = [holds(&contract, a), holds(&contract, a.other())]);
    LONGEST.with(|l| l.set(contracts::wire::longest_frame(&contract)));
    PEAK.with(|p| *p.borrow_mut() = [0, 0]);
    let app = |i: usize| App {
        opens: scenario.opens[i].to_vec(),
        cancels: scenario.cancels[i],
        sends: scenario.sends[i],
        missteps: scenario.missteps[i],
        opened: 0,
        closed: false,
        taken: BTreeMap::new(),
        kinds: BTreeMap::new(),
        settled: Vec::new(),
        misstepped: Vec::new(),
        arrivals: Vec::new(),
        admitted: BTreeSet::new(),
    };
    let mut engines = [
        Engine::new(contract.clone(), a),
        Engine::new(contract.clone(), a.other()),
    ];
    for engine in &mut engines {
        for kind in contract.kinds() {
            engine.learn_settled(kind.name()).expect("a kind");
        }
    }
    let world = World {
        engines,
        pipes: BTreeMap::new(),
        control: Default::default(),
        apps: [app(0), app(1)],
        lost: false,
        may_lose: scenario.may_lose,
        misstepped: false,
    };
    let mut explorer = Explorer {
        seen: HashSet::new(),
        findings: BTreeMap::new(),
        outcomes: BTreeSet::new(),
        states: 0,
        bound,
        peak: [0, 0],
    };
    explorer.walk(&world, &mut Vec::new());
    explorer.peak = PEAK.with(|p| *p.borrow());
    explorer
}

fn report(name: &str, explorer: &Explorer) {
    println!(
        "== {name}: {} states, bound {:?}, most held {:?}",
        explorer.states, explorer.bound, explorer.peak
    );
    for outcome in &explorer.outcomes {
        println!("   outcome: {outcome}");
    }
    for (problem, trace) in &explorer.findings {
        println!("!! {problem}");
        for step in trace {
            println!("     {step}");
        }
    }
}

const ASK: &str = "\
kind ask = a:Req(q bytes 4) answer
answer = b:Yes(x bytes 4) / b:No
limit ask 1
cancel ask a 8
cancel ask b 8
";

const FEED: &str = "\
kind feed = a:Start(q bytes 1) items
items = b:Item(x bytes 1) items / b:Done
limit feed 1
pace feed b 1
cancel feed a 4
";

/// A message larger than one part, and an answer, either side may cancel.
const PUT: &str = "\
kind put = a:Put(data bytes 17000) answer
answer = b:Ok(x bytes 4) / b:No
limit put 1
cancel put a 8
cancel put b 8
";

/// Two kinds, one each side opens.
const BOTH: &str = "\
kind ask = a:Req(q bytes 4) answer
answer = b:Yes(x bytes 4) / b:No
kind tell = b:Tell(x bytes 2) a:Ack
limit ask 1
limit tell 1
cancel ask a 8
cancel tell b 8
";

/// Two kinds of one message each, from `a`, one at a time.
const ONE_WAY: &str = "\
kind ping = a:Ping(x bytes 1)
kind note = a:Note(x bytes 1)
limit ping 1
limit note 1
";

fn base(contract: &'static str, kind: &'static str) -> Scenario {
    let opens: &'static [(&'static str, u32)] = match kind {
        "ask" => &[("ask", 1)],
        "feed" => &[("feed", 1)],
        "put" => &[("put", 1)],
        _ => unreachable!("a kind of the scenarios"),
    };
    Scenario {
        contract,
        opens: [opens, &[]],
        full: false,
        cancels: [0, 0],
        sends: [4, 4],
        missteps: [0, 0],
        may_lose: false,
    }
}

#[test]
#[ignore = "an explorer, run by hand: cargo test -p contracts --release --test explore -- --ignored --nocapture"]
fn explore() {
    let runs: Vec<(&str, Scenario)> = vec![
        ("ask: no cancel, no loss", base(ASK, "ask")),
        (
            "ask: either side may cancel",
            Scenario {
                cancels: [1, 1],
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: the session may be lost",
            Scenario {
                may_lose: true,
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: either side may cancel, and the session may be lost",
            Scenario {
                cancels: [1, 1],
                may_lose: true,
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: the asker makes a mistake",
            Scenario {
                missteps: [1, 0],
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: the answerer makes a mistake",
            Scenario {
                missteps: [0, 1],
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: both make a mistake, and their resets may cross",
            Scenario {
                missteps: [1, 1],
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: a side makes a mistake, and the session may be lost",
            Scenario {
                missteps: [1, 1],
                may_lose: true,
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: two asks, one at a time",
            Scenario {
                opens: [&[("ask", 2)], &[]],
                ..base(ASK, "ask")
            },
        ),
        (
            "feed: paced, the asker may cancel",
            Scenario {
                cancels: [1, 0],
                sends: [1, 3],
                ..base(FEED, "feed")
            },
        ),
        (
            "feed: paced, the asker may cancel, and the session may be lost",
            Scenario {
                cancels: [1, 0],
                sends: [1, 2],
                may_lose: true,
                ..base(FEED, "feed")
            },
        ),
        (
            "put: full-size values in parts, either side may cancel",
            Scenario {
                full: true,
                cancels: [1, 1],
                ..base(PUT, "put")
            },
        ),
        (
            "put: full-size values in parts, cancelled or lost",
            Scenario {
                full: true,
                cancels: [1, 0],
                may_lose: true,
                ..base(PUT, "put")
            },
        ),
        (
            "both: each side opens, the openings cross",
            Scenario {
                opens: [&[("ask", 1)], &[("tell", 1)]],
                sends: [1, 1],
                ..base(BOTH, "ask")
            },
        ),
        (
            "one way: a second ping waits, and a note does not wait behind it",
            Scenario {
                opens: [&[("ping", 2), ("note", 1)], &[]],
                sends: [0, 0],
                ..base(ONE_WAY, "ask")
            },
        ),
    ];
    let mut failed = false;
    for (name, scenario) in &runs {
        let explorer = explore_one(scenario);
        report(name, &explorer);
        failed |= !explorer.findings.is_empty();
        if scenario.full {
            // The check of what is held reaches a whole message of full size, so a side that held
            // one byte more than the rule allows would fail it.
            let largest = 17_000;
            assert!(
                explorer.peak.iter().any(|peak| *peak >= largest),
                "{name}: the most held, {:?}, never reaches a whole message",
                explorer.peak
            );
        }
    }
    assert!(!failed, "an invariant failed; see above");
}
