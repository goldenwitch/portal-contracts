// SPDX-License-Identifier: BUSL-1.1
//! Joins an included contract's kinds and messages to a draft, with their names qualified.
//!
//! An include takes a [`Contract`], and not a writing. A contract's encoding has no way to write
//! an include, so there is nothing to expand: joining one copies what it holds, and ends.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::syntax::Include;
use crate::{
    Contract, Draft, DraftField, DraftKind, DraftMessage, DraftState, Error, Problem, Side,
};

/// A contract for another to include, with the names of its sides, which its encoding does not
/// carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Included {
    /// The contract.
    pub contract: Contract,
    /// Its sides' names: side 0's, then side 1's.
    pub sides: [String; 2],
}

/// Checks the includes, and gives what each adds to `own`, this contract's kinds and messages:
/// the kinds and messages it includes, with names qualified and sides named as this contract
/// names them.
pub(super) fn join(
    own: &Draft,
    includes: &[Include],
    given: &BTreeMap<String, Included>,
) -> Result<Draft, Vec<Error>> {
    let mut errors = Vec::new();
    let mut names: BTreeSet<&str> = own.kinds.iter().map(|kind| kind.name.as_str()).collect();
    let mut sides: BTreeSet<&str> = own.messages.iter().map(|m| m.side.as_str()).collect();
    for kind in &own.kinds {
        sides.extend(kind.cancel.iter().map(|(side, _)| side.as_str()));
    }
    sides.extend(includes.iter().map(|include| include.side.as_str()));
    if sides.len() > 2 {
        errors.push(Error::anywhere(Problem::TooManySides(
            sides.iter().map(ToString::to_string).collect(),
        )));
        return Err(errors);
    }
    let mut joined = Draft::default();
    for include in includes {
        let mut refuse = |problem| errors.push(Error::at(include.line, problem));
        if !names.insert(&include.name) {
            refuse(Problem::IncludeName(include.name.clone()));
        }
        let Some(included) = given.get(&include.name) else {
            refuse(Problem::NotGiven(include.name.clone()));
            continue;
        };
        if included.contract.version().is_some() {
            refuse(Problem::IncludedVersion(include.name.clone()));
        }
        let Some(mine) = included
            .sides
            .iter()
            .position(|side| *side == include.theirs)
        else {
            refuse(Problem::IncludedSide {
                include: include.name.clone(),
                side: include.theirs.clone(),
                sides: included.sides.clone(),
            });
            continue;
        };
        let Some(other) = sides.iter().find(|side| **side != include.side) else {
            refuse(Problem::OneSide(include.side.clone()));
            continue;
        };
        let named = |side: Side| {
            if side.index() == mine {
                include.side.clone()
            } else {
                String::from(*other)
            }
        };
        let qualified = |name: &str| format!("{}.{name}", include.name);
        add(&mut joined, &included.contract, &named, &qualified);
    }
    if errors.is_empty() {
        Ok(joined)
    } else {
        Err(errors)
    }
}

/// Copies a contract into a draft. Its states keep their numbers: the draft gives them in the
/// contract's order, which is that of a walk over labels in order, and qualifying each label in
/// the same way keeps that order.
fn add(
    draft: &mut Draft,
    contract: &Contract,
    named: &dyn Fn(Side) -> String,
    qualified: &dyn Fn(&str) -> String,
) {
    for message in contract.messages() {
        draft.messages.push(DraftMessage {
            label: qualified(&message.label),
            side: named(message.side),
            fields: message
                .fields
                .iter()
                .enumerate()
                .map(|(at, field)| DraftField {
                    name: at.to_string(),
                    ty: field.ty,
                    size: Some(field.size),
                })
                .collect(),
        });
    }
    for machine in contract.kinds() {
        let declared = |of: &dyn Fn(Side) -> Option<u32>| {
            Side::BOTH
                .into_iter()
                .filter_map(|side| Some((named(side), of(side)?)))
                .collect()
        };
        draft.kinds.push(DraftKind {
            name: qualified(machine.name()),
            states: machine
                .states()
                .iter()
                .enumerate()
                .map(|(at, state)| DraftState {
                    name: at.to_string(),
                    transitions: state
                        .transitions()
                        .iter()
                        .map(|t| (qualified(&t.label), t.to))
                        .collect(),
                })
                .collect(),
            cancel: declared(&|side| machine.cancel(side)),
            pace: declared(&|side| machine.pace(side)),
            limit: Some(machine.limit()),
            precede: machine.precedes().map(qualified).collect(),
        });
    }
}
