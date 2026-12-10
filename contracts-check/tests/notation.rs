// SPDX-License-Identifier: BUSL-1.1
//! The notation, a grammar for writing contracts by hand. It is a tool, not part of a contract:
//! what these tests hold it to is that writings with one meaning give one contract, and that
//! what no contract may be is refused.

use contracts_check::{Contract, Problem, Side, notation};

fn contract(text: &str) -> Contract {
    match notation::compile(text) {
        Ok(compiled) => compiled.into_contract(),
        Err(errors) => panic!("refused: {errors:?}"),
    }
}

fn refuse(text: &str) -> Vec<Problem> {
    match notation::compile(text) {
        Ok(compiled) => panic!("accepted: {:?}", compiled.contract()),
        Err(errors) => errors.into_iter().map(|error| error.problem).collect(),
    }
}

const RUN: &str = "\
kind run_command = desk:Run(argv 4096) running
running = output running / outcome
output  = rescue:Stdout(bytes 65536) / rescue:Stderr(bytes 65536)
outcome = rescue:Exited(code 4) / rescue:Failed(reason 256)
limit run_command 8
";

#[test]
fn writings_that_differ_only_in_what_never_crosses_the_wire_are_one_contract() {
    let first = contract(RUN);
    for text in [
        // Order, white space, comments, and parentheses.
        "\
# The same contract, written differently.
limit run_command 8
outcome = rescue:Failed(reason 256)
        / rescue:Exited(code 4)
output = (rescue:Stderr(bytes 65536) / rescue:Stdout(bytes 65536))
running = outcome / output running
kind run_command = desk:Run( argv 4096 ) running
",
        // Rule, side, and field names, and repetition written as a loop.
        "\
kind run_command = a:Run(command 4096) (b:Stdout(d 65536) / b:Stderr(d 65536))*
                   (b:Exited(c 4) / b:Failed(why 256))
limit run_command 8
",
    ] {
        assert_eq!(contract(text), first, "{text}");
    }
    assert_eq!(
        contract("kind x = a:A+ a:B\nlimit x 1\n"),
        contract("kind x = a:A a:A* a:B\nlimit x 1\n")
    );
    // States with one future are one state.
    assert_eq!(
        contract("kind x = a:A y / a:B z\ny = b:D\nz = b:D\nlimit x 1\n"),
        contract("kind x = a:A b:D / a:B b:D\nlimit x 1\n")
    );
}

#[test]
fn writings_that_differ_in_what_crosses_the_wire_are_different_contracts() {
    let first = contract(RUN);
    for text in [
        RUN.replace("Stdout", "Output"),
        RUN.replace("run_command", "run"),
        RUN.replace("Stdout(bytes 65536)", "Stdout(bytes 10)"),
        RUN.replace("limit run_command 8", "limit run_command 9"),
        format!("{RUN}cancel run_command desk 8\n"),
        format!("{RUN}pace run_command rescue 4\n"),
    ] {
        assert_ne!(contract(&text), first, "{text}");
    }
}

#[test]
fn every_field_has_a_size_and_every_kind_a_limit() {
    assert_eq!(
        refuse("kind put = a:Put(name 8, data) b:Done\nlimit put 1\n"),
        [Problem::Unsized {
            label: "Put".into(),
            field: 1
        }]
    );
    assert_eq!(
        refuse("kind put = a:Put(data 8) b:Done\n"),
        [Problem::NoLimit("put".into())]
    );
}

#[test]
fn pacing_must_have_an_effect() {
    // Each of b's messages ends the conversation, so credit could never be granted to it.
    assert_eq!(
        refuse("kind ask = a:Ask() (b:Yes / b:No)\nlimit ask 1\npace ask b 2\n"),
        [Problem::PaceWithoutEffect {
            kind: "ask".into(),
            side: "b".into()
        }]
    );
    contract("kind ask = a:Ask() (b:Part(x 1))* b:Done\nlimit ask 1\npace ask b 2\n");
}

#[test]
fn a_side_that_only_cancels_is_side_one() {
    let compiled =
        notation::compile("kind note = a:Note(text 8)\nlimit note 1\ncancel note b 16\n")
            .expect("contract");
    assert_eq!(compiled.side("a"), Some(Side::Zero));
    assert_eq!(compiled.side("b"), Some(Side::One));
}

#[test]
fn what_no_contract_may_be_is_refused() {
    let one = |text: &str| -> Problem {
        let problems = refuse(text);
        assert_eq!(problems.len(), 1, "{text}: {problems:?}");
        problems.into_iter().next().expect("one")
    };
    assert!(matches!(
        one("kind race = a:Ping / b:Pong\nlimit race 1\n"),
        Problem::MixedState { .. }
    ));
    assert!(matches!(
        one("kind spin = a:Go spin\nlimit spin 1\n"),
        Problem::NoEnd { .. }
    ));
    assert!(matches!(
        one("kind three = a:One b:Two c:Three\nlimit three 1\n"),
        Problem::TooManySides(_)
    ));
    assert!(matches!(
        one("kind mixed = a:Say(t 1) b:Ok a:Say(t 2)\nlimit mixed 1\n"),
        Problem::InconsistentMessage(_)
    ));
    assert!(matches!(
        one("kind a = x:A\nkind b = x:B\nlimit a 1\nlimit b 1\nprecede a b\nprecede b a\n"),
        Problem::PrecedenceCycle(_)
    ));
}

#[test]
fn notation_problems_name_their_line() {
    let errors =
        notation::compile("kind good = a:Go\nbad = a:Go /\n  \nworse = a:\n").expect_err("refused");
    let lines: Vec<Option<usize>> = errors.iter().map(|error| error.line).collect();
    assert_eq!(lines, [Some(2), Some(4)]);
}
