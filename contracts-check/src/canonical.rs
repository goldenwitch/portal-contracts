// SPDX-License-Identifier: BUSL-1.1
//! From a description of machines, which need not be canonical, to the one contract it means, as
//! `spec/encoding.md` describes under *Producing a contract*.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    string::{String, ToString},
    vec,
    vec::Vec,
};

use crate::{
    Contract, Error, Field, FieldType, Machine, Message, Problem, Side, State, Transition,
    encoding, graph, is_name, is_semver,
};

/// Machines as their producer describes them: states in its order and with its names, sides by
/// name, messages in its order and including ones no state uses, and precedence that need not be
/// reduced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    /// The messages, by label.
    pub messages: Vec<DraftMessage>,
    /// The kinds of conversation.
    pub kinds: Vec<DraftKind>,
    /// The version its author gives the contract, a SemVer 2.0.0 version, if any.
    pub version: Option<String>,
}

/// A message of a [`Draft`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftMessage {
    /// Its label.
    pub label: String,
    /// The name of the side that sends it.
    pub side: String,
    /// Its fields, in order.
    pub fields: Vec<DraftField>,
}

/// A field of a [`DraftMessage`]: its name, its type, and its size where given. A contract needs
/// a size for each field; a type with a size of its own supplies it. The name does not cross the
/// wire: it is for what is generated from the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftField {
    /// Its name.
    pub name: String,
    /// Its type.
    pub ty: FieldType,
    /// Its size, if given.
    pub size: Option<u32>,
}

/// A kind of conversation of a [`Draft`]. Its state 0 is the one a conversation starts in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftKind {
    /// Its name.
    pub name: String,
    /// Its states.
    pub states: Vec<DraftState>,
    /// The sides that may cancel it, by name, each with the most bytes of its reason.
    pub cancel: Vec<(String, u32)>,
    /// The sides it paces, by name, each with its credit window.
    pub pace: Vec<(String, u32)>,
    /// The most conversations of it open at once. A contract needs one.
    pub limit: Option<u32>,
    /// The kinds it takes precedence over, by name.
    pub precede: Vec<String>,
}

/// A state of a [`DraftKind`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftState {
    /// A name for it, for problems found with it.
    pub name: String,
    /// The messages it allows, by label, each with the index of the state it leads to.
    pub transitions: Vec<(String, usize)>,
}

/// The contract a [`Draft`] means, with where the draft's names went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canonical {
    /// The contract.
    pub contract: Contract,
    /// Each side the draft names, with its side in the contract.
    pub sides: BTreeMap<String, Side>,
    /// For each kind, by name, the number each of the draft's states became, or none for a
    /// state a conversation cannot reach.
    pub states: BTreeMap<String, Vec<Option<usize>>>,
}

impl Draft {
    /// The one contract this draft means.
    ///
    /// # Errors
    ///
    /// Returns each problem that keeps the draft from meaning a contract.
    pub fn canonical(&self) -> Result<Canonical, Vec<Error>> {
        let mut errors = Vec::new();
        let problem = |errors: &mut Vec<Error>, p: Problem| errors.push(Error::anywhere(p));
        if let Some(version) = &self.version
            && !is_semver(version.as_bytes())
        {
            problem(&mut errors, Problem::BadVersion(version.clone()));
        }

        // A draft may repeat a message, as a grammar does wherever it names one; a repeat that
        // differs would make one label two messages.
        let mut by_label: BTreeMap<&str, &DraftMessage> = BTreeMap::new();
        for message in &self.messages {
            if !is_name(message.label.as_bytes()) {
                problem(&mut errors, Problem::BadName(message.label.clone()));
            }
            for (at, field) in message.fields.iter().enumerate() {
                if message.fields[..at].iter().any(|f| f.name == field.name) {
                    problem(
                        &mut errors,
                        Problem::DuplicateField {
                            label: message.label.clone(),
                            field: field.name.clone(),
                        },
                    );
                }
            }
            match by_label.get(message.label.as_str()) {
                Some(seen) if meaning(seen) != meaning(message) => {
                    problem(
                        &mut errors,
                        Problem::InconsistentMessage(message.label.clone()),
                    );
                }
                _ => {
                    by_label.insert(&message.label, message);
                }
            }
        }
        if self.kinds.is_empty() {
            problem(&mut errors, Problem::NoKinds);
        }
        let mut names = BTreeSet::new();
        for kind in &self.kinds {
            if !is_name(kind.name.as_bytes()) {
                problem(&mut errors, Problem::BadName(kind.name.clone()));
            }
            if !names.insert(kind.name.as_str()) {
                problem(&mut errors, Problem::DuplicateKind(kind.name.clone()));
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }

        // Machines come first: which messages they use decides which the contract keeps, and
        // which side is side 0.
        let mut built: Vec<Built> = Vec::new();
        let labels: Vec<&str> = by_label.keys().copied().collect();
        for kind in &self.kinds {
            match machine(kind, &by_label, &labels) {
                Ok(m) => built.push(m),
                Err(found) => errors.extend(found),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }

        let mut used = BTreeSet::new();
        for (states, _) in &built {
            for moves in states {
                used.extend(moves.iter().map(|&(m, _)| m));
            }
        }
        let first = *used.first().expect("each kind has a move");
        let zero = by_label[labels[first]].side.clone();
        let mut side_names: BTreeSet<String> = BTreeSet::new();
        for &m in &used {
            side_names.insert(by_label[labels[m]].side.clone());
        }
        for kind in &self.kinds {
            side_names.extend(kind.cancel.iter().map(|(side, _)| side.clone()));
            side_names.extend(kind.pace.iter().map(|(side, _)| side.clone()));
        }
        if side_names.len() > 2 {
            problem(
                &mut errors,
                Problem::TooManySides(side_names.into_iter().collect()),
            );
            return Err(errors);
        }
        let side_of = |name: &str| if name == zero { Side::Zero } else { Side::One };
        let sides: BTreeMap<String, Side> = side_names
            .iter()
            .map(|name| (name.clone(), side_of(name)))
            .collect();

        let mut messages: Vec<Message> = Vec::with_capacity(used.len());
        for &m in &used {
            let message = by_label[labels[m]];
            let mut fields = Vec::with_capacity(message.fields.len());
            for (field, draft) in message.fields.iter().enumerate() {
                match draft.size.or(draft.ty.fixed_size()) {
                    Some(size) if draft.ty.allows_size(size) => {
                        fields.push(Field { ty: draft.ty, size })
                    }
                    Some(size) => problem(
                        &mut errors,
                        Problem::BadSize {
                            label: message.label.clone(),
                            field,
                            ty: draft.ty,
                            size,
                        },
                    ),
                    None => problem(
                        &mut errors,
                        Problem::Unsized {
                            label: message.label.clone(),
                            field,
                        },
                    ),
                }
            }
            messages.push(Message {
                label: message.label.clone(),
                side: side_of(&message.side),
                fields,
            });
        }

        let mut kinds: Vec<Machine> = Vec::new();
        for (kind, (states, _)) in self.kinds.iter().zip(&built) {
            let mut machine = Machine {
                name: kind.name.clone(),
                end: states.iter().position(Vec::is_empty).expect("an end"),
                states: states
                    .iter()
                    .map(|moves| State {
                        sender: moves
                            .first()
                            .map(|&(m, _)| side_of(&by_label[labels[m]].side)),
                        transitions: moves
                            .iter()
                            .map(|&(m, to)| Transition {
                                label: labels[m].to_string(),
                                to,
                            })
                            .collect(),
                    })
                    .collect(),
                cancelling: [None; 2],
                pacing: [None; 2],
                limit: kind.limit.unwrap_or_default(),
                below: Vec::new(),
            };
            for (word, list) in [("cancel", &kind.cancel), ("pace", &kind.pace)] {
                for (name, number) in list {
                    let side = side_of(name);
                    let slot = if word == "cancel" {
                        &mut machine.cancelling[side.index()]
                    } else {
                        &mut machine.pacing[side.index()]
                    };
                    if slot.is_some() {
                        problem(
                            &mut errors,
                            Problem::DuplicateDeclaration {
                                declaration: word.into(),
                                kind: kind.name.clone(),
                                side: Some(name.to_string()),
                            },
                        );
                    }
                    *slot = Some(*number);
                    if word == "pace" {
                        // A credit window of 0 would grant nothing.
                        if *number == 0 {
                            problem(
                                &mut errors,
                                Problem::Zero {
                                    declaration: word.into(),
                                    kind: kind.name.clone(),
                                },
                            );
                        }
                        let end = machine.end;
                        let leaves_open = machine.states.iter().any(|s| {
                            s.sender == Some(side) && s.transitions.iter().any(|t| t.to != end)
                        });
                        if !leaves_open {
                            problem(
                                &mut errors,
                                Problem::PaceWithoutEffect {
                                    kind: kind.name.clone(),
                                    side: name.to_string(),
                                },
                            );
                        }
                    }
                }
            }
            if kind.limit.is_none() {
                problem(&mut errors, Problem::NoLimit(kind.name.clone()));
            }
            if kind.limit == Some(0) {
                problem(
                    &mut errors,
                    Problem::Zero {
                        declaration: "limit".into(),
                        kind: kind.name.clone(),
                    },
                );
            }
            kinds.push(machine);
        }
        kinds.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        precedence(self, &mut kinds, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }

        let bytes = encoding::write(&messages, &kinds, self.version.as_deref());
        let contract = encoding::read(&bytes).map_err(|error| vec![error])?;
        debug_assert_eq!(contract.kinds, kinds);
        Ok(Canonical {
            contract,
            sides,
            states: self
                .kinds
                .iter()
                .zip(built)
                .map(|(kind, (_, numbers))| (kind.name.clone(), numbers))
                .collect(),
        })
    }
}

/// A kind's machine in canonical form, and the number each of its draft's states became.
type Built = (Vec<graph::Moves>, Vec<Option<usize>>);

/// Builds a kind's machine: checks it, drops what cannot be reached, merges equivalent states,
/// and numbers them by the walk.
fn machine(
    kind: &DraftKind,
    by_label: &BTreeMap<&str, &DraftMessage>,
    labels: &[&str],
) -> Result<Built, Vec<Error>> {
    let mut errors = Vec::new();
    let name = |state: usize| kind.states[state].name.clone();
    let mut states: Vec<graph::Moves> = Vec::with_capacity(kind.states.len());
    for (at, state) in kind.states.iter().enumerate() {
        let mut moves = Vec::with_capacity(state.transitions.len());
        for (label, to) in &state.transitions {
            let Ok(m) = labels.binary_search(&label.as_str()) else {
                errors.push(Error::anywhere(Problem::UndefinedMessage(label.clone())));
                continue;
            };
            if *to >= kind.states.len() {
                errors.push(Error::anywhere(Problem::NoEnd {
                    kind: kind.name.clone(),
                    state: name(at),
                }));
                continue;
            }
            moves.push((m, *to));
        }
        moves.sort_unstable();
        if moves.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            let label = moves
                .windows(2)
                .find(|pair| pair[0].0 == pair[1].0)
                .map(|pair| labels[pair[0].0])
                .expect("found");
            errors.push(Error::anywhere(Problem::Ambiguous {
                kind: kind.name.clone(),
                state: name(at),
                label: label.into(),
            }));
        }
        states.push(moves);
    }
    if states.is_empty() || states[0].is_empty() {
        errors.push(Error::anywhere(Problem::OpensAtEnd(kind.name.clone())));
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // States a conversation cannot reach have no effect, so the contract does not keep them.
    let reached = graph::walk(&states, 0);
    let live = graph::reaches_end(&states);
    for (at, moves) in states.iter().enumerate() {
        if reached[at].is_none() {
            continue;
        }
        let senders: BTreeSet<&str> = moves
            .iter()
            .map(|&(m, _)| by_label[labels[m]].side.as_str())
            .collect();
        if senders.len() > 1 {
            errors.push(Error::anywhere(Problem::MixedState {
                kind: kind.name.clone(),
                state: name(at),
            }));
        }
        if !live[at] {
            errors.push(Error::anywhere(Problem::NoEnd {
                kind: kind.name.clone(),
                state: name(at),
            }));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let kept: Vec<usize> = (0..states.len())
        .filter(|&s| reached[s].is_some())
        .collect();
    let mut place = vec![usize::MAX; states.len()];
    for (new, &old) in kept.iter().enumerate() {
        place[old] = new;
    }
    let trimmed: Vec<graph::Moves> = kept
        .iter()
        .map(|&old| states[old].iter().map(|&(m, to)| (m, place[to])).collect())
        .collect();

    // Two states with one future are one state on the wire. Merging them before numbering
    // leaves each kind one machine, and so each contract one encoding.
    let (class, count) = graph::classes(&trimmed);
    let mut merged: Vec<graph::Moves> = vec![Vec::new(); count];
    let mut done = vec![false; count];
    for (state, moves) in trimmed.iter().enumerate() {
        if !done[class[state]] {
            done[class[state]] = true;
            merged[class[state]] = moves.iter().map(|&(m, to)| (m, class[to])).collect();
        }
    }
    let number = graph::walk(&merged, class[0]);
    let mut numbered: Vec<graph::Moves> = vec![Vec::new(); count];
    for (c, moves) in merged.into_iter().enumerate() {
        let n = number[c].expect("every class is reached");
        numbered[n] = moves
            .into_iter()
            .map(|(m, to)| (m, number[to].expect("reached")))
            .collect();
    }
    let numbers = (0..states.len())
        .map(|old| reached[old].map(|_| number[class[place[old]]].expect("reached")))
        .collect();
    Ok((numbered, numbers))
}

/// Checks the draft's precedence and puts its transitive reduction on the machines, which are
/// in order of name.
fn precedence(draft: &Draft, kinds: &mut [Machine], errors: &mut Vec<Error>) {
    let index = |name: &str| kinds.iter().position(|k| k.name == name);
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); kinds.len()];
    for kind in &draft.kinds {
        let from = index(&kind.name).expect("a known kind");
        for below in &kind.precede {
            let Some(to) = index(below) else {
                errors.push(Error::anywhere(Problem::UnknownKind {
                    declaration: "precede".into(),
                    kind: below.clone(),
                }));
                continue;
            };
            if edges[from].contains(&to) {
                errors.push(Error::anywhere(Problem::DuplicateDeclaration {
                    declaration: "precede".into(),
                    kind: kind.name.clone(),
                    side: Some(below.clone()),
                }));
                continue;
            }
            edges[from].push(to);
        }
    }
    if !errors.is_empty() {
        return;
    }
    let mut cycles: BTreeSet<Vec<String>> = BTreeSet::new();
    for a in 0..kinds.len() {
        if graph::reaches(&edges, a, a) {
            let members: Vec<String> = (0..kinds.len())
                .filter(|&b| graph::reaches(&edges, a, b) && graph::reaches(&edges, b, a))
                .map(|b| kinds[b].name.clone())
                .collect();
            cycles.insert(members);
        }
    }
    for cycle in cycles {
        errors.push(Error::anywhere(Problem::PrecedenceCycle(cycle)));
    }
    if !errors.is_empty() {
        return;
    }
    let names: Vec<String> = kinds.iter().map(|k| k.name.clone()).collect();
    for (a, below) in edges.iter().enumerate() {
        let mut kept: Vec<usize> = below
            .iter()
            .copied()
            .filter(|&b| {
                !below
                    .iter()
                    .any(|&c| c != b && graph::reaches(&edges, c, b))
            })
            .collect();
        kept.sort_unstable();
        kinds[a].below = kept.iter().map(|&b| names[b].clone()).collect();
    }
}

/// What a field is: its name, type, and size.
type Meaning<'a> = (&'a str, FieldType, Option<u32>);

/// What a message is, for comparing its repeats: its side, and each field's name, type, and
/// size, with a type that has a size of its own given it, so that `u64` and `u64 8` are one.
fn meaning(message: &DraftMessage) -> (&str, Vec<Meaning<'_>>) {
    (
        &message.side,
        message
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.ty, f.size.or(f.ty.fixed_size())))
            .collect(),
    )
}
