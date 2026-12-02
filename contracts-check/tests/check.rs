// SPDX-License-Identifier: BUSL-1.1
//! The checker against contracts it accepts and contracts it refuses.

use contracts_check::{Contract, Problem, check};

fn accept(text: &str) -> Contract {
    match check(text) {
        Ok(contract) => contract,
        Err(errors) => {
            let lines: Vec<String> = errors.iter().map(ToString::to_string).collect();
            panic!("refused:\n{}", lines.join("\n"))
        }
    }
}

fn refuse(text: &str) -> Vec<Problem> {
    match check(text) {
        Ok(contract) => panic!("accepted:\n{}", contract.canonical()),
        Err(errors) => errors.into_iter().map(|error| error.problem).collect(),
    }
}

/// Each state's name, sender, and moves as `label -> state name`.
fn describe(contract: &Contract, kind: &str) -> Vec<String> {
    let machine = contract.kind(kind).expect("kind");
    machine
        .states()
        .iter()
        .map(|state| {
            let moves: Vec<String> = state
                .moves()
                .iter()
                .map(|m| format!("{} -> {}", m.label, machine.states()[m.to].name()))
                .collect();
            format!(
                "{} [{}] {}",
                state.name(),
                state.sender().unwrap_or("end"),
                moves.join(", ")
            )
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
    let contract = accept(RUN_COMMAND);
    assert_eq!(contract.sides(), ["desk", "rescue"]);
    assert_eq!(
        describe(&contract, "run_command"),
        [
            "run_command [desk] Run -> running",
            "running [rescue] Exited -> end, Failed -> end, Stderr -> running, Stdout -> running",
            "end [end] ",
        ]
    );
}

#[test]
fn step_follows_the_machine_and_refuses_what_a_state_does_not_allow() {
    let contract = accept(RUN_COMMAND);
    let machine = contract.kind("run_command").expect("kind");
    let running = machine.step(0, "Run").expect("Run");
    assert_eq!(machine.state("running"), Some(running));
    assert_eq!(machine.step(running, "Stdout"), Some(running));
    assert_eq!(machine.step(0, "Stdout"), None);
    let end = machine.step(running, "Exited").expect("Exited");
    assert!(machine.states()[end].is_end());
    assert_eq!(machine.step(end, "Stdout"), None);
}

#[test]
fn messages_are_known_by_label() {
    let contract = accept(RUN_COMMAND);
    let run = contract.message("Run").expect("Run");
    assert_eq!(run.side, "desk");
    assert_eq!(
        run.fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["argv"]
    );
    assert!(contract.message("Nothing").is_none());
}

#[test]
fn a_one_way_conversation_ends_once_its_message_is_sent() {
    let contract = accept("kind note = a:Note(text)\n");
    assert_eq!(
        describe(&contract, "note"),
        ["note [a] Note -> end", "end [end] "]
    );
}

#[test]
fn a_state_no_rule_begins_is_named_by_what_remains() {
    let contract = accept("kind ask = a:Ask b:Answer a:Ack\n");
    assert_eq!(
        describe(&contract, "ask"),
        [
            "ask [a] Ask -> b:Answer a:Ack",
            "b:Answer a:Ack [b] Answer -> a:Ack",
            "a:Ack [a] Ack -> end",
            "end [end] ",
        ]
    );
}

#[test]
fn a_contract_has_several_kinds_and_continuation_lines() {
    let contract = accept(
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
        [
            "typing [desk] Done -> end, Keys -> typing, Resize -> typing",
            "end [end] "
        ]
    );
}

#[test]
fn repetition_and_options_build_machines_with_named_remainders() {
    let contract = accept(
        "\
kind upload = desk:Offer(name, size) (rescue:Refuse(reason) / rescue:Accept receiving)
receiving = desk:Chunk(offset, bytes)* desk:Finish(name, hash) (rescue:Ok / rescue:Corrupt)
",
    );
    assert_eq!(
        describe(&contract, "upload"),
        [
            "upload [desk] Offer -> rescue:Accept receiving / rescue:Refuse(reason)",
            "rescue:Accept receiving / rescue:Refuse(reason) [rescue] Accept -> receiving, \
             Refuse -> end",
            "receiving [desk] Chunk -> desk:Chunk(offset, bytes)* desk:Finish(name, hash) \
             (rescue:Corrupt / rescue:Ok), Finish -> rescue:Corrupt / rescue:Ok",
            "end [end] ",
            "desk:Chunk(offset, bytes)* desk:Finish(name, hash) (rescue:Corrupt / rescue:Ok) \
             [desk] Chunk -> desk:Chunk(offset, bytes)* desk:Finish(name, hash) \
             (rescue:Corrupt / rescue:Ok), Finish -> rescue:Corrupt / rescue:Ok",
            "rescue:Corrupt / rescue:Ok [rescue] Corrupt -> end, Ok -> end",
        ]
    );
}

#[test]
fn two_writings_of_one_contract_have_one_canonical_form() {
    let first = accept(RUN_COMMAND);
    let second = accept(
        "\
# The same contract, written differently.
outcome = rescue:Failed(reason)
        / rescue:Exited(code)
output = (rescue:Stderr(bytes) / rescue:Stdout(bytes))
running = outcome / output running
kind run_command = desk:Run( argv ) running
",
    );
    assert_eq!(first.canonical(), second.canonical());
    assert_eq!(
        first.canonical(),
        "\
outcome = rescue:Exited(code) / rescue:Failed(reason)
output = rescue:Stderr(bytes) / rescue:Stdout(bytes)
kind run_command = desk:Run(argv) running
running = outcome / output running
"
    );
}

#[test]
fn the_canonical_form_reads_back_as_the_same_contract() {
    let first = accept(RUN_COMMAND);
    let again = accept(first.canonical());
    assert_eq!(first, again);
}

#[test]
fn a_contract_that_differs_in_a_name_is_another_contract() {
    let first = accept(RUN_COMMAND);
    let renamed = accept(&RUN_COMMAND.replace("running", "busy"));
    assert_ne!(first.canonical(), renamed.canonical());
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
fn nested_repetition_builds_a_finite_machine() {
    let contract = accept("kind batches = (a:Batch b:Item* b:End)+ a:Done\n");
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
fn a_side_can_be_paced_in_a_kind() {
    let contract = accept(&format!("{RUN}pace run_command rescue 16\n"));
    let machine = contract.kind("run_command").expect("kind");
    assert_eq!(machine.pace("rescue"), Some(16));
    assert_eq!(machine.pace("desk"), None);
    assert!(
        contract
            .canonical()
            .ends_with("pace run_command rescue 16\n")
    );
}

#[test]
fn pacing_is_part_of_the_canonical_form() {
    let paced = accept(&format!(
        "pace run_command rescue 1\n{RUN}pace run_command desk 2\n"
    ));
    let reordered = accept(&format!(
        "pace run_command desk 2\npace run_command rescue 1\n{RUN}"
    ));
    assert_eq!(paced, reordered);
    assert_ne!(paced, accept(RUN));
    assert_ne!(paced, accept(&format!("{RUN}pace run_command desk 2\n")));
    assert_eq!(accept(paced.canonical()), paced);
}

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
fn sides_may_be_given_the_right_to_cancel() {
    let contract = accept(&format!(
        "{RUN}cancel run_command desk 64\ncancel run_command rescue 0\n"
    ));
    let machine = contract.kind("run_command").expect("kind");
    assert_eq!(machine.cancel("desk"), Some(64));
    assert_eq!(machine.cancel("rescue"), Some(0));
    assert_eq!(
        accept(RUN)
            .kind("run_command")
            .expect("kind")
            .cancel("desk"),
        None
    );

    // A side that only cancels is a side of the contract.
    let one_way = accept("kind note = a:Note(text)\ncancel note b 16\n");
    assert_eq!(one_way.sides(), ["a", "b"]);
    assert!(matches!(
        refuse(&format!("{RUN}cancel run_command viewer 1\n")).as_slice(),
        [Problem::TooManySides(_)]
    ));
    assert_eq!(
        refuse(&format!(
            "{RUN}cancel run_command desk 1\ncancel run_command desk 2\n"
        )),
        [Problem::DuplicateDeclaration {
            declaration: "cancel".into(),
            kind: "run_command".into(),
            side: Some("desk".into())
        }]
    );
}

#[test]
fn a_kind_can_limit_its_open_conversations() {
    let contract = accept(&format!("{RUN}limit run_command 8\n"));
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

#[test]
fn values_can_have_sizes() {
    let contract = accept("kind put = a:Put(name 255, data 65536, note) b:Done\n");
    let fields = &contract.message("Put").expect("Put").fields;
    let sizes: Vec<_> = fields.iter().map(|f| (f.name.as_str(), f.size)).collect();
    assert_eq!(
        sizes,
        [("name", Some(255)), ("data", Some(65536)), ("note", None)]
    );
    assert!(
        contract
            .canonical()
            .contains("a:Put(name 255, data 65536, note)")
    );
    assert_eq!(
        refuse("kind put = a:Put(data 1) b:Done a:Put(data 2)\n"),
        [Problem::InconsistentMessage("Put".into())]
    );
}

#[test]
fn declarations_are_part_of_the_canonical_form() {
    let text =
        format!("pace run_command rescue 4\nlimit run_command 2\n{RUN}cancel run_command desk 8\n");
    let contract = accept(&text);
    assert!(
        contract.canonical().ends_with(
            "cancel run_command desk 8\nlimit run_command 2\npace run_command rescue 4\n"
        )
    );
    assert_eq!(accept(contract.canonical()), contract);
    assert_ne!(
        contract,
        accept(&text.replace("limit run_command 2", "limit run_command 3"))
    );
}
