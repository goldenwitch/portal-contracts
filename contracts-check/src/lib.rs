// SPDX-License-Identifier: BUSL-1.1
//! The checker: reads a contract in its one encoding, which `spec/encoding.md` defines, and
//! refuses input that is not that encoding. It is a library of its own, with no I/O and no
//! async, so a minter, a build, or a member loading its key can use it without a runtime.
//!
//! - [`read`] takes a contract's bytes and returns the [`Contract`], with the state machine of
//!   each kind of conversation it defines, or the first rule the bytes break.
//! - [`Draft`] describes machines that need not be canonical, and [`Draft::canonical`] turns it
//!   into the one contract it means: it drops unreachable states, merges equivalent ones, numbers
//!   them, and orders everything as the encoding asks.
//! - [`notation`] is a grammar for writing drafts by hand, for tests and tools. It is not part
//!   of the contract: two writings of one contract read as the same bytes.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod bound;
mod canonical;
mod encoding;
mod graph;
pub mod notation;
#[cfg(kani)]
mod proofs;
mod session;

use alloc::{string::String, vec::Vec};
use core::fmt;

pub use bound::{Bound, FRAGMENT, Unbounded, longest_frame};
pub use canonical::{Canonical, Draft, DraftField, DraftKind, DraftMessage, DraftState};
pub use encoding::read;
pub use session::{Session, Unfit};

/// One of a contract's two sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// Side 0: the side that sends the message whose label comes first.
    Zero,
    /// Side 1, the other side, which need not send a message.
    One,
}

impl Side {
    /// Both sides, in order.
    pub const BOTH: [Side; 2] = [Side::Zero, Side::One];

    /// The other side.
    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Self::Zero => Self::One,
            Self::One => Self::Zero,
        }
    }

    /// The side's number, 0 or 1.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Zero => 0,
            Self::One => 1,
        }
    }
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "side {}", self.index())
    }
}

/// A contract the checker accepted, with its encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contract {
    messages: Vec<Message>,
    kinds: Vec<Machine>,
    version: Option<String>,
    bytes: Vec<u8>,
}

impl Contract {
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

    /// The contract's messages, in order of label.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// The message of this label.
    #[must_use]
    pub fn message(&self, label: &str) -> Option<&Message> {
        self.messages
            .binary_search_by(|m| m.label.as_bytes().cmp(label.as_bytes()))
            .ok()
            .map(|at| &self.messages[at])
    }

    /// The bound on what the library holds for a member holding `side`, under a community's
    /// settings, as `spec/bounds.md` gives it.
    ///
    /// # Errors
    ///
    /// Refuses a contract whose numbers do not fit in 64 bits under these settings.
    pub fn bound(&self, side: Side, session: &Session) -> Result<Bound, Unbounded> {
        bound::bound(self, side, session)
    }

    /// The version its author gave the contract, a SemVer 2.0.0 version, if it has one.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// The contract's encoding: two contracts are the same if and only if their encodings are.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// A message: its label, the side that sends it, and its fields, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Its label.
    pub label: String,
    /// The side that sends it.
    pub side: Side,
    /// Its fields, in order.
    pub fields: Vec<Field>,
}

/// A field's type: which values the field carries, with its size, and their reading
/// instructions (`spec/encoding.md`, *Fields*).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FieldType {
    /// At most `size` bytes, read as they are.
    Bytes,
    /// Exactly `size` bytes, read as they are.
    Exact,
    /// At most `size` bytes of well-formed UTF-8, read as text.
    Text,
    /// Exactly 8 bytes, read as an unsigned integer, the first byte least significant.
    U64,
    /// Exactly 1 byte, 0 or 1, read as false or true.
    Bool,
}

impl FieldType {
    /// Every type, in the order of their codes.
    pub const ALL: [Self; 5] = [Self::Bytes, Self::Exact, Self::Text, Self::U64, Self::Bool];

    /// Its code in the encoding.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            Self::Bytes => 0,
            Self::Exact => 1,
            Self::Text => 2,
            Self::U64 => 3,
            Self::Bool => 4,
        }
    }

    /// The type a code stands for, if any.
    #[must_use]
    pub fn of_code(code: u8) -> Option<Self> {
        // A match rather than a search of `ALL`, so the reader has no loop here for its proofs
        // (`proofs.rs`) to unwind.
        match code {
            0 => Some(Self::Bytes),
            1 => Some(Self::Exact),
            2 => Some(Self::Text),
            3 => Some(Self::U64),
            4 => Some(Self::Bool),
            _ => None,
        }
    }

    /// Its name in the notation and the spec.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Exact => "exact",
            Self::Text => "text",
            Self::U64 => "u64",
            Self::Bool => "bool",
        }
    }

    /// The type a name stands for, if any.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The one size the type allows, where it allows one.
    #[must_use]
    pub fn fixed_size(self) -> Option<u32> {
        match self {
            Self::U64 => Some(8),
            Self::Bool => Some(1),
            Self::Bytes | Self::Exact | Self::Text => None,
        }
    }

    /// Whether the type allows a field of this size. No type allows 0: every type would then
    /// carry only the empty value.
    #[must_use]
    pub fn allows_size(self, size: u32) -> bool {
        match self.fixed_size() {
            Some(fixed) => size == fixed,
            None => size >= 1,
        }
    }
}

/// A place in a message for a value: its type and its size, the most bytes a value that matches
/// it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Field {
    /// Its type.
    pub ty: FieldType,
    /// Its size.
    pub size: u32,
}

impl Field {
    /// Whether a value of `length` bytes can match the field, which is known from a message's
    /// lengths, before its values arrive.
    #[must_use]
    pub fn allows_length(&self, length: u64) -> bool {
        match self.ty {
            FieldType::Bytes | FieldType::Text => length <= u64::from(self.size),
            FieldType::Exact | FieldType::U64 | FieldType::Bool => length == u64::from(self.size),
        }
    }

    /// Whether a value matches the field: one its type and size allow.
    #[must_use]
    pub fn matches(&self, value: &[u8]) -> bool {
        self.allows_length(value.len() as u64)
            && match self.ty {
                FieldType::Text => core::str::from_utf8(value).is_ok(),
                FieldType::Bool => matches!(value, [0 | 1]),
                FieldType::Bytes | FieldType::Exact | FieldType::U64 => true,
            }
    }
}

/// The state machine of a kind of conversation. Its state 0 is the one a conversation of the
/// kind starts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    name: String,
    states: Vec<State>,
    end: usize,
    cancelling: [Option<u32>; 2],
    pacing: [Option<u32>; 2],
    limit: u32,
    /// The kinds this one takes precedence over directly.
    below: Vec<String>,
}

impl Machine {
    /// The kind's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The machine's states, by number; state 0 is its initial state.
    #[must_use]
    pub fn states(&self) -> &[State] {
        &self.states
    }

    /// The number of the kind's end: its one state no message leaves.
    #[must_use]
    pub fn end(&self) -> usize {
        self.end
    }

    /// The window that paces this side's messages in conversations of the kind, if they are
    /// paced: the most messages its peer may grant beyond those it has consumed, and the credit
    /// the side starts with.
    #[must_use]
    pub fn pace(&self, side: Side) -> Option<u32> {
        self.pacing[side.index()]
    }

    /// Whether this side may cancel conversations of the kind, and if so the most bytes its
    /// reason may take.
    #[must_use]
    pub fn cancel(&self, side: Side) -> Option<u32> {
        self.cancelling[side.index()]
    }

    /// The most conversations of the kind that may be open at once.
    #[must_use]
    pub fn limit(&self) -> u32 {
        self.limit
    }

    /// The kinds this one takes precedence over directly.
    pub fn precedes(&self) -> impl Iterator<Item = &str> {
        self.below.iter().map(String::as_str)
    }

    /// The state a message of this label leads to from `from`, if `from` allows it.
    #[must_use]
    pub fn step(&self, from: usize, label: &str) -> Option<usize> {
        self.states
            .get(from)?
            .transitions
            .iter()
            .find(|t| t.label == label)
            .map(|t| t.to)
    }
}

/// A state of a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    sender: Option<Side>,
    transitions: Vec<Transition>,
}

impl State {
    /// The side that sends in this state, or none for the end. For that side it is a sending
    /// state, and for the other a receiving state.
    #[must_use]
    pub fn sender(&self) -> Option<Side> {
        self.sender
    }

    /// The state's transitions: the messages it allows, in order of label, each with the state it
    /// leads to.
    #[must_use]
    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    /// Whether the state is the end: no message leaves it.
    #[must_use]
    pub fn is_end(&self) -> bool {
        self.transitions.is_empty()
    }
}

/// A transition: a message a state allows, and the state it leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    /// The message's label.
    pub label: String,
    /// The number of the state it leads to.
    pub to: usize,
}

/// A problem found with a contract or a description of one, with the line it was found on where
/// it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// The line the problem was found on, for a contract written in the [`notation`].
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

/// What was found wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The bytes break a rule of the encoding: which.
    Encoding(&'static str),
    /// The notation could not be read.
    Syntax(String),
    /// A contract's version is not a SemVer 2.0.0 version in its one spelling.
    BadVersion(String),
    /// The writing gives the contract's version more than once.
    DuplicateVersion,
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
    /// No kind of conversation is described.
    NoKinds,
    /// The description names more than two sides.
    TooManySides(Vec<String>),
    /// Two messages with this label differ in their side or their fields.
    InconsistentMessage(String),
    /// Two fields of a message have one name, so a name would not stand for one field.
    DuplicateField {
        /// The message's label.
        label: String,
        /// The name.
        field: String,
    },
    /// A move names a message the description does not have.
    UndefinedMessage(String),
    /// A name is not one or more ASCII letters, digits, or `_`, or such names joined by dots.
    BadName(String),
    /// Two kinds have this name.
    DuplicateKind(String),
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
    /// A conversation of this kind would end before it is opened: its first state is an end.
    OpensAtEnd(String),
    /// This kind's machine has more states than the notation will build.
    TooManyStates(String),
    /// A declaration names a kind of conversation the description does not have.
    UnknownKind {
        /// The declaration: `pace`, `cancel`, `limit`, or `precede`.
        declaration: String,
        /// The name it gives.
        kind: String,
    },
    /// A field of the message of this label has no size, and its type has no size of its own:
    /// the field's index.
    Unsized {
        /// The message's label.
        label: String,
        /// The field's index.
        field: usize,
    },
    /// A field of the message of this label has a size its type does not allow.
    BadSize {
        /// The message's label.
        label: String,
        /// The field's index.
        field: usize,
        /// The field's type.
        ty: FieldType,
        /// The size given.
        size: u32,
    },
    /// This kind of conversation has no limit.
    NoLimit(String),
    /// A declaration paces a side each of whose messages in this kind of conversation, if any,
    /// ends it, so the pacing would have no effect.
    PaceWithoutEffect {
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
    /// A credit window or a limit of 0.
    Zero {
        /// The declaration: `pace` or `limit`.
        declaration: String,
        /// The kind of conversation.
        kind: String,
    },
    /// These kinds take precedence over one another in a cycle.
    PrecedenceCycle(Vec<String>),
    /// Two includes have this name, or an include and a kind of conversation.
    IncludeName(String),
    /// An `include` names a contract that was not given.
    NotGiven(String),
    /// The contract included under this name has a version, for which a contract that includes
    /// it has no room.
    IncludedVersion(String),
    /// An `include` names a side the included contract does not have.
    IncludedSide {
        /// The include's name.
        include: String,
        /// The side it names.
        side: String,
        /// The sides the included contract has.
        sides: [String; 2],
    },
    /// A contract that includes another names this side of its own, and not the other.
    OneSide(String),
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
            Self::Encoding(rule) => write!(f, "not a contract's encoding: {rule}"),
            Self::Syntax(message) => f.write_str(message),
            Self::BadVersion(version) => write!(
                f,
                "`{version}` is not a SemVer 2.0.0 version, such as `1.2.0` or `1.2.0-rc.1`"
            ),
            Self::DuplicateVersion => f.write_str("the contract's version is given twice"),
            Self::DuplicateRule(name) => write!(f, "two rules are named `{name}`"),
            Self::UndefinedRule { rule, name } => {
                write!(f, "`{rule}` refers to `{name}`, which no rule defines")
            }
            Self::UnusedRule(name) => write!(f, "no kind of conversation uses `{name}`"),
            Self::NoKinds => f.write_str("no kind of conversation is described"),
            Self::TooManySides(sides) => {
                write!(
                    f,
                    "a contract has two sides, and this one names {}",
                    sides.join(", ")
                )
            }
            Self::DuplicateField { label, field } => {
                write!(f, "`{label}` has two fields named `{field}`")
            }
            Self::InconsistentMessage(label) => {
                write!(
                    f,
                    "messages labelled `{label}` differ in their side or their fields"
                )
            }
            Self::UndefinedMessage(label) => write!(f, "no message is labelled `{label}`"),
            Self::BadName(name) => write!(
                f,
                "`{name}` is not a name: a name is one or more ASCII letters, digits, or `_`, or such \
                 names joined by dots"
            ),
            Self::DuplicateKind(name) => write!(f, "two kinds are named `{name}`"),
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
            Self::OpensAtEnd(kind) => {
                write!(f, "`{kind}` ends before a message opens it")
            }
            Self::TooManyStates(kind) => {
                write!(f, "`{kind}` has more states than the notation will build")
            }
            Self::UnknownKind { declaration, kind } => write!(
                f,
                "`{declaration}` names `{kind}`, which is not a kind of conversation"
            ),
            Self::Unsized { label, field } => {
                write!(f, "field {field} of `{label}` has no size")
            }
            Self::BadSize {
                label,
                field,
                ty,
                size,
            } => match ty.fixed_size() {
                Some(fixed) => write!(
                    f,
                    "field {field} of `{label}` is `{}`, whose size is {fixed}, not {size}",
                    ty.name()
                ),
                None => write!(
                    f,
                    "field {field} of `{label}` is `{}`, whose size is at least 1, not {size}",
                    ty.name()
                ),
            },
            Self::NoLimit(kind) => write!(f, "`{kind}` has no limit"),
            Self::PaceWithoutEffect { kind, side } => write!(
                f,
                "`pace` paces `{side}` in `{kind}`, where none of its messages leaves the \
                 conversation open, so the pacing would have no effect"
            ),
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
            Self::Zero { declaration, kind } => {
                write!(f, "`{declaration}` for `{kind}` must be at least 1")
            }
            Self::PrecedenceCycle(kinds) => write!(
                f,
                "{} take precedence over one another in a cycle",
                kinds.join(", ")
            ),
            Self::IncludeName(name) => write!(
                f,
                "`include` names `{name}`, which another include or a kind of conversation is named"
            ),
            Self::NotGiven(name) => write!(f, "no contract was given to include as `{name}`"),
            Self::IncludedVersion(name) => write!(
                f,
                "the contract included as `{name}` has a version, and a contract has room for its \
                 own alone"
            ),
            Self::IncludedSide {
                include,
                side,
                sides: [zero, one],
            } => write!(
                f,
                "the contract included as `{include}` has the sides `{zero}` and `{one}`, and not \
                 `{side}`"
            ),
            Self::OneSide(side) => write!(
                f,
                "the contract names one side, `{side}`, so an included contract's other side has no \
                 name here"
            ),
        }
    }
}

/// Whether a name is one or more ASCII letters, digits, or `_`, or such names joined by dots, as
/// an include joins its name to those it qualifies.
pub(crate) fn is_name(name: &[u8]) -> bool {
    name.split(|b| *b == b'.').all(|part| {
        !part.is_empty() && part.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
    })
}

/// Whether `version` is a version as SemVer 2.0.0 writes one: `MAJOR.MINOR.PATCH`, then
/// optionally `-` and a pre-release, then optionally `+` and build metadata. A numeric part has
/// no leading zero, so each version has one spelling.
pub(crate) fn is_semver(version: &[u8]) -> bool {
    fn identifiers(part: &[u8], numeric_without_leading_zero: bool) -> bool {
        part.split(|&b| b == b'.').all(|id| {
            !id.is_empty()
                && id.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
                && !(numeric_without_leading_zero
                    && id.len() > 1
                    && id[0] == b'0'
                    && id.iter().all(u8::is_ascii_digit))
        })
    }
    let (rest, build) = match version.iter().position(|&b| b == b'+') {
        Some(at) => (&version[..at], Some(&version[at + 1..])),
        None => (version, None),
    };
    let (core, pre) = match rest.iter().position(|&b| b == b'-') {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let numbers: Vec<&[u8]> = core.split(|&b| b == b'.').collect();
    numbers.len() == 3
        && numbers.iter().all(|n| {
            !n.is_empty() && n.iter().all(u8::is_ascii_digit) && (n.len() == 1 || n[0] != b'0')
        })
        && pre.is_none_or(|pre| identifiers(pre, true))
        && build.is_none_or(|build| identifiers(build, false))
}
