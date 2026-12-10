// SPDX-License-Identifier: BUSL-1.1
//! The bound on what the library holds for a member, as `spec/bounds.md` gives it. The library
//! holds each of the peer's bytes for a slot: a conversation counted against its kind's limit,
//! which holds at most one of the peer's messages or reasons and a frame read ahead of it; an
//! opening that waits for its kind's count to fall, which holds its first frame; or the control
//! stream, which holds a frame read ahead.

use crate::{Contract, Session, Side};

/// The most bytes of a message's values one part carries.
pub const FRAGMENT: usize = 16384;

/// The most bytes a number takes on the wire.
const NUMBER: u64 = 10;

/// What the library holds for a member, at most, at any moment of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The most bytes of values in one message, or of one reason for cancelling, the peer can
    /// send.
    pub largest_message: u64,
    /// The most slots the library holds at once: conversations, openings that wait, and the
    /// control stream. An implementation's own cost for each is fixed.
    pub slots: u64,
    /// The most bytes of the peer's the library holds at once.
    pub most_held: u64,
}

/// The longest frame a contract lets either side send, its length included, at most: the most
/// bytes a side reads ahead of what it has given a conversation.
#[must_use]
pub fn longest_frame(contract: &Contract) -> u64 {
    let string = |len: u64| NUMBER + len;
    let kind = contract
        .kinds()
        .iter()
        .map(|k| k.name().len() as u64)
        .max()
        .unwrap_or(0);
    let mut longest = (1 + FRAGMENT as u64).max(1 + NUMBER);
    for message in contract.messages() {
        let frame = 1
            + string(kind)
            + string(message.label.len() as u64)
            + NUMBER
            + message.fields.len() as u64 * NUMBER;
        longest = longest.max(frame);
    }
    for machine in contract.kinds() {
        for side in Side::BOTH {
            if let Some(reason) = machine.cancel(side) {
                longest = longest.max(1 + string(reason.into()));
            }
        }
    }
    NUMBER + longest
}

pub(crate) fn bound(contract: &Contract, side: Side, session: &Session) -> Bound {
    let peer = side.other();
    let frame = longest_frame(contract);
    let weight = |label: &str| -> u64 {
        contract
            .message(label)
            .filter(|m| m.side == peer)
            .map_or(0, |m| m.fields.iter().map(|&size| u64::from(size)).sum())
    };
    let mut largest_message = 0u64;
    let mut slots = 0u64;
    let mut most_held = 0u64;
    for machine in contract.kinds() {
        let message = machine
            .states()
            .iter()
            .flat_map(|state| state.moves())
            .map(|m| weight(&m.label))
            .max()
            .unwrap_or(0);
        let reason = machine.cancel(peer).map_or(0, u64::from);
        let held = message.max(reason);
        largest_message = largest_message.max(held);
        let limit = u64::from(machine.limit());
        slots = slots.saturating_add(limit);
        most_held = most_held.saturating_add(limit.saturating_mul(held.saturating_add(frame)));
    }
    let others = session.stream_limit.saturating_add(1);
    Bound {
        largest_message,
        slots: slots.saturating_add(others),
        most_held: most_held.saturating_add(others.saturating_mul(frame)),
    }
}
