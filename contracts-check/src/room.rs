// SPDX-License-Identifier: BUSL-1.1
//! The room a contract needs in the session's window: the most bytes that a side can hold
//! unacknowledged in one conversation of each kind, and in all of them together.

use alloc::{vec, vec::Vec};

use crate::{Contract, FRAGMENT, Machine, Message, Session, Side};

/// The most bytes a length or a count takes on the wire.
const NUMBER: u64 = 10;
/// A `Credit`: its length, its tag, and its total.
const CREDIT: u64 = 1 + 1 + NUMBER;
/// A side's control stream carries one `Close` and at most one `Fatal`.
const CONTROL: u64 = (1 + 1 + NUMBER) + (1 + 1);

/// The bytes a number takes on the wire.
fn number(mut n: u64) -> u64 {
    let mut bytes = 1;
    while n >= 0x80 {
        n >>= 7;
        bytes += 1;
    }
    bytes
}

/// A frame of `body` bytes, with its length.
fn framed(body: u64) -> u64 {
    number(body).saturating_add(body)
}

/// The most bytes a message takes on the wire, as an `Opening` of `kind` where one is given.
fn message_bytes(message: &Message, kind: Option<&str>) -> u64 {
    let string = |s: &str| framed(s.len() as u64);
    let sizes = message.fields.iter().map(|f| u64::from(f.size));
    let weight: u64 = sizes.clone().sum();
    let head = 1
        + kind.map_or(0, string)
        + string(&message.label)
        + number(message.fields.len() as u64)
        + sizes.map(number).sum::<u64>();
    let part = FRAGMENT as u64;
    let whole = weight / part * framed(1 + part);
    let rest = match weight % part {
        0 => 0,
        rest => framed(1 + rest),
    };
    framed(head) + whole + rest
}

impl Contract {
    /// The most bytes `side` can hold unacknowledged in one conversation of `machine`, whatever
    /// the peer's application takes: what it can send before it needs the peer's turn or credit,
    /// with the reason it may cancel with and the credit it gives. None where the contract sets
    /// no such number, since the side can go on as long as it likes.
    #[must_use]
    pub fn ahead(&self, machine: &Machine, side: Side) -> Option<u64> {
        let turns = self.turns(machine, side);
        let sent = match (machine.pace(side).map(u64::from), turns.again) {
            (None, 0) => turns.once,
            (None, _) => return None,
            // As many messages as the credit allows, each the largest; and of those that a turn
            // has only once, no more than it has.
            (Some(window), again) => window
                .saturating_mul(turns.largest)
                .min(turns.once.saturating_add(window.saturating_mul(again))),
        };
        let reason = machine
            .cancel(side)
            .map_or(0, |r| framed(1 + framed(r.into())));
        let given = machine
            .pace(side.other())
            .map_or(0, |window| u64::from(window) * CREDIT);
        Some(sent.saturating_add(reason).saturating_add(given))
    }

    /// The most bytes `side` can hold unacknowledged in one conversation of `machine` in a
    /// community of these settings: what the contract lets it, and at most a stream's window.
    #[must_use]
    pub fn holds(&self, machine: &Machine, side: Side, session: &Session) -> u64 {
        let window = session.stream_window_bytes;
        self.ahead(machine, side).map_or(window, |n| n.min(window))
    }

    /// The most bytes `side` can hold unacknowledged across the session: each conversation that
    /// the limits allow, holding the most it can, and its control stream.
    #[must_use]
    pub fn room(&self, side: Side, session: &Session) -> u64 {
        self.kinds()
            .iter()
            .map(|m| u64::from(m.limit()).saturating_mul(self.holds(m, side, session)))
            .fold(CONTROL, u64::saturating_add)
    }

    /// `session` with the least `stream_limit` and `session_window_bytes` in which no side waits
    /// for a stream or for room in the window: what to mint a community with for this contract.
    #[must_use]
    pub fn session(&self, session: &Session) -> Session {
        let [zero, one] = Side::BOTH.map(|side| self.room(side, session));
        Session {
            stream_limit: self.streams(),
            session_window_bytes: zero.max(one).max(session.stream_window_bytes),
            ..*session
        }
    }
}

/// What a side can send in one turn of its own, before the peer has to send a message.
struct Turns {
    /// The most bytes of messages that a turn has only once.
    once: u64,
    /// The bytes of the largest message that a turn can have again and again, or 0.
    again: u64,
    /// The bytes of the largest message.
    largest: u64,
}

impl Contract {
    /// Each walk is over the states of a finite machine, and visits each at most once, or as many
    /// times as there are states, so it ends.
    fn turns(&self, machine: &Machine, side: Side) -> Turns {
        let states = machine.states();
        let mine = |at: usize| states[at].sender() == Some(side);
        // The side's messages: the state each is sent in, the one it leads to, and its bytes.
        let moves: Vec<(usize, usize, u64)> = (0..states.len())
            .filter(|&at| mine(at))
            .flat_map(|at| states[at].transitions().iter().map(move |t| (at, t)))
            .map(|(at, t)| {
                let opens = (at == 0).then(|| machine.name());
                let message = self.message(&t.label).expect("a message of the contract");
                (at, t.to, message_bytes(message, opens))
            })
            .collect();
        // A turn has a message again if it can come back to the state it was sent in.
        let comes_back = |from: usize, to: usize| {
            let mut seen = vec![false; states.len()];
            let mut todo = vec![to];
            while let Some(at) = todo.pop() {
                if at == from {
                    return true;
                }
                if mine(at) && !core::mem::replace(&mut seen[at], true) {
                    todo.extend(states[at].transitions().iter().map(|t| t.to));
                }
            }
            false
        };
        let mut turns = Turns {
            once: 0,
            again: 0,
            largest: 0,
        };
        let mut single = Vec::new();
        for &(from, to, bytes) in &moves {
            turns.largest = turns.largest.max(bytes);
            if comes_back(from, to) {
                turns.again = turns.again.max(bytes);
                single.push((from, to, 0));
            } else {
                single.push((from, to, bytes));
            }
        }
        // The most bytes of a path, where a message that can come again counts for none: no path
        // has another more than once, so none is longer than there are states.
        let mut after = vec![0u64; states.len()];
        for _ in 0..states.len() {
            for &(from, to, bytes) in &single {
                after[from] = after[from].max(bytes.saturating_add(after[to]));
            }
        }
        turns.once = after.into_iter().max().unwrap_or(0);
        turns
    }
}
