// SPDX-License-Identifier: BUSL-1.1
//! What the generator refuses: a contract with problems, and names that would not stand for one
//! thing in the generated code.

use contracts_build::generate;

fn refused(text: &str) -> Vec<String> {
    match generate(text) {
        Ok(_) => panic!("generated: {text}"),
        Err(problems) => problems,
    }
}

fn one(text: &str) -> String {
    let problems = refused(text);
    assert_eq!(problems.len(), 1, "{problems:?}");
    problems.into_iter().next().expect("one")
}

#[test]
fn a_contract_with_problems_is_refused_as_the_notation_reports_them() {
    let problems = refused("kind x = a:A(v 8)\nlimit x 1\n");
    assert!(problems[0].starts_with("line 1"), "{problems:?}");
}

#[test]
fn each_state_but_the_end_has_a_name() {
    // The states after `A` and `B` are `b:B a:C` and `a:C`, which no rule names.
    let problems = refused("kind x = a:A b:B a:C\nlimit x 1\n");
    assert_eq!(
        problems,
        [
            "`x`: the state `b:B a:C` has no name: write it as a rule",
            "`x`: the state `a:C` has no name: write it as a rule"
        ]
    );
    generate("kind x = a:A y\ny = b:B z\nz = a:C\nlimit x 1\n").expect("each state named");
}

#[test]
fn a_name_stands_for_one_state() {
    let problem = one("kind x = a:A y / a:B z\ny = b:D\nz = b:D\nlimit x 1\n");
    assert!(
        problem.contains("are one state of the contract"),
        "{problem}"
    );
}

#[test]
fn a_name_in_the_generated_code_stands_for_one_thing() {
    // A state named `received` becomes `Received`, which the kind's module names already.
    let problem = one("kind x = a:A received\nreceived = b:B\nlimit x 1\n");
    assert!(problem.contains("`Received`"), "{problem}");
    // A side's bindings and a state.
    let problem = one("kind x = a:A b_\nb_ = b:B\nlimit x 1\n");
    assert!(problem.contains("`B`"), "{problem}");
    // Two fields of one message.
    let problem = one("kind x = a:A(v u64, v bool)\nlimit x 1\ncancel x b 1\n");
    assert!(problem.contains("two fields named `v`"), "{problem}");
}

#[test]
fn names_rust_keeps_are_raw_and_those_it_cannot_take_are_refused() {
    let code = generate("kind x = a:A(type u64, match bool)\nlimit x 1\ncancel x b 1\n")
        .expect("generated");
    assert!(code.contains("pub r#type: u64"));
    assert!(code.contains("pub r#match: bool"));
    let problem = one("kind x = a:A(self u64)\nlimit x 1\ncancel x b 1\n");
    assert!(problem.contains("not a name Rust can use"), "{problem}");
}

#[test]
fn exact_fields_past_64_bytes_are_boxed() {
    let code = generate("kind x = a:A(small exact 64, large exact 65)\nlimit x 1\ncancel x b 1\n")
        .expect("generated");
    assert!(code.contains("pub small: [u8; 64]"));
    assert!(code.contains("pub large: ::std::boxed::Box<[u8; 65]>"));
}

#[test]
fn names_the_generated_code_keeps_for_itself_are_refused() {
    for (text, name) in [
        (
            "kind x = a:ENCODING\nlimit x 1\ncancel x b 1\n",
            "`ENCODING`",
        ),
        ("kind x = a:A y\ny = b:End\nlimit x 1\n", "`on_end`"),
        ("kind x = a:A y\ny = b:Settled\nlimit x 1\n", "`on_settled`"),
        ("kind x = a:A y\ny = b:A_B / b:AB\nlimit x 1\n", "`on_a_b`"),
        (
            "kind x = a:A y\ny = b:F y / b:FReturningCredit y / b:G\nlimit x 1\npace x b 1\n",
            "`on_f_returning_credit`",
        ),
        (
            "kind x = a:A context\ncontext = b:B\nlimit x 1\n",
            "`context`",
        ),
    ] {
        let problems = refused(text);
        assert!(
            problems.iter().any(|problem| problem.contains(name)),
            "{text}: {problems:?}"
        );
    }
    for text in [
        "kind x = a:A self\nself = b:B\nlimit x 1\n",
        "kind x = a:A self_\nself_ = b:B\nlimit x 1\n",
    ] {
        assert!(refused(text).iter().any(|p| p.contains("Rust")), "{text}");
    }
}

#[test]
fn a_credit_returning_behavior_is_offered_only_where_credit_is_still_owed() {
    let code = generate("kind x = a:A y\ny = b:Item y / b:Done\nlimit x 1\npace x b 2\n")
        .expect("generated");
    assert!(code.contains("pub fn on_item_returning_credit"));
    assert!(!code.contains("pub fn on_done_returning_credit"));
}

#[test]
fn a_contract_names_both_its_sides() {
    let problem = one("kind x = a:A\nlimit x 1\n");
    assert!(problem.contains("names one side"), "{problem}");
    generate("kind x = a:A\nlimit x 1\ncancel x b 1\n").expect("both sides named");
}

#[test]
fn a_kind_can_be_named_as_the_generated_code_names_its_own_fields() {
    let code =
        generate("kind running = a:Go next\nnext = b:Ok\nlimit running 1\n").expect("generated");
    assert!(code.contains("pub running: ::contracts_behaviors::typed::Opener"));
}

#[test]
fn a_name_the_generated_code_keeps_is_refused_only_where_it_would_clash() {
    let problem = one("kind x = a:ENCODING\nlimit x 1\ncancel x b 1\n");
    assert!(problem.contains("`ENCODING`"), "{problem}");
    // With fields, the message is a type alone, apart from the generated value.
    generate("kind x = a:ENCODING(n u64)\nlimit x 1\ncancel x b 1\n").expect("generated");
    // A kind, a module, is apart from the generated function.
    generate("kind contract = a:A\nlimit contract 1\ncancel contract b 1\n").expect("generated");
}
