// SPDX-License-Identifier: BUSL-1.1
//! A grammar for writing contracts by hand, for tests and tools. It is not part of a contract:
//! [`compile`] turns a writing into a [`Draft`], and the draft into the one contract it means,
//! so two writings with one meaning give one contract.
//!
//!
//! ```text
//! # A comment runs to the end of its line.
//! kind run_command = desk:Run(argv bytes 4096) running
//! running = output running / outcome
//! output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
//! outcome = rescue:Exited(code u64) / rescue:Failed(reason text 256)
//! limit run_command 8
//! ```
//!
//! A rule starts at the beginning of a line, and a line that starts with white space continues
//! the rule above it. `kind` marks a rule as a kind of conversation. A message is a side, a
//! colon, a label, and optionally its fields in parentheses. Sequence is juxtaposition,
//! alternatives are separated by `/`, `*`, `+` and `?` repeat or make optional what they follow,
//! and parentheses group. `kind`, `end`, `pace`, `cancel`, `limit`, `precede`, and `include` are
//! reserved.
//!
//! A state that a rule begins is named by the rule; the state a conversation finishes in is
//! `end`; any other state is named by what remains of the conversation from it. These names
//! are the notation's, for finding a state's number with [`Compiled::state`]; the contract
//! numbers its states, and two writings that differ only in their names are one contract.
//! Side names are the notation's too: [`Compiled::side`] gives each one's number.
//!
//! A field is its name, its type, and its size: `Stdout(bytes bytes 65536)`. The types are
//! `bytes`, `exact`, `text`, `u64`, and `bool`, as `spec/encoding.md` defines them. A `u64`
//! is 8 bytes and a `bool` 1, so their size can be left out; a size written for them must be
//! that one. Each other type needs a size of at least 1.
//!
//! Four kinds of line declare more about a kind of conversation:
//!
//! - `cancel kind side reason`: `side` may cancel conversations of `kind`, with a reason of at
//!   most `reason` bytes of text. A side without one may not; a side that only cancels is a side
//!   of the contract too.
//! - `limit kind most`: at most `most` conversations of `kind` are open at once.
//! - `precede kind below`: `kind` takes precedence over `below`, and so over each kind `below`
//!   takes precedence over. A side keeps room in the session window for each conversation of
//!   the kinds above a kind when it writes that kind's messages ([`Contract::reserve`]). No kind
//!   takes precedence over itself, directly or through a chain of these lines.
//! - `pace kind side credit`, below.
//!
//! A line `version 1.2.0` gives the contract its version, as SemVer 2.0.0 writes one, at most
//! once and anywhere among the lines ([`Contract::version`]). A rule may still be named
//! `version`: its line has `=` after the name.
//!
//! A line `pace kind side credit` paces `side`'s messages in conversations of `kind` with credit:
//! `side` sends within the credit its peer grants, which counts messages and rises with each grant.
//! The peer may grant at most `credit` messages beyond those it has consumed, its credit window,
//! and starts with `credit` granted, so the side's first message does not wait for a grant.
//!
//! ```text
//! cancel run_command desk 64
//! limit run_command 8
//! pace run_command rescue 16
//! precede run_command upload
//! ```
//!
//! A line `include name side theirs` makes the kinds and messages of another contract part of this
//! one, with names qualified by `name`: `side`, of this contract's, is `theirs`, of the other's.
//! The contract is given beside the writing, to [`compile_including`]. `precede` can name an
//! included kind, and no other line or rule can.
//!
//! ```text
//! include remote desk viewer
//! precede remote.input upload
//! ```

mod grammar;
mod include;
mod syntax;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

use crate::{Canonical, Contract, Draft, Error, Side};

pub use include::Included;

/// A contract written in the notation, with where the writing's names went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compiled {
    canonical: Canonical,
    states: BTreeMap<(String, String), usize>,
}

impl Compiled {
    /// The contract.
    #[must_use]
    pub fn contract(&self) -> &Contract {
        &self.canonical.contract
    }

    /// The contract, without the writing's names.
    #[must_use]
    pub fn into_contract(self) -> Contract {
        self.canonical.contract
    }

    /// The number of the side the writing names `name`.
    #[must_use]
    pub fn side(&self, name: &str) -> Option<Side> {
        self.canonical.sides.get(name).copied()
    }

    /// The number of the state the writing names `state` in kind `kind`.
    #[must_use]
    pub fn state(&self, kind: &str, state: &str) -> Option<usize> {
        self.states
            .get(&(String::from(kind), String::from(state)))
            .copied()
    }
}

/// Reads a writing in the notation, and returns the contract it means.
///
/// # Errors
///
/// Returns each problem found, with the line it was found on where it has one. A writing with a
/// problem in its notation is not judged further.
pub fn compile(text: &str) -> Result<Compiled, Vec<Error>> {
    compile_including(text, &BTreeMap::new())
}

/// As [`compile`], for a writing that includes contracts: each it includes is in `given`, by the
/// name it includes it as.
///
/// # Errors
///
/// As [`compile`].
pub fn compile_including(
    text: &str,
    given: &BTreeMap<String, Included>,
) -> Result<Compiled, Vec<Error>> {
    let draft = draft_including(text, given)?;
    let canonical = draft.canonical()?;
    let mut states = BTreeMap::new();
    for kind in &draft.kinds {
        for (state, number) in kind.states.iter().zip(&canonical.states[&kind.name]) {
            if let Some(number) = number {
                states.insert((kind.name.clone(), state.name.clone()), *number);
            }
        }
    }
    Ok(Compiled { canonical, states })
}

/// Reads a writing in the notation, and returns the draft it describes, before it is made
/// canonical.
///
/// # Errors
///
/// As [`compile`], for the problems the notation finds.
pub fn draft(text: &str) -> Result<Draft, Vec<Error>> {
    draft_including(text, &BTreeMap::new())
}

/// As [`draft`], for a writing that includes contracts, as [`compile_including`] takes them.
///
/// # Errors
///
/// As [`draft`].
pub fn draft_including(
    text: &str,
    given: &BTreeMap<String, Included>,
) -> Result<Draft, Vec<Error>> {
    grammar::judge(&syntax::parse(text)?, given)
}
