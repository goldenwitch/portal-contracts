// SPDX-License-Identifier: BUSL-1.1
//! The room a contract needs in the session's window, checked: every interleaving of two honest
//! sides of a small contract, over a model of Portal's streams that counts the bytes each side
//! holds unacknowledged. No conversation passes what [`Contract::ahead`] gives, and the session
//! never passes the sum over the limits.
//!
//! The model: a side's bytes on a stream arrive in order, and its peer's side of Portal holds
//! them until the peer's adapter reads them, as the engine wants its frames. A side acknowledges
//! what it has read at any later moment, and in any case ahead of the next bytes it writes on
//! that stream, as Portal does (`pump` in its `pipe.rs`). A side that ends its half reads, and so
//! acknowledges, all that still arrives.

mod support;

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};

use contracts::check::{FieldType, Session, Side};
use contracts::wire::encode;
use contracts::{ConversationId, Engine, Frame, Out, Stream, Who};

/// The engine that opened a stream, and the stream's number.
type Key = (usize, u64);

#[derive(Clone, Debug, PartialEq)]
enum Item {
    Frame(Frame),
    End,
    /// The bytes read so far of the other direction, and whether its end was.
    Ack(u64, bool),
}

/// One side's half of a stream.
#[derive(Clone, Debug, Default)]
struct Half {
    kind: String,
    wire: VecDeque<Item>,
    /// What arrived and the peer has not read.
    unread: VecDeque<Item>,
    written: u64,
    acked: u64,
    end_acked: bool,
    ended: bool,
    /// What the peer has read, and has said it has.
    read: (u64, bool),
    said: (u64, bool),
    done: bool,
}

#[derive(Clone, Debug)]
struct World {
    engines: [Engine; 2],
    halves: BTreeMap<(Key, usize), Half>,
    opens: [u32; 2],
    sends: u32,
    cancels: u32,
}

#[derive(Clone, Debug)]
enum Event {
    Transmit(usize),
    Arrive(Key, usize),
    Read(Key, usize),
    Say(Key, usize),
    Take(usize, ConversationId),
    Open(usize, String),
    Send(usize, ConversationId, String),
    Cancel(usize, ConversationId),
}

fn key_of(s: usize, id: ConversationId) -> Key {
    (if id.opener == Who::Me { s } else { 1 - s }, id.number)
}

fn id_of(s: usize, key: Key) -> ConversationId {
    let opener = if key.0 == s { Who::Me } else { Who::Peer };
    ConversationId {
        opener,
        number: key.1,
    }
}

fn length(frame: &Frame) -> u64 {
    let mut bytes = Vec::new();
    encode(frame, &mut bytes);
    bytes.len() as u64
}

/// The largest values a message can carry.
fn values(engine: &Engine, label: &str) -> Vec<Vec<u8>> {
    let message = engine.contract().message(label).expect("a message");
    let largest = |field: &contracts::check::Field| match field.ty {
        FieldType::Bool => vec![1],
        _ => vec![b'x'; field.size as usize],
    };
    message.fields.iter().map(largest).collect()
}

impl World {
    fn events(&self) -> Vec<Event> {
        let mut events = Vec::new();
        for s in 0..2 {
            let engine = &self.engines[s];
            if support::next(&mut engine.clone()).is_some() {
                events.push(Event::Transmit(s));
            }
            for id in engine.journaled() {
                events.push(Event::Take(s, id));
            }
            if self.opens[s] > 0 {
                let side = engine.side();
                let kinds = engine.contract().kinds().iter();
                for kind in kinds.filter(|k| k.states()[0].sender() == Some(side)) {
                    events.push(Event::Open(s, kind.name().into()));
                }
            }
            for (id, state) in engine.awaiting_me().into_iter().filter(|_| self.sends > 0) {
                let kind = engine.contract().kind(engine.kind_of(id).expect("a kind"));
                for t in kind.expect("a kind").states()[state].transitions() {
                    events.push(Event::Send(s, id, t.label.clone()));
                }
            }
            for (key, _) in self
                .halves
                .keys()
                .filter(|(_, w)| *w == s && self.cancels > 0)
            {
                if engine.is_open(id_of(s, *key)) {
                    events.push(Event::Cancel(s, id_of(s, *key)));
                }
            }
        }
        for ((key, writer), half) in &self.halves {
            let reader = 1 - writer;
            if !half.wire.is_empty() {
                events.push(Event::Arrive(*key, *writer));
            }
            let id = id_of(reader, *key);
            let engine = &self.engines[reader];
            let discards = self.halves.get(&(*key, reader)).is_some_and(|h| h.ended);
            let wants = match half.unread.front() {
                Some(Item::Frame(frame)) => {
                    discards || half.read.0 == 0 || engine.wants_frame(id, frame)
                }
                Some(_) => discards || engine.wants(id),
                None => false,
            };
            if wants {
                events.push(Event::Read(*key, *writer));
            }
            if half.read != half.said {
                events.push(Event::Say(*key, *writer));
            }
        }
        events
    }

    /// Acknowledges what `writer`'s peer has read of its half.
    fn say(&mut self, key: Key, writer: usize) {
        let half = self.halves.entry((key, writer)).or_default();
        if half.read != half.said {
            half.said = half.read;
            let (read, end) = half.read;
            let back = self.halves.entry((key, 1 - writer)).or_default();
            back.wire.push_back(Item::Ack(read, end));
        }
    }

    fn settle(&mut self, key: Key) {
        for s in 0..2 {
            let theirs = self.halves.get(&(key, 1 - s)).is_some_and(|h| h.said.1);
            let half = self.halves.entry((key, s)).or_default();
            if half.end_acked && theirs && !half.done {
                half.done = true;
                self.engines[s].done(id_of(s, key));
            }
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Transmit(s) => match support::next(&mut self.engines[s]).expect("enabled") {
                Out::Frame(Stream::Conversation(id), frame) => {
                    let key = key_of(s, id);
                    self.say(key, 1 - s);
                    let kind = self.engines[s].kind_of(id).expect("a kind").to_owned();
                    let half = self.halves.entry((key, s)).or_default();
                    half.kind = kind;
                    half.written += length(&frame);
                    half.wire.push_back(Item::Frame(frame));
                }
                Out::Finish(id) => {
                    let key = key_of(s, id);
                    self.say(key, 1 - s);
                    let half = self.halves.entry((key, s)).or_default();
                    half.ended = true;
                    half.wire.push_back(Item::End);
                }
                other => panic!("honest sides that stay open give {other:?}"),
            },
            Event::Arrive(key, writer) => {
                let half = self.halves.get_mut(&(key, writer)).expect("a half");
                match half.wire.pop_front().expect("enabled") {
                    Item::Ack(read, end) => {
                        // It says what `1 - writer` wrote that was read.
                        let back = self.halves.get_mut(&(key, 1 - writer)).expect("a half");
                        back.acked = read;
                        back.end_acked |= end;
                    }
                    item => half.unread.push_back(item),
                }
                self.settle(key);
            }
            Event::Read(key, writer) => {
                let reader = 1 - writer;
                let discards = self.halves.get(&(key, reader)).is_some_and(|h| h.ended);
                let half = self.halves.get_mut(&(key, writer)).expect("a half");
                let id = id_of(reader, key);
                match half.unread.pop_front().expect("enabled") {
                    Item::Frame(frame) => {
                        half.read.0 += length(&frame);
                        if !discards {
                            let taken =
                                self.engines[reader].receive(Stream::Conversation(id), frame);
                            taken.expect("an honest frame");
                        }
                    }
                    Item::End => {
                        half.read.1 = true;
                        if !discards {
                            self.engines[reader].peer_ended(id).expect("an honest end");
                        }
                    }
                    Item::Ack(..) => unreachable!("taken as it arrives"),
                }
            }
            Event::Say(key, writer) => {
                self.say(key, writer);
                self.settle(key);
            }
            Event::Take(s, id) => {
                self.engines[s].journal(id).expect("an entry");
            }
            Event::Open(s, kind) => {
                let machine = self.engines[s].contract().kind(&kind).expect("a kind");
                let label = machine.states()[0].transitions()[0].label.clone();
                let first = values(&self.engines[s], &label);
                self.opens[s] -= 1;
                let _ = self.engines[s].open(&kind, &label, first);
            }
            Event::Send(s, id, label) => {
                let message = values(&self.engines[s], &label);
                self.engines[s]
                    .send(id, &label, message)
                    .expect("an allowed message");
                self.sends -= 1;
            }
            Event::Cancel(s, id) => {
                self.cancels -= 1;
                let reason = vec![b'r'; 4];
                let _ = self.engines[s].cancel(id, reason);
            }
        }
        for engine in &mut self.engines {
            assert!(engine.is_filed(), "{engine:?}");
            // What the adapter takes after each change.
            engine.take_changed();
            engine.take_freed();
        }
    }
}

/// Explores every interleaving, and returns the most each side held in one conversation of each
/// kind.
fn explore(
    text: &str,
    opens: [u32; 2],
    sends: u32,
    cancels: u32,
) -> BTreeMap<(String, usize), u64> {
    let contract = support::compile(text).into_contract();
    let session = Session::default();
    let engine = |side| {
        let mut engine = Engine::new(contract.clone(), side);
        engine.set_session(&session);
        engine
    };
    let start = World {
        engines: [engine(Side::Zero), engine(Side::One)],
        halves: BTreeMap::new(),
        opens,
        sends,
        cancels,
    };
    let mut most: BTreeMap<(String, usize), u64> = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut todo = vec![start];
    while let Some(world) = todo.pop() {
        for event in world.events() {
            let mut next = world.clone();
            next.apply(event.clone());
            for (s, side) in Side::BOTH.into_iter().enumerate() {
                let mut all = 0;
                for ((_, writer), half) in &next.halves {
                    if *writer != s || half.kind.is_empty() {
                        continue;
                    }
                    let held = half.written - half.acked;
                    let kind = contract.kind(&half.kind).expect("a kind");
                    if let Some(ahead) = contract.ahead(kind, side) {
                        assert!(
                            held <= ahead,
                            "{} holds {held} of {ahead} after {event:?}",
                            half.kind
                        );
                    }
                    let at = most.entry((half.kind.clone(), s)).or_default();
                    *at = held.max(*at);
                    all += held;
                }
                assert!(
                    all <= contract.room(side, &session),
                    "{all} held after {event:?}"
                );
            }
            let mut hash = DefaultHasher::new();
            format!("{next:?}").hash(&mut hash);
            if seen.insert(hash.finish()) {
                todo.push(next);
            }
        }
    }
    println!("{} states; held at most {most:?}", seen.len());
    most
}

/// The bytes that `ahead` gives, for the kind and the side.
fn ahead(text: &str, kind: &str, s: usize) -> u64 {
    let contract = support::compile(text).into_contract();
    let machine = contract.kind(kind).expect("a kind");
    contract.ahead(machine, Side::BOTH[s]).expect("a number")
}

#[test]
fn turns_bound_what_a_side_holds() {
    // Each side sends two messages in its turn, and the turns go round.
    const TURNS: &str = "\
kind talk = a:A(x bytes 9) more
more = a:B(x bytes 5) reply
reply = b:C(x bytes 7) again
again = b:D over
over = a:A(x bytes 9) more / a:E
limit talk 1
";
    let most = explore(TURNS, [1, 1], 5, 0);
    // An `Opening`'s kind is counted, and a turn that opens the conversation is the longest.
    assert_eq!(most[&("talk".into(), 0)], ahead(TURNS, "talk", 0));
    assert_eq!(most[&("talk".into(), 1)], ahead(TURNS, "talk", 1));
}

#[test]
fn credit_bounds_what_a_paced_side_holds() {
    // `Ask` comes first among the labels, so the side that sends the data is side 1.
    const PACED: &str = "\
kind copy = b:Ask sending
sending = a:Data(x bytes 9) sending / a:Done
limit copy 1
pace copy a 2
";
    let most = explore(PACED, [1, 1], 3, 0);
    assert_eq!(most[&("copy".into(), 1)], ahead(PACED, "copy", 1));
}

#[test]
fn the_limits_bound_what_a_side_holds_as_conversations_follow_one_another() {
    // The next conversation opens while bytes of the last can still be unacknowledged.
    const FOLLOW: &str = "\
kind note = a:Note(x bytes 9)
limit note 1
cancel note b 0
";
    explore(FOLLOW, [3, 0], 0, 1);
}

#[test]
fn a_reason_for_cancelling_is_counted() {
    const CANCELLED: &str = "\
kind copy = b:Ask sending
sending = a:Data(x bytes 9) sending / a:Done
limit copy 1
pace copy a 2
cancel copy a 4
";
    let most = explore(CANCELLED, [1, 0], 2, 1);
    assert_eq!(most[&("copy".into(), 1)], ahead(CANCELLED, "copy", 1));
}

#[test]
fn the_sum_over_the_kinds_bounds_what_a_side_holds() {
    const TWO: &str = "\
kind stop = a:Stop
kind note = a:Note(x bytes 9)
limit stop 1
limit note 2
";
    let most = explore(TWO, [2, 0], 0, 0);
    assert_eq!(most[&("stop".into(), 0)], ahead(TWO, "stop", 0));
    assert_eq!(most[&("note".into(), 0)], ahead(TWO, "note", 0));
}
