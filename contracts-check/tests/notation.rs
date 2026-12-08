// SPDX-License-Identifier: BUSL-1.1
//! The notation, a grammar for writing contracts by hand, against writings it accepts and
//! writings it refuses, and the one contract each accepted writing means.

use contracts_check::{Contract, Problem, Side, notation::Compiled};

fn check(text: &str) -> Result<Compiled, Vec<contracts_check::Error>> {
    contracts_check::notation::compile(text)
}

fn accept(text: &str) -> Compiled {
    match check(text) {
        Ok(compiled) => compiled,
        Err(errors) => {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            panic!("refused:\n{}", lines.join("\n"))
        }
    }
}

fn contract(text: &str) -> Contract {
    accept(text).into_contract()
}

fn refuse(text: &str) -> Vec<Problem> {
    match check(text) {
        Ok(compiled) => panic!("accepted:\n{:?}", compiled.contract()),
        Err(errors) => errors.into_iter().map(|error| error.problem).collect(),
    }
}

/// Each state's number, sender, and moves as `label -> state`.
fn describe(contract: &Contract, kind: &str) -> Vec<String> {
    let machine = contract.kind(kind).expect("kind");
    machine
        .states()
        .iter()
        .enumerate()
        .map(|(number, state)| {
            let moves: Vec<String> = state
                .moves()
                .iter()
                .map(|m| format!("{} -> {}", m.label, m.to))
                .collect();
            let sender = state
                .sender()
                .map_or_else(|| "end".to_owned(), |side| side.index().to_string());
            format!("{number} [{sender}] {}", moves.join(", "))
        })
        .collect()
}

const RUN_COMMAND: &str = "\
kind run_command = desk:Run(argv) running
running = output running / outcome
output  = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome = rescue:Exited(code) / rescue:Failed(reason)
";

#[test]
fn a_loop_returns_to_the_state_its_rule_names() {
    let compiled = accept(RUN_COMMAND);
    // `Exited` is the first label, so its sender, rescue, is side 0.
    assert_eq!(compiled.side("rescue"), Some(Side::Zero));
    assert_eq!(compiled.side("desk"), Some(Side::One));
    assert_eq!(
        describe(compiled.contract(), "run_command"),
        [
            "0 [1] Run -> 1",
            "1 [0] Exited -> 2, Failed -> 2, Stderr -> 1, Stdout -> 1",
            "2 [end] ",
        ]
    );
    assert_eq!(compiled.state("run_command", "running"), Some(1));
    assert_eq!(compiled.state("run_command", "end"), Some(2));
    assert_eq!(
        compiled.contract().kind("run_command").expect("kind").end(),
        2
    );
}

#[test]
fn step_follows_the_machine_and_refuses_what_a_state_does_not_allow() {
    let contract = contract(RUN_COMMAND);
    let machine = contract.kind("run_command").expect("kind");
    let running = machine.step(0, "Run").expect("Run");
    assert_eq!(machine.step(running, "Stdout"), Some(running));
    assert_eq!(machine.step(0, "Stdout"), None);
    let end = machine.step(running, "Exited").expect("Exited");
    assert!(machine.states()[end].is_end());
    assert_eq!(machine.step(end, "Stdout"), None);
}

#[test]
fn messages_are_known_by_label() {
    let contract = contract(RUN_COMMAND);
    let run = contract.message("Run").expect("Run");
    assert_eq!(run.side, Side::One);
    assert_eq!(run.fields, [None]);
    assert!(contract.message("Nothing").is_none());
}

#[test]
fn a_one_way_conversation_ends_once_its_message_is_sent() {
    assert_eq!(
        describe(&contract("kind note = a:Note(text)\n"), "note"),
        ["0 [0] Note -> 1", "1 [end] "]
    );
}

#[test]
fn states_are_numbered_by_a_walk_in_label_order() {
    let compiled = accept("kind ask = a:Ask b:Answer a:Ack\n");
    assert_eq!(
        describe(compiled.contract(), "ask"),
        [
            "0 [0] Ask -> 1",
            "1 [1] Answer -> 2",
            "2 [0] Ack -> 3",
            "3 [end] ",
        ]
    );
    assert_eq!(compiled.state("ask", "b:Answer a:Ack"), Some(1));
}

#[test]
fn a_contract_has_several_kinds_and_continuation_lines() {
    let contract = contract(
        "\
kind shell = desk:Open(name, rows, cols) attached
attached = rescue:Output(bytes) attached / rescue:Exited(code)
kind typing = desk:Keys(name, bytes) typing / desk:Resize(name, rows, cols) typing
            / desk:Done
",
    );
    let names: Vec<&str> = contract.kinds().iter().map(|kind| kind.name()).collect();
    assert_eq!(names, ["shell", "typing"]);
    assert_eq!(
        describe(&contract, "typing"),
        ["0 [0] Done -> 1, Keys -> 0, Resize -> 0", "1 [end] "]
    );
}

#[test]
fn states_with_one_future_are_one_state() {
    let compiled = accept(
        "\
kind upload = desk:Offer(name, size) (rescue:Refuse(reason) / rescue:Accept receiving)
receiving = desk:Chunk(offset, bytes)* desk:Finish(name, hash) (rescue:Ok / rescue:Corrupt)
",
    );
    // After a chunk, what remains is what `receiving` is: the two are merged.
    assert_eq!(
        describe(compiled.contract(), "upload"),
        [
            "0 [1] Offer -> 1",
            "1 [0] Accept -> 2, Refuse -> 3",
            "2 [1] Chunk -> 2, Finish -> 4",
            "3 [end] ",
            "4 [0] Corrupt -> 3, Ok -> 3",
        ]
    );
    assert_eq!(
        compiled.state(
            "upload",
            "desk:Chunk(offset, bytes)* desk:Finish(name, hash) (rescue:Corrupt / rescue:Ok)"
        ),
        compiled.state("upload", "receiving")
    );
}

#[test]
fn writings_that_differ_only_in_what_never_crosses_the_wire_are_one_contract() {
    let first = contract(RUN_COMMAND);
    let same = [
        // Order, white space, comments, and parentheses.
        "\
# The same contract, written differently.
outcome = rescue:Failed(reason)
        / rescue:Exited(code)
output = (rescue:Stderr(bytes) / rescue:Stdout(bytes))
running = outcome / output running
kind run_command = desk:Run( argv ) running
",
        // Rule names, side names, and field names.
        "\
kind run_command = a:Run(command) busy
busy = b:Stdout(data) busy / b:Stderr(data) busy / b:Exited(c) / b:Failed(why)
",
        // Repetition written two ways.
        "kind run_command = desk:Run(argv) (rescue:Stdout(b) / rescue:Stderr(b))* \
         (rescue:Exited(c) / rescue:Failed(r))\n",
    ];
    for text in same {
        assert_eq!(contract(text), first, "{text}");
    }
    assert_eq!(
        contract("kind x = a:A+ a:B\n"),
        contract("kind x = a:A a:A* a:B\n")
    );
    assert_eq!(
        contract("kind x = a:A y / a:B z\ny = b:D\nz = b:D\n"),
        contract("kind x = a:A b:D / a:B b:D\n")
    );
}

#[test]
fn writings_that_differ_in_what_crosses_the_wire_are_different_contracts() {
    let first = contract(RUN_COMMAND);
    for text in [
        RUN_COMMAND.replace("Stdout", "Output"),
        RUN_COMMAND.replace("run_command", "run"),
        RUN_COMMAND.replace("Stdout(bytes)", "Stdout(bytes 10)"),
        RUN_COMMAND.replace("Run(argv)", "Run(argv, env)"),
        RUN_COMMAND.replace(
            "running = output running / outcome",
            "running = output running / outcome / rescue:Lost",
        ),
    ] {
        assert_ne!(contract(&text), first, "{text}");
    }
}

#[test]
fn nested_repetition_builds_a_finite_machine() {
    let contract = contract("kind batches = (a:Batch b:Item* b:End)+ a:Done\n");
    let machine = contract.kind("batches").expect("kind");
    assert_eq!(machine.states().len(), 4);
    let batch = machine.step(0, "Batch").expect("Batch");
    assert_eq!(machine.step(batch, "Item"), Some(batch));
    let between = machine.step(batch, "End").expect("End");
    assert_eq!(machine.step(between, "Batch"), Some(batch));
    let end = machine.step(between, "Done").expect("Done");
    assert!(machine.states()[end].is_end());
}

#[test]
fn declarations_are_held_by_side_number() {
    let compiled = accept(&format!(
        "{RUN_COMMAND}pace run_command rescue 16\ncancel run_command desk 64\n\
         cancel run_command rescue 0\nlimit run_command 8\n"
    ));
    let machine = compiled.contract().kind("run_command").expect("kind");
    let (desk, rescue) = (
        compiled.side("desk").expect("desk"),
        compiled.side("rescue").expect("rescue"),
    );
    assert_eq!(machine.pace(rescue), Some(16));
    assert_eq!(machine.pace(desk), None);
    assert_eq!(machine.cancel(desk), Some(64));
    assert_eq!(machine.cancel(rescue), Some(0));
    assert_eq!(machine.limit(), Some(8));
    assert_eq!(
        contract(RUN_COMMAND)
            .kind("run_command")
            .expect("kind")
            .cancel(desk),
        None
    );
}

#[test]
fn declarations_are_part_of_the_contract_and_their_order_is_not() {
    let text = format!(
        "pace run_command rescue 4\nlimit run_command 2\n{RUN_COMMAND}cancel run_command desk 8\n"
    );
    let first = contract(&text);
    let reordered = contract(&format!(
        "{RUN_COMMAND}cancel run_command desk 8\nlimit run_command 2\npace run_command rescue 4\n"
    ));
    assert_eq!(first, reordered);
    for changed in [
        text.replace("limit run_command 2", "limit run_command 3"),
        text.replace("pace run_command rescue 4", "pace run_command rescue 5"),
        text.replace("cancel run_command desk 8", "cancel run_command rescue 8"),
    ] {
        assert_ne!(contract(&changed), first, "{changed}");
    }
}

#[test]
fn a_side_that_only_cancels_is_side_one() {
    let compiled = accept("kind note = a:Note(text)\ncancel note b 16\n");
    assert_eq!(compiled.side("a"), Some(Side::Zero));
    assert_eq!(compiled.side("b"), Some(Side::One));
    let machine = compiled.contract().kind("note").expect("note");
    assert_eq!(machine.cancel(Side::One), Some(16));
    assert!(matches!(
        refuse(&format!("{RUN_COMMAND}cancel run_command viewer 1\n")).as_slice(),
        [Problem::TooManySides(_)]
    ));
    assert_eq!(
        refuse(&format!(
            "{RUN_COMMAND}cancel run_command desk 1\ncancel run_command desk 2\n"
        )),
        [Problem::DuplicateDeclaration {
            declaration: "cancel".into(),
            kind: "run_command".into(),
            side: Some("desk".into())
        }]
    );
}

#[test]
fn values_can_have_sizes() {
    let contract = contract("kind put = a:Put(name 255, data 65536, note) b:Done\n");
    assert_eq!(
        contract.message("Put").expect("Put").fields,
        [Some(255), Some(65536), None]
    );
    assert_eq!(
        refuse("kind put = a:Put(data 1) b:Done a:Put(data 2)\n"),
        [Problem::InconsistentMessage("Put".into())]
    );
}

#[test]
fn a_state_where_both_sides_may_send_is_refused() {
    assert_eq!(
        refuse("kind race = a:Ping / b:Pong\n"),
        [Problem::MixedState {
            kind: "race".into(),
            state: "race".into()
        }]
    );
}

#[test]
fn two_ways_forward_with_one_label_are_refused() {
    assert_eq!(
        refuse("kind twice = a:Go b:Yes / a:Go b:No\n"),
        [Problem::Ambiguous {
            kind: "twice".into(),
            state: "twice".into(),
            label: "Go".into()
        }]
    );
}

#[test]
fn a_repetition_that_overlaps_what_follows_it_is_refused() {
    assert_eq!(
        refuse("kind more = a:Item* a:Item\n"),
        [Problem::Ambiguous {
            kind: "more".into(),
            state: "more".into(),
            label: "Item".into()
        }]
    );
}

#[test]
fn an_end_that_messages_leave_is_refused() {
    let problems = refuse("kind items = a:Start b:Item*\n");
    assert_eq!(
        problems,
        [Problem::EndWithMoves {
            kind: "items".into(),
            state: "b:Item*".into()
        },]
    );
    assert!(matches!(
        refuse("kind maybe = a:Hello?\n").as_slice(),
        [Problem::EndWithMoves { .. }]
    ));
}

#[test]
fn a_state_with_no_way_to_an_end_is_refused() {
    assert_eq!(
        refuse("kind forever = a:Tick forever\n"),
        [Problem::NoEnd {
            kind: "forever".into(),
            state: "forever".into()
        }]
    );
}

#[test]
fn recursion_other_than_last_is_refused() {
    assert_eq!(
        refuse("kind nest = a:Open nest b:Close / a:Leaf\n"),
        [Problem::NotRegular {
            rule: "nest".into(),
            through: "nest".into()
        }]
    );
    assert_eq!(
        refuse("kind outer = a:Go inner b:Back / a:Stop\ninner = b:In outer\n"),
        [Problem::NotRegular {
            rule: "outer".into(),
            through: "inner".into()
        }]
    );
    assert!(matches!(
        refuse("kind loop = (a:Step loop)* b:Done\n").as_slice(),
        [Problem::NotRegular { .. }]
    ));
}

#[test]
fn recursion_before_any_message_is_refused() {
    assert_eq!(
        refuse("kind spin = other / a:Go\nother = spin\n"),
        [
            Problem::Unguarded("other".into()),
            Problem::Unguarded("spin".into())
        ]
    );
}

#[test]
fn names_are_checked() {
    assert_eq!(
        refuse("kind a_kind = a:Go missing\n"),
        [Problem::UndefinedRule {
            rule: "a_kind".into(),
            name: "missing".into()
        }]
    );
    assert_eq!(
        refuse("kind a_kind = a:Go\nspare = b:Spare\n"),
        [Problem::UnusedRule("spare".into())]
    );
    assert_eq!(
        refuse("kind twice = a:Go\nkind twice = a:Stop\n"),
        [Problem::DuplicateRule("twice".into())]
    );
    assert_eq!(refuse("note = a:Note\n"), [Problem::NoKinds]);
}

#[test]
fn a_contract_has_two_sides() {
    assert_eq!(
        refuse("kind three = a:One b:Two c:Three\n"),
        [Problem::TooManySides(vec![
            "a".into(),
            "b".into(),
            "c".into()
        ])]
    );
}

#[test]
fn one_label_is_one_message() {
    assert_eq!(
        refuse("kind mixed = a:Say(text) b:Say(text)\n"),
        [Problem::InconsistentMessage("Say".into())]
    );
    assert_eq!(
        refuse("kind mixed = a:Say(text) b:Ok a:Say(words)\n"),
        [Problem::InconsistentMessage("Say".into())]
    );
}

#[test]
fn notation_problems_name_their_line() {
    let errors = check("kind good = a:Go\nbad = a:Go /\n  \nworse = a:\n").expect_err("refused");
    let lines: Vec<Option<usize>> = errors.iter().map(|error| error.line).collect();
    assert_eq!(lines, [Some(2), Some(4)]);
    assert!(
        errors
            .iter()
            .all(|error| matches!(error.problem, Problem::Syntax(_)))
    );
}

#[test]
fn reserved_words_cannot_name_rules() {
    assert!(matches!(
        refuse("end = a:Go\n").as_slice(),
        [Problem::Syntax(_)]
    ));
    assert!(matches!(
        refuse("kind kind = a:Go\n").as_slice(),
        [Problem::Syntax(_)]
    ));
}

#[test]
fn errors_read_as_sentences() {
    let errors = check("kind race = a:Ping / b:Pong\n").expect_err("refused");
    assert_eq!(
        errors[0].to_string(),
        "in `race`, both sides may send in state `race`"
    );
    let errors = check("x = \n").expect_err("refused");
    assert_eq!(
        errors[0].to_string(),
        "line 1: expected a message or a rule at the end of the rule"
    );
}

#[test]
fn a_repetition_whose_sender_differs_from_what_follows_is_refused() {
    assert!(matches!(
        refuse("kind batches = (a:Batch b:Item*)+ a:Done\n").as_slice(),
        [Problem::MixedState { .. }]
    ));
}

const RUN: &str = "\
kind run_command = desk:Run(argv) running
running = output running / outcome
output  = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome = rescue:Exited(code) / rescue:Failed(reason)
";

#[test]
fn pacing_is_checked() {
    assert_eq!(
        refuse(&format!("{RUN}pace running rescue 4\n")),
        [Problem::UnknownKind {
            declaration: "pace".into(),
            kind: "running".into()
        }]
    );
    assert_eq!(
        refuse("kind note = a:Note b:Ack\nkind poke = a:Poke\npace poke b 4\n"),
        [Problem::PaceSilentSide {
            kind: "poke".into(),
            side: "b".into()
        }]
    );
    assert_eq!(
        refuse(&format!(
            "{RUN}pace run_command rescue 4\npace run_command rescue 8\n"
        )),
        [Problem::DuplicateDeclaration {
            declaration: "pace".into(),
            kind: "run_command".into(),
            side: Some("rescue".into())
        }]
    );
    for bad in ["0", "4294967296", "x", "4 4", ""] {
        let problems = refuse(&format!("{RUN}pace run_command rescue {bad}\n"));
        assert!(
            matches!(problems.as_slice(), [Problem::Syntax(_)]),
            "{bad}: {problems:?}"
        );
    }
    assert!(matches!(
        refuse("kind pace = a:Note\n").as_slice(),
        [Problem::Syntax(_)]
    ));
}

#[test]
fn a_kind_can_limit_its_open_conversations() {
    let contract = contract(&format!("{RUN}limit run_command 8\n"));
    assert_eq!(contract.kind("run_command").expect("kind").limit(), Some(8));
    assert_eq!(
        refuse(&format!("{RUN}limit run_command 8\nlimit run_command 9\n")),
        [Problem::DuplicateDeclaration {
            declaration: "limit".into(),
            kind: "run_command".into(),
            side: None
        }]
    );
    assert_eq!(
        refuse(&format!("{RUN}limit output 8\n")),
        [Problem::UnknownKind {
            declaration: "limit".into(),
            kind: "output".into()
        }]
    );
    for bad in ["0", "desk 8"] {
        assert!(matches!(
            refuse(&format!("{RUN}limit run_command {bad}\n")).as_slice(),
            [Problem::Syntax(_)]
        ));
    }
}
