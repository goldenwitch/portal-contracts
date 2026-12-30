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
        let cost = |from: usize, label: &str| {
            let opens = (from == 0).then(|| machine.name());
            self.message(label).map_or(0, |m| message_bytes(m, opens))
        };
        let states = machine.states();
        let mine = |at: usize| states[at].sender() == Some(side);
        let largest = (0..states.len())
            .filter(|&at| mine(at))
            .flat_map(|at| states[at].transitions().iter().map(move |t| (at, t)))
            .map(|(at, t)| cost(at, &t.label))
            .max()
            .unwrap_or(0);
        let credit = machine
            .pace(side)
            .map(|window| u64::from(window).saturating_mul(largest));
        let turn = longest_turn(machine, side, &cost);
        let sent = match (turn, credit) {
            (Some(turn), Some(credit)) => turn.min(credit),
            (turn, credit) => turn.or(credit)?,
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

/// The most bytes `side` can send in one turn of its own, or none where a turn can go on for
/// ever. The walk visits each state once, so it ends for every machine.
fn longest_turn(machine: &Machine, side: Side, cost: &dyn Fn(usize, &str) -> u64) -> Option<u64> {
    #[derive(Clone, Copy)]
    enum Seen {
        No,
        Open,
        Done(u64),
    }
    let states = machine.states();
    let mut seen = vec![Seen::No; states.len()];
    let mut longest = 0;
    for start in 0..states.len() {
        // A walk in depth over the states in which the side sends, without recursion: each entry
        // is a state and the next of its transitions to follow.
        let mut path: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some((at, next)) = path.pop() {
            if states[at].sender() != Some(side) {
                seen[at] = Seen::Done(0);
            }
            if matches!(seen[at], Seen::Done(_)) {
                continue;
            }
            seen[at] = Seen::Open;
            let Some(transition) = states[at].transitions().get(next) else {
                let turn = states[at]
                    .transitions()
                    .iter()
                    .map(|t| match seen[t.to] {
                        Seen::Done(after) => after.saturating_add(cost(at, &t.label)),
                        Seen::No | Seen::Open => 0,
                    })
                    .max()
                    .unwrap_or(0);
                seen[at] = Seen::Done(turn);
                longest = longest.max(turn);
                continue;
            };
            path.push((at, next + 1));
            match seen[transition.to] {
                Seen::Open => return None,
                Seen::Done(_) => {}
                Seen::No => path.push((transition.to, 0)),
            }
        }
    }
    Some(longest)
}
