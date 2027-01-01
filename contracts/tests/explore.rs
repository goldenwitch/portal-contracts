// SPDX-License-Identifier: BUSL-1.1
//! Every interleaving of two honest sides of a small contract, over a model of Portal's streams,
//! checked against the invariants the protocol layer promises. Where an invariant fails, the
//! explorer reports the shortest trace it found that leads there.
//!
//! The model of Portal: each conversation's stream carries each side's frames in order, then
//! that side's end; a reset drops what is still in flight both ways, and reaches the peer's
//! engine whether or not it is reading; a side learns of the frames and the end that arrive on a
//! stream as the adapter would, reading a conversation's stream while the engine wants its
//! frames, and a stream of the peer's first frame whatever the engine says. A stream is
//! done for its opener once both halves have ended, or once it has been reset. The session can
//! be lost at any moment, once.

mod support;

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};

use contracts::check::{FieldType, Session};
use contracts::{ConversationId, Engine, Entry, Frame, MOVES, Out, Position, Stream, Who};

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
    /// Who reset the stream first.
    reset: Option<S>,
    /// Each side has been told of the peer's reset.
    told_reset: [bool; 2],
    /// The side that did not open it has read its first frame.
    first_read: bool,
    /// Each side has been told the stream is done.
    done: [bool; 2],
}

#[derive(Clone, Debug)]
struct App {
    opens: u32,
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
}

#[derive(Clone, Debug)]
struct World {
    engines: [Engine; 2],
    pipes: BTreeMap<Key, Pipe>,
    control: [VecDeque<Frame>; 2],
    apps: [App; 2],
    /// The conversations with a frame that is being written.
    writing: [BTreeSet<ConversationId>; 2],
    lost: bool,
    may_lose: bool,
    /// An application made a mistake, so violations are expected.
    misstepped: bool,
}

#[derive(Clone, Debug)]
enum Event {
    Transmit(S),
    Written(S, ConversationId),
    Deliver(S, Key),
    Done(S, Key),
    Settled(S),
    Control(S),
    Open(S, String),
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
/// byte.
fn values(engine: &Engine, label: &str) -> Vec<Vec<u8>> {
    engine
        .contract()
        .message(label)
        .expect("a message")
        .fields
        .iter()
        .map(|field| {
            let length = match field.ty {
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
    /// The kind each side opens, and how many.
    opens: [(Option<&'static str>, u32); 2],
    cancels: [u32; 2],
    sends: [u32; 2],
    missteps: [u32; 2],
    may_lose: bool,
}

struct Explorer {
    /// From where to where conversations went, on either side.
    moves: BTreeSet<(&'static str, &'static str)>,
    seen: HashSet<u64>,
    findings: BTreeMap<String, Vec<String>>,
    outcomes: BTreeSet<String>,
    states: usize,
    bound: [u64; 2],
}

impl World {
    fn events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        for s in [S::A, S::B] {
            let engine = &self.engines[s.i()];
            // Letting go of a stream that was reset gives nothing to do on it.
            if engine.has_due() || engine.clone().transmit().is_some() {
                out.push(Event::Transmit(s));
            }
            let writing = self.writing[s.i()].iter();
            out.extend(writing.map(|id| Event::Written(s, *id)));
            if !self.control[s.other().i()].is_empty() {
                out.push(Event::Control(s));
            }
            let app = &self.apps[s.i()];
            if self.lost {
                // Nothing more travels; the application can still take its entries.
            }
            if !app.closed && app.opens > 0 && !self.lost {
                let kind = self.scenario_kind(s);
                if let Some(kind) = kind {
                    let machine = engine.contract().kind(kind).expect("kind");
                    for m in machine.states()[0].transitions() {
                        out.push(Event::Open(s, m.label.clone()));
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
                    let reset = pipe.reset == Some(writer) && !pipe.told_reset[reader.i()];
                    let frames = !pipe.flight[writer.i()].is_empty() && self.reads(reader, *key);
                    if reset || frames {
                        out.push(Event::Deliver(reader, *key));
                    }
                }
                // Ending a half acknowledges, and discards, what the peer still sends on it.
                let both_ended = pipe.ended[0] && pipe.ended[1];
                for s in [S::A, S::B] {
                    if !pipe.done[s.i()] && (both_ended || pipe.reset.is_some()) {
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

    fn scenario_kind(&self, s: S) -> Option<&'static str> {
        SCENARIO_KINDS.with(|k| k.borrow()[s.i()])
    }

    /// Whether the reader's adapter reads this stream now: its own conversations while the
    /// engine wants their frames, and a stream of the peer's for its first frame whatever the
    /// engine says, then as the engine wants. A side that has ended or reset its half reads no
    /// more.
    fn reads(&self, reader: S, key: Key) -> bool {
        let pipe = &self.pipes[&key];
        if pipe.ended[reader.i()] || pipe.reset == Some(reader) {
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
                let Some(out) = self.engines[s.i()].transmit() else {
                    return Ok(());
                };
                if let Out::Frame(Stream::Conversation(id), _) = out {
                    let first = self.writing[s.i()].insert(id);
                    assert!(first, "one frame at a time");
                }
                match out {
                    Out::Frame(Stream::Control, frame) => self.control[s.i()].push_back(frame),
                    Out::Frame(Stream::Conversation(id), frame) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        if pipe.reset.is_none() && !pipe.ended[s.i()] {
                            pipe.flight[s.i()].push_back(Item::Frame(frame));
                        }
                    }
                    Out::Finish(id) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        if pipe.reset.is_none() && !pipe.ended[s.i()] {
                            pipe.ended[s.i()] = true;
                            pipe.flight[s.i()].push_back(Item::End);
                        }
                    }
                    Out::Reset(id) => {
                        let pipe = self.pipes.entry(key_of(*s, id)).or_default();
                        if pipe.reset.is_none() {
                            pipe.reset = Some(*s);
                            pipe.flight = Default::default();
                        }
                    }
                    Out::CloseSession => {}
                }
            }
            Event::Written(s, id) => {
                self.writing[s.i()].remove(id);
                self.engines[s.i()].written(*id);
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
                if key.0 != *reader {
                    pipe.first_read = true;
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
                // to a side that had let the stream go.
                if pipe.reset == Some(s.other()) {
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
                if pipe.reset.is_some() {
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
            Event::Open(s, label) => {
                let kind = self.scenario_kind(*s).expect("kind");
                let v = values(&self.engines[s.i()], label);
                if self.engines[s.i()].open(kind, label, v).is_ok() {
                    self.apps[s.i()].opens -= 1;
                    self.apps[s.i()].opened += 1;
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
                let _ = engine.send(*id, &label, v);
                self.apps[s.i()].missteps -= 1;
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
                    let ids = engine.held_ids();
                    if ids.into_iter().any(|id| engine.has_unwritten(id)) {
                        return Err("something is to be written after the session".into());
                    }
                }
            }
        }
        for s in [S::A, S::B] {
            let held = self.engines[s.i()].held();
            if held > BOUND.with(|b| b.borrow()[s.i()]) {
                return Err(format!("{s:?} holds {held} bytes, past its bound"));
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
        }
        // A conversation whose stream ended both ways without a reset settles on each side.
        if !self.lost {
            for (key, pipe) in &self.pipes {
                if pipe.reset.is_none() && pipe.ended[0] && pipe.ended[1] {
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

/// What the adapter and an application ask of a conversation, to decide what to do.
fn answers(engine: &Engine, id: ConversationId) -> impl PartialEq + std::fmt::Debug {
    (
        engine.kind_of(id).map(str::to_owned),
        engine.is_open(id),
        engine.holds(id),
        engine.wants(id),
        engine.awaits_me(id),
        engine.peek_next(id).cloned(),
        engine.peek_last(id).cloned(),
    )
}

impl World {
    /// Where each conversation is, on each side.
    fn places(&self) -> Vec<(S, (ConversationId, &'static str))> {
        let sides = [S::A, S::B];
        let keys = self.pipes.keys();
        let ids = keys.flat_map(|key| sides.map(|s| (s, id_for(s, *key))));
        let held = |s: S| {
            self.engines[s.i()]
                .held_ids()
                .into_iter()
                .map(move |id| (s, id))
        };
        let all: BTreeSet<_> = ids.chain(sides.into_iter().flat_map(held)).collect();
        let place = |(s, id): (S, ConversationId)| (s, (id, self.engines[s.i()].place(id)));
        all.into_iter().map(place).collect()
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

thread_local! {
    static SCENARIO_KINDS: std::cell::RefCell<[Option<&'static str>; 2]> =
        const { std::cell::RefCell::new([None, None]) };
    static BOUND: std::cell::RefCell<[u64; 2]> = const { std::cell::RefCell::new([0, 0]) };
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
            let applied = next.apply(&event);
            for (s, moved) in next.places() {
                let from = world.engines[s.i()].place(moved.0);
                self.moves.insert((from, moved.1));
            }
            for (before, engine) in world.engines.iter().zip(&mut next.engines) {
                // What the adapter takes after each change.
                let changed = engine.take_changed();
                engine.take_freed();
                let ids = before.held_ids().into_iter().chain(engine.held_ids());
                for id in ids.filter(|id| !changed.contains(id)) {
                    assert_eq!(
                        answers(before, id),
                        answers(engine, id),
                        "{id:?}, {event:?}"
                    );
                    let written = before.has_unwritten(id) && !engine.has_unwritten(id);
                    assert!(!written, "{id:?} is all written, {event:?}");
                }
            }
            match applied {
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
    let session = Session::default();
    let bound = [
        contract.bound(a, &session).expect("bounded").most_held,
        contract
            .bound(a.other(), &session)
            .expect("bounded")
            .most_held,
    ];
    SCENARIO_KINDS.with(|k| *k.borrow_mut() = [scenario.opens[0].0, scenario.opens[1].0]);
    BOUND.with(|b| *b.borrow_mut() = bound);
    let app = |i: usize| App {
        opens: scenario.opens[i].1,
        cancels: scenario.cancels[i],
        sends: scenario.sends[i],
        missteps: scenario.missteps[i],
        opened: 0,
        closed: false,
        taken: BTreeMap::new(),
        kinds: BTreeMap::new(),
        settled: Vec::new(),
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
        writing: Default::default(),
        misstepped: false,
    };
    let mut explorer = Explorer {
        seen: HashSet::new(),
        findings: BTreeMap::new(),
        outcomes: BTreeSet::new(),
        states: 0,
        bound,
        moves: BTreeSet::new(),
    };
    explorer.walk(&world, &mut Vec::new());
    explorer
}

fn report(name: &str, explorer: &Explorer) {
    println!(
        "== {name}: {} states, bound {:?}",
        explorer.states, explorer.bound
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

fn base(contract: &'static str, kind: &'static str) -> Scenario {
    Scenario {
        contract,
        opens: [(Some(kind), 1), (None, 0)],
        cancels: [0, 0],
        sends: [4, 4],
        missteps: [0, 0],
        may_lose: false,
    }
}

#[test]
#[ignore = "takes a minute, and CI runs it: CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true cargo test --release -p contracts --test explore -- --ignored"]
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
            "ask: the asker cancels or errs, and the session may be lost",
            Scenario {
                cancels: [1, 0],
                sends: [0, 0],
                missteps: [1, 0],
                may_lose: true,
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: two asks, unanswered, and a mistake in each",
            Scenario {
                opens: [(Some("ask"), 2), (None, 0)],
                sends: [0, 0],
                missteps: [2, 0],
                ..base(ASK, "ask")
            },
        ),
        (
            "ask: two asks, one at a time",
            Scenario {
                opens: [(Some("ask"), 2), (None, 0)],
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
    ];
    let mut failed = false;
    let mut moves = BTreeSet::new();
    let explorers = std::thread::scope(|scope| {
        let explore = |(name, scenario)| (name, scope.spawn(move || explore_one(scenario)));
        let running: Vec<_> = runs.iter().map(|(n, s)| (n, s)).map(explore).collect();
        let done = |(name, run): (_, std::thread::ScopedJoinHandle<_>)| (name, run.join());
        running.into_iter().map(done).collect::<Vec<_>>()
    });
    for (name, explorer) in explorers {
        let explorer = explorer.expect("explored");
        report(name, &explorer);
        failed |= !explorer.findings.is_empty();
        moves.extend(explorer.moves);
    }
    assert!(!failed, "an invariant failed; see above");
    let unseen: Vec<_> = MOVES.iter().filter(|m| !moves.contains(m)).collect();
    assert!(unseen.is_empty(), "moves that never came up: {unseen:?}");
}
