// SPDX-License-Identifier: BUSL-1.1
//! What a peer can make a side hold: the *Capped* guarantee, computed from the contract.
//!
//! A side holds, for each conversation it counts against its kind's limit, the journal entries
//! its application has not yet taken. It counts a conversation the peer opened until it has
//! taken what was sent in it, and one it opened until its stream is done, so it counts at most
//! the limit of each kind. Of the entries, the peer causes those for its own messages and its
//! cancellation. In a conversation where the side paces the peer, the peer's entries not yet
//! taken are at most the window, since the credit granted is at most the window beyond the
//! entries taken. Where it does not, they are bounded if no loop of the machine carries a
//! message of the peer's, and then by the heaviest path through it (Deniélou and Yoshida,
//! CONCUR 2010, bound messages this way). Values count at their largest size, so each value the
//! peer sends needs one.

use alloc::{string::String, vec, vec::Vec};

use crate::{Contract, Machine};

/// The numbers a capped contract gives a side, over each schedule the contract allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capped {
    /// The most bytes of values in one message, or one reason for cancelling, the peer can send.
    pub largest_message: u64,
    /// The most conversations in which the peer sends anything that can be open at once.
    pub most_conversations: u64,
    /// The most bytes of the peer's values the side can hold in its journals at once.
    pub most_held: u64,
}

/// Why a contract is not capped for a side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uncapped {
    /// The peer sends in this kind of conversation, which has no limit.
    NoLimit(String),
    /// A value the peer sends has no largest size.
    Unsized {
        /// The message's label.
        label: String,
        /// The field.
        field: String,
    },
    /// In this kind of conversation, the side does not pace the peer, and a loop carries the
    /// peer's messages.
    Unpaced(String),
    /// The contract names two sides, and this is neither.
    UnknownSide(String),
}

pub(crate) fn capped(contract: &Contract, side: &str) -> Result<Capped, Vec<Uncapped>> {
    if contract.sides.len() > 1 && !contract.sides.iter().any(|s| s == side) {
        return Err(vec![Uncapped::UnknownSide(String::from(side))]);
    }
    let peer = contract.sides.iter().find(|s| *s != side);
    let mut problems = Vec::new();
    let mut largest_message = 0u64;
    let (mut most_conversations, mut most_held) = (0u64, 0u64);

    // Each value the peer sends, wherever it sends it, needs a largest size.
    let size = |label: &str| -> Option<u64> {
        let message = contract.messages.get(label)?;
        message
            .fields
            .iter()
            .map(|field| field.size.map(u64::from))
            .sum()
    };
    for message in contract.messages.values() {
        if Some(&message.side) != peer {
            continue;
        }
        for field in &message.fields {
            if field.size.is_none() {
                problems.push(Uncapped::Unsized {
                    label: message.label.clone(),
                    field: field.name.clone(),
                });
            }
        }
        if let Some(bytes) = size(&message.label) {
            largest_message = largest_message.max(bytes);
        }
    }
    let Some(peer) = peer else {
        return Ok(Capped {
            largest_message: 0,
            most_conversations: 0,
            most_held: 0,
        });
    };

    for machine in &contract.kinds {
        let weight = |label: &str| -> Option<u64> {
            (contract.messages.get(label)?.side == *peer).then(|| size(label).unwrap_or(0))
        };
        let sends = machine
            .states
            .iter()
            .any(|state| state.sender.as_deref() == Some(peer.as_str()));
        let reason = machine.cancel(peer).map(u64::from);
        if let Some(reason) = reason {
            largest_message = largest_message.max(reason);
        }
        if !sends && reason.is_none() {
            continue;
        }
        let Some(limit) = machine.limit() else {
            problems.push(Uncapped::NoLimit(machine.name.clone()));
            continue;
        };
        let largest = machine
            .states
            .iter()
            .flat_map(|state| &state.moves)
            .filter_map(|m| weight(&m.label))
            .max()
            .unwrap_or(0);
        let paced = machine
            .pace(peer)
            .map(|window| u64::from(window).saturating_mul(largest));
        let by_path = heaviest_path(machine, &weight);
        let per_conversation = match (paced, by_path) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => {
                problems.push(Uncapped::Unpaced(machine.name.clone()));
                continue;
            }
        };
        let per_conversation = per_conversation.saturating_add(reason.unwrap_or(0));
        most_conversations = most_conversations.saturating_add(limit.into());
        most_held = most_held.saturating_add(per_conversation.saturating_mul(limit.into()));
    }

    if problems.is_empty() {
        Ok(Capped {
            largest_message,
            most_conversations,
            most_held,
        })
    } else {
        Err(problems)
    }
}

/// The most bytes of the peer's values on any path through the machine from its first state,
/// or none when a loop carries a message of the peer's. `weight` gives a move's bytes, or none
/// for a move of this side's.
fn heaviest_path(machine: &Machine, weight: &impl Fn(&str) -> Option<u64>) -> Option<u64> {
    let component = components(machine);
    // A move of the peer's within one component lies on a loop.
    for (from, state) in machine.states.iter().enumerate() {
        for m in &state.moves {
            if component[from] == component[m.to] && weight(&m.label).is_some() {
                return None;
            }
        }
    }
    // Components are numbered so that each move leads to one numbered no higher: Tarjan's
    // algorithm finishes a component only after each it leads to.
    let count = component.iter().max().map_or(0, |c| c + 1);
    let mut heaviest = vec![0u64; count];
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (state, &c) in component.iter().enumerate() {
        members[c].push(state);
    }
    for c in 0..count {
        let mut best = 0u64;
        for &state in &members[c] {
            for m in &machine.states[state].moves {
                if component[m.to] != c {
                    let bytes = weight(&m.label).unwrap_or(0);
                    best = best.max(bytes.saturating_add(heaviest[component[m.to]]));
                }
            }
        }
        heaviest[c] = best;
    }
    Some(heaviest[component[0]])
}

/// The strongly connected components of the machine's states, by Tarjan's algorithm without
/// recursion, numbered in the order they are finished.
fn components(machine: &Machine) -> Vec<usize> {
    let n = machine.states.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut component = vec![usize::MAX; n];
    let mut stack = Vec::new();
    let (mut next_index, mut next_component) = (0usize, 0usize);

    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        // Each frame is a state and how many of its moves have been followed.
        let mut frames = vec![(root, 0usize)];
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (state, ref mut followed)) = frames.last_mut() {
            if let Some(m) = machine.states[state].moves.get(*followed) {
                *followed += 1;
                let to = m.to;
                if index[to] == usize::MAX {
                    index[to] = next_index;
                    low[to] = next_index;
                    next_index += 1;
                    stack.push(to);
                    on_stack[to] = true;
                    frames.push((to, 0));
                } else if on_stack[to] {
                    low[state] = low[state].min(index[to]);
                }
                continue;
            }
            frames.pop();
            if let Some(&(parent, _)) = frames.last() {
                low[parent] = low[parent].min(low[state]);
            }
            if low[state] == index[state] {
                while let Some(member) = stack.pop() {
                    on_stack[member] = false;
                    component[member] = next_component;
                    if member == state {
                        break;
                    }
                }
                next_component += 1;
            }
        }
    }
    component
}
