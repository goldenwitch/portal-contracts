// SPDX-License-Identifier: BUSL-1.1
//! The runtime: holds a live session to a contract over a reliable, ordered byte stream,
//! carrying what the contract says and detecting what breaks it. It knows nothing of the
//! transport beyond that stream.
//!
//! Its core is the [`Engine`]: one member's side of a session, held to a contract the checker
//! accepted, with no I/O.
#![forbid(unsafe_code)]

mod engine;

pub use contracts_check::{self as check, Contract};
pub use engine::{
    ConversationId, Engine, Entry, Frame, Granting, Position, Refusal, Sent, SessionViolation,
    UnknownSide, Who, WireId,
};
