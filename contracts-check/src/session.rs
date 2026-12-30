// SPDX-License-Identifier: BUSL-1.1
//! What a contract asks of the session that carries it: the room it needs in the session's
//! window, the streams its limits hold open, and whether both fit the community's `[session]` settings.

use alloc::{string::String, vec::Vec};
use core::cmp::Reverse;

use crate::{Contract, Side};

/// A community's `[session]` settings, as Portal's manifest gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    /// The most streams one side holds open at once.
    pub stream_limit: u64,
    /// The most streams one side opens over the session's life.
    pub stream_total: u64,
    /// The most bytes one side holds unacknowledged on one stream.
    pub stream_window_bytes: u64,
    /// The most bytes one side holds unacknowledged across its streams.
    pub session_window_bytes: u64,
}

impl Default for Session {
    /// Portal's defaults.
    fn default() -> Self {
        Self {
            stream_limit: 64,
            stream_total: (1 << 63) - 1,
            stream_window_bytes: 1 << 20,
            session_window_bytes: 16 << 20,
        }
    }
}

/// Something a contract asks of a session that the community's settings do not give.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// One side may hold more unacknowledged at once than `session_window_bytes`, so that its
    /// conversations could wait for room that others have taken.
    Room {
        /// The side.
        side: Side,
        /// The label of a message it sends, since a contract has no name for it.
        sends: Option<String>,
        /// The most bytes it may hold ([`Contract::room`]).
        room: u64,
        /// The community's `session_window_bytes`.
        session_window_bytes: u64,
        /// The kinds that take the most of it, at most three, the most first.
        most: Vec<Holds>,
    },
    /// The streams of its own that one side may hold open at once under the contract's limits, its
    /// control stream among them, are more than `stream_limit`.
    Streams {
        /// The most that either side may ([`Contract::streams`]).
        streams: u64,
        /// The community's `stream_limit`.
        stream_limit: u64,
    },
}

/// What a side holds unacknowledged, at most, in conversations of one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holds {
    /// The kind.
    pub kind: String,
    /// Its limit.
    pub limit: u32,
    /// The bytes in each conversation ([`Contract::holds`]).
    pub each: u64,
}

impl core::fmt::Display for Unfit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Room {
                side,
                sends,
                room,
                session_window_bytes,
                most,
            } => {
                match sends {
                    Some(label) => write!(f, "the side that sends `{label}`")?,
                    None => write!(f, "{side}")?,
                }
                write!(
                    f,
                    " may hold {room} bytes unacknowledged at once, past the session_window_bytes of {session_window_bytes}, the most of it in"
                )?;
                for (at, holds) in most.iter().enumerate() {
                    let comma = if at == 0 { "" } else { "," };
                    let Holds { kind, limit, each } = holds;
                    write!(f, "{comma} {kind} ({limit} of {each})")?;
                }
                f.write_str(
                    "; give the community a larger window, or lower a kind's limit or that side's pace in it",
                )
            }
            Self::Streams {
                streams,
                stream_limit,
            } => write!(
                f,
                "the limits let one side hold {streams} streams of its own open at once, its control stream among them, past the stream_limit of {stream_limit}"
            ),
        }
    }
}

impl Contract {
    /// The most streams of its own that either side holds open at once under the contract: one for
    /// each conversation that the limits let it open, and its control stream.
    #[must_use]
    pub fn streams(&self) -> u64 {
        let opened_by = |side| {
            self.kinds
                .iter()
                .filter(|machine| machine.states()[0].sender() == Some(side))
                .map(|machine| u64::from(machine.limit()))
                .fold(1, u64::saturating_add)
        };
        opened_by(Side::Zero).max(opened_by(Side::One))
    }

    /// Whether the contract fits a community's settings: what each side may hold unacknowledged is
    /// at most `session_window_bytes`, and the streams that its limits let either side open, with
    /// its control stream, are at most `stream_limit`.
    ///
    /// # Errors
    ///
    /// Returns each side whose room does not fit, then the streams needed if they do not fit.
    pub fn fits(&self, session: &Session) -> Result<(), Vec<Unfit>> {
        let mut unfit: Vec<Unfit> = Side::BOTH
            .into_iter()
            .filter(|&side| self.room(side, session) > session.session_window_bytes)
            .map(|side| Unfit::Room {
                side,
                sends: self
                    .messages
                    .iter()
                    .find(|message| message.side == side)
                    .map(|message| message.label.clone()),
                room: self.room(side, session),
                session_window_bytes: session.session_window_bytes,
                most: self.most(side, session),
            })
            .collect();
        let streams = self.streams();
        if streams > session.stream_limit {
            unfit.push(Unfit::Streams {
                streams,
                stream_limit: session.stream_limit,
            });
        }
        if unfit.is_empty() { Ok(()) } else { Err(unfit) }
    }

    /// The kinds that `side` may hold the most in, at most three, the most first.
    fn most(&self, side: Side, session: &Session) -> Vec<Holds> {
        let mut most: Vec<Holds> = self
            .kinds
            .iter()
            .map(|machine| Holds {
                kind: String::from(machine.name()),
                limit: machine.limit(),
                each: self.holds(machine, side, session),
            })
            .collect();
        most.sort_by_key(|h| Reverse(u64::from(h.limit).saturating_mul(h.each)));
        most.retain(|h| h.each > 0);
        most.truncate(3);
        most
    }
}
