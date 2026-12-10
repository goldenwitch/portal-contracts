// SPDX-License-Identifier: BUSL-1.1
//! What a contract asks of the session that carries it: the room its precedence keeps, and
//! whether that room fits the community's `[session]` settings.

use alloc::{string::String, vec::Vec};

use crate::Contract;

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

/// A kind whose room for the kinds above it does not fit the session's window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfit {
    /// The kind.
    pub kind: String,
    /// The bytes kept for the kinds above it.
    pub reserve: u64,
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

    /// Whether the contract's precedence fits a community's settings: for each kind, the room
    /// it keeps for the kinds above it leaves a stream's window of the session's.
    ///
    /// # Errors
    ///
    /// Returns each kind whose room does not fit.
    pub fn fits(&self, session: &Session) -> Result<(), Vec<Unfit>> {
        let unfit: Vec<Unfit> = self
            .kinds
            .iter()
            .filter_map(|machine| {
                let reserve = self.reserve(machine.name(), session);
                (reserve.saturating_add(session.stream_window_bytes) > session.session_window_bytes)
                    .then(|| Unfit {
                        kind: String::from(machine.name()),
                        reserve,
                    })
            })
            .collect();
        if unfit.is_empty() { Ok(()) } else { Err(unfit) }
    }
}
