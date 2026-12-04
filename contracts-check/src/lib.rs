// SPDX-License-Identifier: BUSL-1.1
//! The checker: judges a contract before a member uses it. It is a library of its own, with no
//! I/O and no async, so a minter, a build, or a member loading its key can use it without a
//! runtime.
//!
//! [`check`] reads a contract written in the [notation](crate#notation) below, and either returns
//! the [`Contract`], with the state machine of each kind of conversation it defines, or each
//! [`Error`] it found. A contract it returns meets the conditions the protocol layer's foundation
//! puts on its machines:
//!
//! - each state that is not an end has one side that may send, and the messages leaving it have
//!   distinct labels;
//! - an end has no messages leaving it, so a conversation that reaches one has ended;
//! - an end can be reached from each state;
//! - the machines are finite: a rule refers to itself, or to a rule that leads back to it, only
//!   as the last thing it does, and only after a message.
//!
//! # Notation
//!
//! ```text
//! # A comment runs to the end of its line.
//! kind run_command = desk:Run(argv) running
//! running = output running / outcome
//! output  = rescue:Stdout(bytes) / rescue:Stderr(bytes)
//! outcome = rescue:Exited(code) / rescue:Failed(reason)
//! ```
//!
//! A rule starts at the beginning of a line, and a line that starts with white space continues
//! the rule above it. `kind` marks a rule as a kind of conversation. A message is a side, a
//! colon, a label, and optionally its fields in parentheses. Sequence is juxtaposition,
//! alternatives are separated by `/`, `*`, `+` and `?` repeat or make optional what they follow,
//! and parentheses group. `kind`, `end`, `pace`, `cancel`, `limit`, and `precede` are reserved.
//!
//! A state that a rule begins is named by the rule; the state a conversation finishes in is
//! `end`; any other state is named by what remains of the conversation from it, in canonical
//! form.
//!
//! A field can say the most bytes its value may take, after its name: `Stdout(bytes 65536)`.
//!
//! Four kinds of line declare more about a kind of conversation:
//!
//! - `cancel kind side reason`: `side` may cancel conversations of `kind`, with a reason of at
//!   most `reason` bytes. A side without one may not; a side that only cancels is a side of the
//!   contract too.
//! - `limit kind most`: at most `most` conversations of `kind` are open at once.
//! - `precede kind below`: `kind` takes precedence over `below`, and so over each kind `below`
//!   takes precedence over. A side keeps room in the session's window for each conversation of
//!   the kinds above a kind when it writes that kind's messages ([`Contract::reserve`]). A kind
//!   that takes precedence needs a limit, and no kind takes precedence over itself through any
//!   chain of these lines.
//! - `pace kind side window`, below.
//!
//! A line `pace kind side window` paces `side`'s messages in conversations of `kind` with credit:
//! `side` sends within the credit its peer grants, which counts messages and rises with each grant.
//! The peer may grant at most `window` messages beyond those it has consumed, and starts with
//! `window` granted, so the side's first message does not wait for a grant.
//!
//! ```text
//! cancel run_command desk 64
//! limit run_command 8
//! pace run_command rescue 16
//! precede run_command upload
//! ```
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod capped;
mod machine;
mod session;
mod syntax;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};
use core::fmt;

pub use capped::{Capped, Uncapped};
pub use session::{Session, SessionCapped, Unfit};
pub use syntax::{Field, Message};

/// Reads and judges a contract.
///
/// # Errors
///
/// Returns each problem found, with the line it was found on where it has one. A contract with a
/// problem in its notation is not judged further.
pub fn check(text: &str) -> Result<Contract, Vec<Error>> {
    let grammar = syntax::parse(text)?;
    machine::judge(&grammar)
}

/// A contract the checker accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    sides: Vec<String>,
    messages: BTreeMap<String, Message>,
    kinds: Vec<Machine>,
    canonical: String,
}

impl Contract {
    /// The sides the contract names, in order of name.
    #[must_use]
    pub fn sides(&self) -> &[String] {
        &self.sides
    }

    /// The machine of each kind of conversation, in order of name.
    #[must_use]
    pub fn kinds(&self) -> &[Machine] {
        &self.kinds
    }

    /// The machine of the kind of conversation of this name.
    #[must_use]
    pub fn kind(&self, name: &str) -> Option<&Machine> {
        self.kinds.iter().find(|kind| kind.name == name)
    }

    /// The message of this label: which side sends it, and its fields.
    #[must_use]
    pub fn message(&self, label: &str) -> Option<&Message> {
        self.messages.get(label)
    }

    /// What the peer can make `side` hold, if the contract is capped for it, or each reason it
    /// is not. The bound counts the bytes of the peer's values in the journals of conversations
    /// open at once; what the side itself sends, and what its application has taken from the
    /// journals, are not the peer's doing and are outside it.
    ///
    /// # Errors
    ///
    /// Returns each kind of conversation, or value, that keeps the contract from being capped
    /// for this side.
    pub fn capped(&self, side: &str) -> Result<Capped, Vec<Uncapped>> {
        capped::capped(self, side)
    }

    /// The contract in canonical form: two writings of one contract have the same canonical
    /// form, and two contracts that differ in a name do not.
    #[must_use]
    pub fn canonical(&self) -> &str {
        &self.canonical
    }
}

/// The state machine of a kind of conversation. Its first state is the one a conversation of
/// the kind starts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    name: String,
    states: Vec<State>,
    pacing: BTreeMap<String, u32>,
    cancelling: BTreeMap<String, u32>,
    limit: Option<u32>,
    /// The kinds this one takes precedence over, as its `precede` lines name them.
    below: BTreeSet<String>,
}

impl Machine {
    /// The kind's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The machine's states; the first is its initial state.
    #[must_use]
    pub fn states(&self) -> &[State] {
        &self.states
    }

    /// The window that paces this side's messages in conversations of the kind, if they are
    /// paced: the most messages its peer may grant beyond those it has consumed, and the credit
    /// the side starts with.
    #[must_use]
    pub fn pace(&self, side: &str) -> Option<u32> {
        self.pacing.get(side).copied()
    }

    /// Whether this side may cancel conversations of the kind, and if so the most bytes its
    /// reason may take.
    #[must_use]
    pub fn cancel(&self, side: &str) -> Option<u32> {
        self.cancelling.get(side).copied()
    }

    /// The most conversations of the kind that may be open at once, if the contract says.
    #[must_use]
    pub fn limit(&self) -> Option<u32> {
        self.limit
    }

    /// The kinds this one takes precedence over directly, as its `precede` lines name them.
    pub fn precedes(&self) -> impl Iterator<Item = &str> {
        self.below.iter().map(String::as_str)
    }

    /// The index of the state of this name.
    #[must_use]
    pub fn state(&self, name: &str) -> Option<usize> {
        self.states.iter().position(|state| state.name == name)
    }

    /// The state a message of this label leads to from `from`, if `from` allows it.
    #[must_use]
    pub fn step(&self, from: usize, label: &str) -> Option<usize> {
        self.states
            .get(from)?
            .moves
            .iter()
            .find(|m| m.label == label)
            .map(|m| m.to)
    }
}

/// A state of a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    name: String,
    sender: Option<String>,
    moves: Vec<Move>,
}

impl State {
    /// The state's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The side that may send in this state, or none for an end.
    #[must_use]
    pub fn sender(&self) -> Option<&str> {
        self.sender.as_deref()
    }

    /// The messages the state allows, in order of label, each with the state it leads to.
    #[must_use]
    pub fn moves(&self) -> &[Move] {
        &self.moves
    }

    /// Whether the state is an end: no message leaves it.
    #[must_use]
    pub fn is_end(&self) -> bool {
        self.moves.is_empty()
    }
}

/// A message a state allows, and the state it leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Move {
    /// The message's label.
    pub label: String,
    /// The index of the state it leads to.
    pub to: usize,
}

/// A problem the checker found, with the line it was found on where it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The line the problem was found on.
    pub line: Option<usize>,
    /// The problem.
    pub problem: Problem,
}

impl Error {
    pub(crate) fn at(line: usize, problem: Problem) -> Self {
        Self {
            line: Some(line),
            problem,
        }
    }

    pub(crate) fn anywhere(problem: Problem) -> Self {
        Self {
            line: None,
            problem,
        }
    }
}

/// What the checker found wrong with a contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The notation could not be read.
    Syntax(String),
    /// Two rules have this name.
    DuplicateRule(String),
    /// `rule` refers to `name`, which no rule defines.
    UndefinedRule {
        /// The rule that refers to it.
        rule: String,
        /// The name no rule defines.
        name: String,
    },
    /// No kind of conversation uses this rule.
    UnusedRule(String),
    /// The contract marks no rule as a kind of conversation.
    NoKinds,
    /// The contract names more than two sides.
    TooManySides(Vec<String>),
    /// Two messages with this label differ in their side or their fields.
    InconsistentMessage(String),
    /// `rule` refers to `through`, which leads back to `rule`, somewhere other than as the last
    /// thing it does, so the grammar does not describe a finite machine.
    NotRegular {
        /// The rule.
        rule: String,
        /// The rule it refers to, which leads back to it.
        through: String,
    },
    /// This rule can lead back to itself before any message is sent.
    Unguarded(String),
    /// In this state of this kind, both sides may send.
    MixedState {
        /// The kind of conversation.
        kind: String,
        /// The state.
        state: String,
    },
    /// In this state of this kind, two ways forward begin with a message of this label.
    Ambiguous {
        /// The kind of conversation.
        kind: String,
        /// The state.
        state: String,
        /// The label both ways begin with.
        label: String,
    },
    /// This state of this kind could be an end, yet messages leave it, so a side in it cannot
    /// tell whether the conversation has ended.
    EndWithMoves {
        /// The kind of conversation.
        kind: String,
        /// The state.
        state: String,
    },
    /// No end can be reached from this state of this kind.
    NoEnd {
        /// The kind of conversation.
        kind: String,
        /// The state.
        state: String,
    },
    /// This kind's machine has more states than the checker will build.
    TooManyStates(String),
    /// A declaration names a kind of conversation the contract does not have.
    UnknownKind {
        /// The declaration: `pace`, `cancel`, `limit`, or `precede`.
        declaration: String,
        /// The name it gives.
        kind: String,
    },
    /// A `pace` line paces a side that sends nothing in this kind of conversation.
    PaceSilentSide {
        /// The kind of conversation.
        kind: String,
        /// The side.
        side: String,
    },
    /// A declaration is made twice for this kind of conversation, or this side of it.
    DuplicateDeclaration {
        /// The declaration: `pace`, `cancel`, `limit`, or `precede`.
        declaration: String,
        /// The kind of conversation.
        kind: String,
        /// The side, for a declaration about one, or the kind below, for `precede`.
        side: Option<String>,
    },
    /// These kinds take precedence over one another in a cycle.
    PrecedenceCycle(Vec<String>),
    /// This kind takes precedence over another and has no limit, so the room it needs is not
    /// known.
    PrecedenceWithoutLimit(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        fmt::Display::fmt(&self.problem, f)
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(message) => f.write_str(message),
            Self::DuplicateRule(name) => write!(f, "two rules are named `{name}`"),
            Self::UndefinedRule { rule, name } => {
                write!(f, "`{rule}` refers to `{name}`, which no rule defines")
            }
            Self::UnusedRule(name) => write!(f, "no kind of conversation uses `{name}`"),
            Self::NoKinds => f.write_str("no rule is marked as a kind of conversation"),
            Self::TooManySides(sides) => {
                write!(
                    f,
                    "a contract has two sides, and this one names {}",
                    sides.join(", ")
                )
            }
            Self::InconsistentMessage(label) => {
                write!(
                    f,
                    "messages labelled `{label}` differ in their side or their fields"
                )
            }
            Self::NotRegular { rule, through } => write!(
                f,
                "`{rule}` refers to `{through}`, which leads back to `{rule}`, before the end of \
                 `{rule}`: a rule may lead back to itself only as the last thing it does"
            ),
            Self::Unguarded(rule) => {
                write!(
                    f,
                    "`{rule}` can lead back to itself before any message is sent"
                )
            }
            Self::MixedState { kind, state } => {
                write!(f, "in `{kind}`, both sides may send in state `{state}`")
            }
            Self::Ambiguous { kind, state, label } => write!(
                f,
                "in `{kind}`, two ways forward from state `{state}` begin with `{label}`"
            ),
            Self::EndWithMoves { kind, state } => write!(
                f,
                "in `{kind}`, state `{state}` could end the conversation, yet messages leave it"
            ),
            Self::NoEnd { kind, state } => {
                write!(f, "in `{kind}`, no end can be reached from state `{state}`")
            }
            Self::TooManyStates(kind) => {
                write!(f, "`{kind}` has more states than the checker will build")
            }
            Self::UnknownKind { declaration, kind } => write!(
                f,
                "`{declaration}` names `{kind}`, which is not a kind of conversation"
            ),
            Self::PaceSilentSide { kind, side } => {
                write!(f, "`pace` paces `{side}`, which sends nothing in `{kind}`")
            }
            Self::DuplicateDeclaration {
                declaration,
                kind,
                side: Some(side),
            } => write!(
                f,
                "`{declaration}` is declared twice for `{side}` in `{kind}`"
            ),
            Self::DuplicateDeclaration {
                declaration, kind, ..
            } => write!(f, "`{declaration}` is declared twice for `{kind}`"),
            Self::PrecedenceCycle(kinds) => write!(
                f,
                "{} take precedence over one another in a cycle",
                kinds.join(", ")
            ),
            Self::PrecedenceWithoutLimit(kind) => write!(
                f,
                "`{kind}` takes precedence and has no limit, so the room it needs is not known"
            ),
        }
    }
}
