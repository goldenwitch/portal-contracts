// SPDX-License-Identifier: BUSL-1.1
//! What a contract asks of the session that carries it: the room its precedence keeps, whether
//! that room fits the community's `[session]` settings, and what Portal holds for the session's
//! streams, which *Capped* counts.

use alloc::{string::String, vec::Vec};

use crate::{Capped, Contract, Uncapped};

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

/// What a capped contract and its community's settings let a side compute: the contract's own
/// numbers, and what Portal holds for the session's streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionCapped {
    /// The contract's numbers: what the peer can make the protocol layer hold.
    pub contract: Capped,
    /// The most bytes of the peer's that Portal holds received and not yet read: the most the
    /// peer may hold unacknowledged across its streams.
    pub portal_held: u64,
    /// The most streams the session opens over its life, of both sides. Portal keeps a record
    /// of each finished stream for the session's life, so a side's memory also grows with this
    /// count.
    pub most_streams: u64,
}

impl Contract {
    /// The bytes a side keeps free in the session's window when it writes a part of a message
    /// in a conversation of `kind`: room for each conversation of each kind above it, through
    /// any chain of `precede` lines, to hold a stream's window, as their limits allow. A kind
    /// with nothing above it keeps none, and so does a kind the contract does not have.
    #[must_use]
    pub fn reserve(&self, kind: &str, session: &Session) -> u64 {
        self.kinds
            .iter()
            .filter(|above| self.takes_precedence(above.name(), kind))
            .map(|above| {
                u64::from(above.limit().unwrap_or(0)).saturating_mul(session.stream_window_bytes)
            })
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

    /// The contract's *Capped* numbers for `side`, with what Portal holds under a community's
    /// settings.
    ///
    /// # Errors
    ///
    /// Returns what keeps the contract from being capped for this side, as
    /// [`Contract::capped`] does.
    pub fn capped_in(
        &self,
        side: crate::Side,
        session: &Session,
    ) -> Result<SessionCapped, Vec<Uncapped>> {
        let contract = self.capped(side)?;
        Ok(SessionCapped {
            contract,
            portal_held: session.session_window_bytes,
            most_streams: session.stream_total.saturating_mul(2),
        })
    }
}
