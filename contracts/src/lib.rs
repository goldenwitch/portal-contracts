// SPDX-License-Identifier: BUSL-1.1
//! The runtime: holds a live session to a contract over a session that carries ordered,
//! reliable streams, one for each conversation and a control stream for each side. It carries
//! the contract's machines, cancellation, pacing, sizes, and limits, and detects a
//! peer that breaks them. It uses no part of the transport beyond those streams.
//!
//! Its core is the [`Engine`]: one member's side of a session, held to a contract the checker
//! accepted, with no I/O. [`wire`] puts its frames on a stream and reads them back.
#![forbid(unsafe_code)]

mod conversations;
mod engine;
pub mod wire;

pub use contracts_check::{self as check, Contract, Side};
#[doc(hidden)]
pub use conversations::MOVES;
pub use engine::{
    ConversationId, Engine, Entry, FRAGMENT, Frame, Granting, Out, Position, Refusal, Sent,
    SessionViolation, Stream, Who,
};
