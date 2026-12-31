// SPDX-License-Identifier: BUSL-1.1
//! The behavior layer: connects an application to the conversations a contract defines, as
//! [the behavior proposal](../../proposals/behaviors.md) describes.
//!
//! - **Behaviors** carry the protocol into the world. Each is bound to a message the peer sends
//!   in a kind of conversation, to the kind's ends, or to its conversations settling, and is
//!   started, and not waited for, when that happens.
//! - **Sources** carry the world into the protocol. Each is bound to sending states of this
//!   side's in a kind, and is asked for a message while its conversation is in them and its
//!   pacing allows one.
//! - **A context** is a conversation's own data, which does not change: what the application
//!   gave when it opened the conversation, or what it derived from the opening message. Each
//!   binding of the conversation reads it.
//!
//! - **A window** binds a behavior to a span of a conversation's messages rather than to each.
//! - **An action** opens a conversation, and can await its entries in order itself
//!   ([`Running::open_awaited`]).
//!
//! Most applications use the typed bindings that `contracts-build` generates from a contract
//! file, which [`include_contract!`] includes and [`typed`] supports: `docs/quick-start.md` and
//! `docs/bindings.md` walk through them. They run on the untyped layer here: [`Bindings`]
//! gathers behaviors, sources, and windows by kind and label, refusing a set that leaves a
//! sending state without a source, and [`Bindings::run`] runs them over a side started by the
//! Portal adapter. The `testing` feature adds a module, `testing`, with what a test of two sides
//! needs.
#![forbid(unsafe_code)]

mod bindings;
mod running;
#[cfg(feature = "testing")]
pub mod testing;
pub mod typed;

use std::fmt;
use std::future::Future;
use std::pin::Pin;

pub use bindings::{Bindings, Selection, Trigger, Unbound, Window};
pub use running::{Awaiting, Running, SideView, Taken};

// The types of the protocol layer and the Portal adapter that this crate's API, and the code
// generated from a contract, take or return, so that an application can name them without
// depending on those crates.
pub use contracts::{Contract, ConversationId, Refusal, SessionViolation, Side, Who};
pub use contracts_portal::{Contracted, Session};

/// Includes the bindings `contracts-build` generated from the contract file `<name>.<ext>`, as
/// the module `name`.
///
/// ```text
/// contracts_behaviors::include_contract!(rescue);
/// ```
#[macro_export]
macro_rules! include_contract {
    ($name:ident) => {
        #[allow(
            clippy::all,
            clippy::pedantic,
            missing_docs,
            unused_qualifications,
            non_camel_case_types,
            non_snake_case,
            non_upper_case_globals
        )]
        pub mod $name {
            include!(concat!(env!("OUT_DIR"), "/", stringify!($name), ".rs"));
        }
    };
}

/// A future that runs on its own.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// A message: its label, and a value for each of its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub label: String,
    pub values: Vec<Vec<u8>>,
}

impl Message {
    /// A message with these values.
    pub fn new(label: &str, values: Vec<Vec<u8>>) -> Self {
        Self {
            label: label.to_owned(),
            values,
        }
    }
}

/// How a conversation ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The kind's end, reached by this message.
    Finished(Message),
    /// A side cancelled it, with this reason.
    Cancelled { by: Who, reason: Vec<u8> },
    /// A side found that the other, or its own application, broke the contract in it.
    Violation { found_by: Who },
    /// The session ended first.
    Lost,
}

/// Why a source could not supply a message. Where the contract lets this side cancel the
/// conversation, the reason goes to the peer, cut to the length the contract allows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Failed {
    pub reason: Vec<u8>,
}

impl Failed {
    /// A failure with this reason, such as `Failed::new("the disk is gone")`. A reason is text
    /// on the wire: bytes that are not UTF-8 are read as it reads them.
    pub fn new(reason: impl Into<Vec<u8>>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the source failed: {}",
            String::from_utf8_lossy(&self.reason)
        )
    }
}

impl std::error::Error for Failed {}

/// What a source answers with.
pub type Answer<'a> = Pin<Box<dyn Future<Output = Result<Message, Failed>> + Send + 'a>>;

/// Supplies this side's messages in a conversation, from the world.
pub trait Source: Send + 'static {
    /// The next message, for the conversation in `state`, one of the states the source is bound
    /// to. It is asked again only once its answer has been handed to the conversation's stream,
    /// which takes up to 64 KiB more than Portal has room for, so at most one message of this
    /// side's waits behind that.
    fn next(&mut self, state: usize) -> Answer<'_>;
}

impl Source for Box<dyn Source> {
    fn next(&mut self, state: usize) -> Answer<'_> {
        (**self).next(state)
    }
}
