// SPDX-License-Identifier: BUSL-1.1
//! From a grammar to the state machines it describes, and the checks on them.
//!
//! A state is what remains of a conversation: a sequence of expressions still to be matched. The
//! state a message leads to is the derivative of that sequence by the message's label (Brzozowski
//! 1964). A rule that the remainder still refers to stays a reference, so a loop through a rule
//! returns to the same state, and the state takes the rule's name. Because a rule leads back to
//! itself only as the last thing it does, and only after a message, the derivatives are finitely
//! many and each is found without unfolding a rule forever. The checker builds at most
//! `MOST_STATES` states for a kind, and refuses a kind that needs more.

use alloc::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    format,
    string::String,
    vec::Vec,
};

use crate::{
    Contract, Error, Machine, Move, Problem, State,
    syntax::{self, Declared, Expr, Grammar, Message},
};

/// The most states the checker builds for one kind of conversation.
const MOST_STATES: usize = 1 << 16;

struct Rules<'g> {
    bodies: BTreeMap<&'g str, &'g Expr>,
    nullable: BTreeMap<&'g str, bool>,
}

pub(crate) fn judge(grammar: &Grammar) -> Result<Contract, Vec<Error>> {
    let mut errors = Vec::new();

    let mut bodies = BTreeMap::new();
    let mut lines = BTreeMap::new();
    for rule in &grammar.rules {
        if bodies.insert(rule.name.as_str(), &rule.body).is_some() {
            errors.push(Error::at(
                rule.line,
                Problem::DuplicateRule(rule.name.clone()),
            ));
        }
        lines.entry(rule.name.as_str()).or_insert(rule.line);
    }

    let mut refs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut messages: Vec<&Message> = Vec::new();
    for rule in &grammar.rules {
        let mut found = BTreeSet::new();
        collect(&rule.body, &mut found, &mut messages);
        for name in &found {
            if !bodies.contains_key(name) {
                errors.push(Error::at(
                    rule.line,
                    Problem::UndefinedRule {
                        rule: rule.name.clone(),
                        name: String::from(*name),
                    },
                ));
            }
        }
        refs.insert(rule.name.as_str(), found);
    }

    let kinds: Vec<&str> = grammar
        .rules
        .iter()
        .filter(|rule| rule.kind)
        .map(|rule| rule.name.as_str())
        .collect();
    if kinds.is_empty() {
        errors.push(Error::anywhere(Problem::NoKinds));
    }
    let used = reach(&refs, kinds.iter().copied());
    for rule in &grammar.rules {
        if !kinds.is_empty() && !used.contains(rule.name.as_str()) && !rule.kind {
            errors.push(Error::at(rule.line, Problem::UnusedRule(rule.name.clone())));
        }
    }

    let mut sides: Vec<String> = Vec::new();
    let mut by_label: BTreeMap<String, Message> = BTreeMap::new();
    let mut inconsistent = BTreeSet::new();
    for m in messages {
        if !sides.contains(&m.side) {
            sides.push(m.side.clone());
        }
        match by_label.get(&m.label) {
            Some(seen) if seen != m => {
                inconsistent.insert(m.label.clone());
            }
            Some(_) => {}
            None => {
                by_label.insert(m.label.clone(), m.clone());
            }
        }
    }
    // A side that only cancels is a side too.
    for side in grammar.cancels.iter().filter_map(|c| c.side.as_ref()) {
        if !sides.contains(side) {
            sides.push(side.clone());
        }
    }
    sides.sort();
    if sides.len() > 2 {
        errors.push(Error::anywhere(Problem::TooManySides(sides.clone())));
    }
    for label in inconsistent {
        errors.push(Error::anywhere(Problem::InconsistentMessage(label)));
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let rules = Rules {
        nullable: nullable(&bodies),
        bodies,
    };

    // A rule that leads back to itself before a message would make finding a state's messages
    // unfold that rule forever, so this is checked before any machine is built.
    let mut first_refs: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (name, body) in &rules.bodies {
        let mut found = BTreeSet::new();
        rules.first_refs(body, &mut found);
        first_refs.insert(name, found);
    }
    for (name, found) in &first_refs {
        if reach(&first_refs, found.iter().copied()).contains(name) {
            errors.push(Error::at(
                lines[name],
                Problem::Unguarded(String::from(*name)),
            ));
        }
    }

    // A rule that refers to one leading back to it other than last describes more than a finite
    // machine can.
    for rule in &grammar.rules {
        let mut inner = BTreeSet::new();
        not_last(&rule.body, true, &mut inner);
        for through in inner {
            if reach(&refs, [through]).contains(rule.name.as_str()) {
                errors.push(Error::at(
                    rule.line,
                    Problem::NotRegular {
                        rule: rule.name.clone(),
                        through: String::from(through),
                    },
                ));
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut machines = Vec::new();
    let mut ordered = kinds.clone();
    ordered.sort_unstable();
    for kind in ordered {
        match rules.build(kind) {
            Ok(machine) => machines.push(machine),
            Err(found) => errors.extend(found),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // Declarations name a kind of conversation, and are made once for each kind, or each side
    // of it.
    let mut declared: BTreeSet<(&str, &str, Option<&str>)> = BTreeSet::new();
    for (word, list) in [
        ("cancel", &grammar.cancels),
        ("limit", &grammar.limits),
        ("pace", &grammar.paces),
    ] {
        for d in list {
            let Some(machine) = machines.iter_mut().find(|m| m.name == d.kind) else {
                errors.push(Error::at(
                    d.line,
                    Problem::UnknownKind {
                        declaration: String::from(word),
                        kind: d.kind.clone(),
                    },
                ));
                continue;
            };
            if !declared.insert((word, d.kind.as_str(), d.side.as_deref())) {
                errors.push(Error::at(
                    d.line,
                    Problem::DuplicateDeclaration {
                        declaration: String::from(word),
                        kind: d.kind.clone(),
                        side: d.side.clone(),
                    },
                ));
                continue;
            }
            match (word, &d.side) {
                ("pace", Some(side)) => {
                    // Credit paces messages, so a side that sends none has nothing to pace.
                    if !machine
                        .states
                        .iter()
                        .any(|state| state.sender.as_deref() == Some(side.as_str()))
                    {
                        errors.push(Error::at(
                            d.line,
                            Problem::PaceSilentSide {
                                kind: d.kind.clone(),
                                side: side.clone(),
                            },
                        ));
                        continue;
                    }
                    machine.pacing.insert(side.clone(), d.number);
                }
                ("cancel", Some(side)) => {
                    machine.cancelling.insert(side.clone(), d.number);
                }
                ("limit", None) => machine.limit = Some(d.number),
                _ => unreachable!("the parser gives each declaration its shape"),
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    precedence(&grammar.precedes, &mut machines, &mut errors);
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut canonical = String::new();
    let mut ordered_rules: Vec<_> = grammar.rules.iter().collect();
    ordered_rules.sort_by(|a, b| a.name.cmp(&b.name));
    for rule in ordered_rules {
        let mark = if rule.kind { "kind " } else { "" };
        canonical.push_str(&format!(
            "{mark}{} = {}\n",
            rule.name,
            syntax::render(&rule.body)
        ));
    }
    for machine in &machines {
        for (side, reason) in &machine.cancelling {
            canonical.push_str(&format!("cancel {} {side} {reason}\n", machine.name));
        }
    }
    for machine in &machines {
        if let Some(most) = machine.limit {
            canonical.push_str(&format!("limit {} {most}\n", machine.name));
        }
    }
    for machine in &machines {
        for (side, window) in &machine.pacing {
            canonical.push_str(&format!("pace {} {side} {window}\n", machine.name));
        }
    }
    for machine in &machines {
        for below in &machine.below {
            canonical.push_str(&format!("precede {} {below}\n", machine.name));
        }
    }

    Ok(Contract {
        sides,
        messages: by_label,
        kinds: machines,
        canonical,
    })
}

/// The rules an expression refers to, and the messages it names.
fn collect<'g>(expr: &'g Expr, refs: &mut BTreeSet<&'g str>, messages: &mut Vec<&'g Message>) {
    match expr {
        Expr::Message(m) => messages.push(m),
        Expr::Ref(name) => {
            refs.insert(name);
        }
        Expr::Seq(items) | Expr::Alt(items) => {
            for item in items {
                collect(item, refs, messages);
            }
        }
        Expr::Star(inner) | Expr::Plus(inner) | Expr::Opt(inner) => collect(inner, refs, messages),
    }
}

/// The rules an expression refers to anywhere but as the last thing it does.
fn not_last<'g>(expr: &'g Expr, last: bool, found: &mut BTreeSet<&'g str>) {
    match expr {
        Expr::Message(_) => {}
        Expr::Ref(name) => {
            if !last {
                found.insert(name);
            }
        }
        Expr::Seq(items) => {
            for (i, item) in items.iter().enumerate() {
                not_last(item, last && i + 1 == items.len(), found);
            }
        }
        Expr::Alt(options) => {
            for option in options {
                not_last(option, last, found);
            }
        }
        // What a repetition repeats is followed by the repetition itself.
        Expr::Star(inner) | Expr::Plus(inner) => not_last(inner, false, found),
        Expr::Opt(inner) => not_last(inner, last, found),
    }
}

/// The rules reachable from `start` through `edges`, not counting `start` unless an edge leads
/// back to it.
fn reach<'g>(
    edges: &BTreeMap<&'g str, BTreeSet<&'g str>>,
    start: impl IntoIterator<Item = &'g str>,
) -> BTreeSet<&'g str> {
    let mut seen = BTreeSet::new();
    let mut todo: Vec<&str> = start.into_iter().collect();
    while let Some(name) = todo.pop() {
        if seen.insert(name)
            && let Some(next) = edges.get(name)
        {
            todo.extend(next.iter().copied());
        }
    }
    seen
}

/// Which rules can match no messages at all, as the least fixed point over the rules.
fn nullable<'g>(bodies: &BTreeMap<&'g str, &'g Expr>) -> BTreeMap<&'g str, bool> {
    let mut known: BTreeMap<&str, bool> = bodies.keys().map(|name| (*name, false)).collect();
    loop {
        let mut changed = false;
        for (name, body) in bodies {
            if !known[name] && nullable_with(body, &known) {
                known.insert(name, true);
                changed = true;
            }
        }
        if !changed {
            return known;
        }
    }
}

fn nullable_with(expr: &Expr, known: &BTreeMap<&str, bool>) -> bool {
    match expr {
        Expr::Message(_) => false,
        Expr::Ref(name) => known.get(name.as_str()).copied().unwrap_or(false),
        Expr::Seq(items) => items.iter().all(|item| nullable_with(item, known)),
        Expr::Alt(options) => options.iter().any(|option| nullable_with(option, known)),
        Expr::Star(_) | Expr::Opt(_) => true,
        Expr::Plus(inner) => nullable_with(inner, known),
    }
}

impl<'g> Rules<'g> {
    fn nullable(&self, expr: &Expr) -> bool {
        nullable_with(expr, &self.nullable)
    }

    /// The rules an expression can refer to before it has matched a message.
    fn first_refs(&self, expr: &'g Expr, found: &mut BTreeSet<&'g str>) {
        match expr {
            Expr::Message(_) => {}
            Expr::Ref(name) => {
                found.insert(name);
            }
            Expr::Seq(items) => {
                for item in items {
                    self.first_refs(item, found);
                    if !self.nullable(item) {
                        break;
                    }
                }
            }
            Expr::Alt(options) => {
                for option in options {
                    self.first_refs(option, found);
                }
            }
            Expr::Star(inner) | Expr::Plus(inner) | Expr::Opt(inner) => {
                self.first_refs(inner, found);
            }
        }
    }

    /// The messages that can come first from an expression, once for each way they can.
    fn first(&self, expr: &Expr, out: &mut Vec<Message>) {
        match expr {
            Expr::Message(m) => out.push(m.clone()),
            Expr::Ref(name) => self.first(self.bodies[name.as_str()], out),
            Expr::Seq(items) => self.first_seq(items, out),
            Expr::Alt(options) => {
                for option in options {
                    self.first(option, out);
                }
            }
            Expr::Star(inner) | Expr::Plus(inner) | Expr::Opt(inner) => self.first(inner, out),
        }
    }

    fn first_seq(&self, items: &[Expr], out: &mut Vec<Message>) {
        for item in items {
            self.first(item, out);
            if !self.nullable(item) {
                break;
            }
        }
    }

    fn begins_with(&self, expr: &Expr, label: &str) -> bool {
        let mut first = Vec::new();
        self.first(expr, &mut first);
        first.iter().any(|m| m.label == label)
    }

    /// What remains of an expression once a message of this label has matched its start.
    fn derive(&self, expr: &Expr, label: &str) -> Option<Vec<Expr>> {
        match expr {
            Expr::Message(m) => (m.label == label).then(Vec::new),
            Expr::Ref(name) => self.derive(self.bodies[name.as_str()], label),
            Expr::Seq(items) => self.derive_seq(items, label),
            Expr::Alt(options) => {
                let option = options
                    .iter()
                    .find(|option| self.begins_with(option, label))?;
                self.derive(option, label)
            }
            Expr::Star(inner) | Expr::Plus(inner) => {
                let mut rest = self.derive(inner, label)?;
                rest.push(Expr::Star(inner.clone()));
                Some(rest)
            }
            Expr::Opt(inner) => self.derive(inner, label),
        }
    }

    fn derive_seq(&self, items: &[Expr], label: &str) -> Option<Vec<Expr>> {
        for (i, item) in items.iter().enumerate() {
            if self.begins_with(item, label) {
                let mut rest = self.derive(item, label)?;
                rest.extend(items[i + 1..].iter().cloned());
                return Some(flatten(rest));
            }
            if !self.nullable(item) {
                return None;
            }
        }
        None
    }

    fn build(&self, kind: &str) -> Result<Machine, Vec<Error>> {
        let mut errors = Vec::new();
        let start = alloc::vec![Expr::Ref(String::from(kind))];
        let mut index: BTreeMap<Vec<Expr>, usize> = BTreeMap::new();
        let mut remainders: Vec<Vec<Expr>> = Vec::new();
        let mut states: Vec<State> = Vec::new();
        let mut todo = VecDeque::new();
        index.insert(start.clone(), 0);
        remainders.push(start);
        todo.push_back(0);

        while let Some(at) = todo.pop_front() {
            let remainder = remainders[at].clone();
            let name = state_name(&remainder);
            let mut first = Vec::new();
            self.first_seq(&remainder, &mut first);

            let mut labels: Vec<&str> = first.iter().map(|m| m.label.as_str()).collect();
            labels.sort_unstable();
            let mut repeated: Vec<&str> = labels
                .windows(2)
                .filter(|pair| pair[0] == pair[1])
                .map(|pair| pair[0])
                .collect();
            repeated.dedup();
            for &label in &repeated {
                errors.push(Error::anywhere(Problem::Ambiguous {
                    kind: String::from(kind),
                    state: name.clone(),
                    label: String::from(label),
                }));
            }
            labels.dedup();
            // Where a label is ambiguous the machine has no one state it leads to, so it is not
            // followed: what lies past it would only repeat the problem.
            labels.retain(|label| !repeated.contains(label));

            let senders: BTreeSet<&str> = first.iter().map(|m| m.side.as_str()).collect();
            if senders.len() > 1 {
                errors.push(Error::anywhere(Problem::MixedState {
                    kind: String::from(kind),
                    state: name.clone(),
                }));
            }
            if !first.is_empty() && remainder.iter().all(|item| self.nullable(item)) {
                errors.push(Error::anywhere(Problem::EndWithMoves {
                    kind: String::from(kind),
                    state: name.clone(),
                }));
            }

            let mut moves = Vec::new();
            for label in labels {
                let Some(next) = self.derive_seq(&remainder, label) else {
                    continue;
                };
                let to = if let Some(&known) = index.get(&next) {
                    known
                } else {
                    if remainders.len() == MOST_STATES {
                        return Err(alloc::vec![Error::anywhere(Problem::TooManyStates(
                            String::from(kind)
                        ))]);
                    }
                    let fresh = remainders.len();
                    index.insert(next.clone(), fresh);
                    remainders.push(next);
                    todo.push_back(fresh);
                    fresh
                };
                moves.push(Move {
                    label: String::from(label),
                    to,
                });
            }
            let sender = first.first().map(|m| m.side.clone());
            if states.len() <= at {
                states.resize(
                    at + 1,
                    State {
                        name: String::new(),
                        sender: None,
                        moves: Vec::new(),
                    },
                );
            }
            states[at] = State {
                name,
                sender,
                moves,
            };
        }

        // A machine with a problem in its states is not what the grammar meant, so whether its
        // ends can be reached says nothing more.
        if !errors.is_empty() {
            return Err(errors);
        }

        // An end must be reachable from each state; walk back from the ends.
        let mut back: Vec<Vec<usize>> = alloc::vec![Vec::new(); states.len()];
        for (from, state) in states.iter().enumerate() {
            for m in &state.moves {
                back[m.to].push(from);
            }
        }
        let mut live: Vec<bool> = states.iter().map(State::is_end).collect();
        let mut todo: Vec<usize> = (0..states.len()).filter(|&i| live[i]).collect();
        while let Some(at) = todo.pop() {
            for &from in &back[at] {
                if !live[from] {
                    live[from] = true;
                    todo.push(from);
                }
            }
        }
        for (state, alive) in states.iter().zip(&live) {
            if !alive {
                errors.push(Error::anywhere(Problem::NoEnd {
                    kind: String::from(kind),
                    state: state.name.clone(),
                }));
            }
        }

        if errors.is_empty() {
            Ok(Machine {
                name: String::from(kind),
                states,
                pacing: BTreeMap::new(),
                cancelling: BTreeMap::new(),
                limit: None,
                below: BTreeSet::new(),
            })
        } else {
            Err(errors)
        }
    }
}

/// Splices sequences into the sequence around them, so one remainder has one form.
fn flatten(items: Vec<Expr>) -> Vec<Expr> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Expr::Seq(inner) => out.extend(flatten(inner)),
            other => out.push(other),
        }
    }
    out
}

fn state_name(remainder: &[Expr]) -> String {
    match remainder {
        [] => String::from("end"),
        [Expr::Ref(name)] => name.clone(),
        [item] => syntax::render(item),
        items => syntax::render(&Expr::Seq(items.to_vec())),
    }
}

/// Takes the `precede` lines: each names two kinds, once, with no kind above itself through any
/// chain of them, and each kind that takes precedence has a limit.
fn precedence(declared: &[Declared], machines: &mut [Machine], errors: &mut Vec<Error>) {
    for d in declared {
        let below = d
            .side
            .clone()
            .expect("the parser gives `precede` the kind below");
        let unknown = [&d.kind, &below]
            .into_iter()
            .find(|name| !machines.iter().any(|m| m.name == **name));
        if let Some(name) = unknown {
            errors.push(Error::at(
                d.line,
                Problem::UnknownKind {
                    declaration: String::from("precede"),
                    kind: name.clone(),
                },
            ));
            continue;
        }
        let machine = machines
            .iter_mut()
            .find(|m| m.name == d.kind)
            .expect("known");
        if !machine.below.insert(below.clone()) {
            errors.push(Error::at(
                d.line,
                Problem::DuplicateDeclaration {
                    declaration: String::from("precede"),
                    kind: d.kind.clone(),
                    side: Some(below),
                },
            ));
        }
    }
    if !errors.is_empty() {
        return;
    }
    // A kind that can reach itself through the kinds below it lies on a cycle.
    let mut cycles: BTreeSet<Vec<String>> = BTreeSet::new();
    for machine in machines.iter() {
        let mut seen = BTreeSet::new();
        let mut waiting: Vec<&str> = machine.below.iter().map(String::as_str).collect();
        while let Some(name) = waiting.pop() {
            if !seen.insert(name) {
                continue;
            }
            if let Some(next) = machines.iter().find(|m| m.name == name) {
                waiting.extend(next.below.iter().map(String::as_str));
            }
        }
        if seen.contains(machine.name.as_str()) {
            // The cycle's kinds: those that reach this one and that this one reaches.
            let mut members: Vec<String> = machines
                .iter()
                .filter(|m| {
                    seen.contains(m.name.as_str()) && reaches(machines, &m.name, &machine.name)
                })
                .map(|m| m.name.clone())
                .collect();
            members.sort_unstable();
            cycles.insert(members);
        }
    }
    for cycle in cycles {
        errors.push(Error::anywhere(Problem::PrecedenceCycle(cycle)));
    }
    for machine in machines.iter() {
        if !machine.below.is_empty() && machine.limit.is_none() {
            errors.push(Error::anywhere(Problem::PrecedenceWithoutLimit(
                machine.name.clone(),
            )));
        }
    }
}

/// Whether `from` takes precedence over `to` through some chain of `precede` lines.
fn reaches(machines: &[Machine], from: &str, to: &str) -> bool {
    let mut seen = BTreeSet::new();
    let mut waiting = alloc::vec![from];
    while let Some(name) = waiting.pop() {
        let Some(machine) = machines.iter().find(|m| m.name == name) else {
            continue;
        };
        for below in &machine.below {
            if below == to {
                return true;
            }
            if seen.insert(below.as_str()) {
                waiting.push(below);
            }
        }
    }
    false
}
