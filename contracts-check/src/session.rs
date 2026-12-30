// SPDX-License-Identifier: BUSL-1.1
//! What a contract asks of the session that carries it: the room its precedence keeps, the
//! streams its limits hold open, and whether both fit the community's `[session]` settings.

use alloc::{string::String, vec::Vec};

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
    /// A kind whose room for the kinds above it, with a stream's window, does not fit the
    /// session's window.
    Precedence {
        /// The kind.
        kind: String,
        /// The bytes kept for the kinds above it.
        reserve: u64,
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

impl core::fmt::Display for Unfit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Precedence { kind, reserve } => write!(
                f,
                "kind {kind} keeps {reserve} bytes for the kinds above it, which leaves no stream's window in the session's"
            ),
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
    /// The bytes a side keeps free in the session's window when it writes a part of a message
    /// in a conversation of `kind`: room for each conversation of each kind above it, directly
    /// or through a chain of kinds, to hold a stream's window, as their limits allow. A kind
    /// with nothing above it keeps none, and so does a kind the contract does not have.
    #[must_use]
    pub fn reserve(&self, kind: &str, session: &Session) -> u64 {
        self.kinds
            .iter()
            .filter(|above| self.takes_precedence(above.name(), kind))
            .map(|above| u64::from(above.limit()).saturating_mul(session.stream_window_bytes))
            .fold(0, u64::saturating_add)
    }

    /// Whether `above` takes precedence over `below` through some chain of `precede` lines.
    #[must_use]
    pub fn takes_precedence(&self, above: &str, below: &str) -> bool {
        let mut seen: Vec<&str> = Vec::new();
        let mut waiting = alloc::vec![above];
        while let Some(name) = waiting.pop() {
            let Some(machine) = self.kind(name) else {
                continue;
            };
            for next in machine.precedes() {
                if next == below {
                    return true;
                }
                if !seen.contains(&next) {
                    seen.push(next);
                    waiting.push(next);
                }
            }
        }
        false
    }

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

    /// Whether the contract fits a community's settings: for each kind, the room it keeps for
    /// the kinds above it leaves a stream's window of the session's; and the streams that its
    /// limits let either side open, with its control stream, are at most `stream_limit`.
    ///
    /// # Errors
    ///
    /// Returns each kind whose room does not fit, then the streams needed if they do not fit.
    pub fn fits(&self, session: &Session) -> Result<(), Vec<Unfit>> {
        let mut unfit: Vec<Unfit> = self
            .kinds
            .iter()
            .filter_map(|machine| {
                let reserve = self.reserve(machine.name(), session);
                (reserve.saturating_add(session.stream_window_bytes) > session.session_window_bytes)
                    .then(|| Unfit::Precedence {
                        kind: String::from(machine.name()),
                        reserve,
                    })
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
}
