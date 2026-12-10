// SPDX-License-Identifier: BUSL-1.1
//! What the reader and the canonicalizer both need of a machine: which states can reach an end,
//! which states are equivalent, and the breadth-first numbering. A machine here is a list of
//! states, each a list of moves, each a message's index and the index of the state it leads to,
//! in ascending order of the message's index.

use alloc::{collections::BTreeMap, collections::VecDeque, vec, vec::Vec};

pub(crate) type Moves = Vec<(usize, usize)>;

/// Whether each state can reach a state with no moves.
pub(crate) fn reaches_end(states: &[Moves]) -> Vec<bool> {
    let mut back: Vec<Vec<usize>> = vec![Vec::new(); states.len()];
    for (from, moves) in states.iter().enumerate() {
        for &(_, to) in moves {
            back[to].push(from);
        }
    }
    let mut live: Vec<bool> = states.iter().map(Vec::is_empty).collect();
    let mut todo: Vec<usize> = (0..states.len()).filter(|&s| live[s]).collect();
    while let Some(at) = todo.pop() {
        for &from in &back[at] {
            if !live[from] {
                live[from] = true;
                todo.push(from);
            }
        }
    }
    live
}

/// The class of each state, where two states share a class if and only if the same sequences of
/// messages lead each of them to an end, and the number of classes. Classes are numbered in the
/// order of the first state in each. Each state is assumed to reach an end.
pub(crate) fn classes(states: &[Moves]) -> (Vec<usize>, usize) {
    let mut class: Vec<usize> = states.iter().map(|m| usize::from(!m.is_empty())).collect();
    let mut count = renumber(&mut class);
    loop {
        let mut ids: BTreeMap<(usize, Vec<(usize, usize)>), usize> = BTreeMap::new();
        let mut next = Vec::with_capacity(states.len());
        for (state, moves) in states.iter().enumerate() {
            let signature = (
                class[state],
                moves.iter().map(|&(m, to)| (m, class[to])).collect(),
            );
            let fresh = ids.len();
            next.push(*ids.entry(signature).or_insert(fresh));
        }
        let refined = ids.len();
        class = next;
        if refined == count {
            return (class, count);
        }
        count = refined;
    }
}

/// Numbers classes in the order of their first state, and returns how many there are.
fn renumber(class: &mut [usize]) -> usize {
    let mut ids: BTreeMap<usize, usize> = BTreeMap::new();
    for c in class.iter_mut() {
        let fresh = ids.len();
        *c = *ids.entry(*c).or_insert(fresh);
    }
    ids.len()
}

/// The number a breadth-first walk from `start` gives each state, taking each state's moves in
/// their order and numbering a state the first time it meets it; none for a state it never
/// meets.
pub(crate) fn walk(states: &[Moves], start: usize) -> Vec<Option<usize>> {
    let mut number = vec![None; states.len()];
    let mut next = 0;
    let mut todo = VecDeque::new();
    number[start] = Some(next);
    next += 1;
    todo.push_back(start);
    while let Some(at) = todo.pop_front() {
        for &(_, to) in &states[at] {
            if number[to].is_none() {
                number[to] = Some(next);
                next += 1;
                todo.push_back(to);
            }
        }
    }
    number
}

/// Whether `from` reaches `to` through one or more edges.
pub(crate) fn reaches(edges: &[Vec<usize>], from: usize, to: usize) -> bool {
    let mut seen = vec![false; edges.len()];
    let mut todo: Vec<usize> = edges[from].clone();
    while let Some(at) = todo.pop() {
        if at == to {
            return true;
        }
        if !seen[at] {
            seen[at] = true;
            todo.extend(edges[at].iter().copied());
        }
    }
    false
}
