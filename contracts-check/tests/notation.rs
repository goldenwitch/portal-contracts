// SPDX-License-Identifier: BUSL-1.1
//! The notation, a grammar for writing contracts by hand. It is a tool, not part of a contract:
//! what these tests hold it to is that writings with one meaning give one contract, and that
//! what no contract may be is refused.

use contracts_check::{Contract, Field, FieldType, Problem, Side, notation};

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
kind run_command = desk:Run(argv bytes 4096) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 4) / rescue:Failed(reason bytes 256)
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
outcome = rescue:Failed(reason bytes 256)
        / rescue:Exited(code bytes 4)
output = (rescue:Stderr(bytes bytes 65536) / rescue:Stdout(bytes bytes 65536))
running = outcome / output running
kind run_command = desk:Run( argv bytes 4096) running
",
        // Rule, side, and field names, and repetition written as a loop.
        "\
kind run_command = a:Run(command bytes 4096) (b:Stdout(d bytes 65536) / b:Stderr(d bytes 65536))*
                   (b:Exited(c bytes 4) / b:Failed(why bytes 256))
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
        RUN.replace("Stdout(bytes bytes 65536)", "Stdout(bytes bytes 10)"),
        RUN.replace("code bytes 4", "code exact 4"),
        RUN.replace("reason bytes 256", "reason text 256"),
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
        refuse("kind put = a:Put(name bytes 8, data bytes) b:Done\nlimit put 1\n"),
        [Problem::Unsized {
            label: "Put".into(),
            field: 1
        }]
    );
    assert_eq!(
        refuse("kind put = a:Put(data bytes 8) b:Done\n"),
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
    contract("kind ask = a:Ask() (b:Part(x bytes 1))* b:Done\nlimit ask 1\npace ask b 2\n");
}

#[test]
fn a_side_that_only_cancels_is_side_one() {
    let compiled =
        notation::compile("kind note = a:Note(text bytes 8)\nlimit note 1\ncancel note b 16\n")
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
        one("kind mixed = a:Say(t bytes 1) b:Ok a:Say(t bytes 2)\nlimit mixed 1\n"),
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

#[test]
fn each_field_has_a_type_and_a_size_its_type_allows() {
    let compiled = notation::compile(
        "kind t = a:T(b bytes 3, e exact 4, s text 5, n u64, f bool, m u64 8, g bool 1)\nlimit t 1\n",
    )
    .expect("contract");
    let fields = &compiled.contract().messages()[0].fields;
    let field = |ty, size| Field { ty, size };
    assert_eq!(
        fields,
        &[
            field(FieldType::Bytes, 3),
            field(FieldType::Exact, 4),
            field(FieldType::Text, 5),
            field(FieldType::U64, 8),
            field(FieldType::Bool, 1),
            field(FieldType::U64, 8),
            field(FieldType::Bool, 1),
        ]
    );
    for (text, ty, size) in [
        ("kind t = a:T(n u64 4)\nlimit t 1\n", FieldType::U64, 4),
        ("kind t = a:T(f bool 2)\nlimit t 1\n", FieldType::Bool, 2),
        ("kind t = a:T(b bytes 0)\nlimit t 1\n", FieldType::Bytes, 0),
        ("kind t = a:T(e exact 0)\nlimit t 1\n", FieldType::Exact, 0),
        ("kind t = a:T(s text 0)\nlimit t 1\n", FieldType::Text, 0),
    ] {
        assert_eq!(
            refuse(text),
            [Problem::BadSize {
                label: "T".into(),
                field: 0,
                ty,
                size
            }],
            "{text}"
        );
    }
    for ty in ["exact", "text"] {
        assert_eq!(
            refuse(&format!("kind t = a:T(v {ty})\nlimit t 1\n")),
            [Problem::Unsized {
                label: "T".into(),
                field: 0
            }]
        );
    }
    // A field with no type, or a type the notation does not have, is a writing error.
    for text in [
        "kind t = a:T(v 8)\nlimit t 1\n",
        "kind t = a:T(v string 8)\nlimit t 1\n",
    ] {
        let errors = notation::compile(text).expect_err("refused");
        assert_eq!(errors.len(), 1, "{text}: {errors:?}");
        assert_eq!(errors[0].line, Some(1), "{text}");
    }
}

#[test]
fn a_value_matches_its_field() {
    let field = |ty, size| Field { ty, size };
    let bytes = field(FieldType::Bytes, 2);
    assert!(bytes.matches(b"") && bytes.matches(b"\xff\x00") && !bytes.matches(b"abc"));
    let exact = field(FieldType::Exact, 2);
    assert!(exact.matches(b"ab") && !exact.matches(b"a") && !exact.matches(b"abc"));
    let text = field(FieldType::Text, 4);
    assert!(text.matches("é\0".as_bytes()) && text.matches(b""));
    assert!(!text.matches(b"\xc3"), "a character cut short");
    assert!(!text.matches(b"\xed\xa0\x80"), "a surrogate");
    assert!(!text.matches(b"abcde"), "past its size");
    let n = field(FieldType::U64, 8);
    assert!(n.matches(&u64::MAX.to_le_bytes()) && !n.matches(&[0; 4]));
    let flag = field(FieldType::Bool, 1);
    assert!(flag.matches(&[0]) && flag.matches(&[1]) && !flag.matches(&[2]) && !flag.matches(&[]));
    // A length is allowed when some value of that length could match.
    assert!(text.allows_length(0) && text.allows_length(4) && !text.allows_length(5));
    assert!(flag.allows_length(1) && !flag.allows_length(0));
}

#[test]
fn a_reason_can_be_empty_and_only_empty() {
    let empty = contract("kind x = a:A\nlimit x 1\ncancel x a 0\n");
    assert_eq!(empty.kind("x").and_then(|k| k.cancel(Side::Zero)), Some(0));
    assert_ne!(empty, contract("kind x = a:A\nlimit x 1\n"));
}

#[test]
fn a_repeated_message_is_one_whether_or_not_its_fixed_sizes_are_written() {
    let two = |first: &str, second: &str| {
        format!("kind j = a:A({first}) b:B\nkind k = a:A({second}) b:B\nlimit j 1\nlimit k 1\n")
    };
    assert_eq!(
        contract(&two("n u64, f bool", "n u64 8, f bool 1")),
        contract(&two("n u64, f bool", "n u64, f bool"))
    );
    // A repeat with another type, or another name, is another message under one label.
    for second in ["n exact 8", "m u64"] {
        let text = two("n u64", second);
        assert!(
            matches!(refuse(&text)[..], [Problem::InconsistentMessage(_)]),
            "{text}"
        );
    }
}

#[test]
fn a_name_stands_for_one_field_of_a_message() {
    assert_eq!(
        refuse("kind x = a:A(n u64, n bool)\nlimit x 1\n"),
        [Problem::DuplicateField {
            label: "A".into(),
            field: "n".into()
        }]
    );
}

#[test]
fn a_kind_named_with_a_capital_is_told_why() {
    let errors = notation::compile("kind Xy = a:A\nlimit Xy 1\n").expect_err("refused");
    assert!(
        errors[0]
            .to_string()
            .contains("begins with a lower-case letter"),
        "{errors:?}"
    );
}

#[test]
fn a_version_line_gives_the_contract_its_version_once() {
    let plain = contract(RUN);
    assert_eq!(plain.version(), None);
    let versioned = contract(&format!("version 2.1.0-rc.1+build.7  # a comment\n{RUN}"));
    assert_eq!(versioned.version(), Some("2.1.0-rc.1+build.7"));
    assert_eq!(versioned.kinds(), plain.kinds());
    assert_ne!(versioned.bytes(), plain.bytes());
    assert_eq!(&versioned.bytes()[..plain.bytes().len()], plain.bytes());
    // Where the line stands does not matter.
    assert_eq!(
        contract(&format!("{RUN}version 2.1.0-rc.1+build.7\n")),
        versioned
    );

    assert_eq!(
        refuse(&format!("version 1.0.0\n{RUN}version 1.0.1\n")),
        [Problem::DuplicateVersion]
    );
    assert_eq!(
        refuse(&format!("version 1.0\n{RUN}")),
        [Problem::BadVersion("1.0".into())]
    );
    assert_eq!(
        refuse(&format!("version 1.0.0 extra\n{RUN}")),
        [Problem::BadVersion("1.0.0 extra".into())]
    );
    let errors = notation::compile(&format!("{RUN}version 01.0.0\n")).expect_err("refused");
    assert_eq!(errors[0].line, Some(6));

    // A rule may still be named `version`.
    let named = contract("kind run = desk:Run version\nversion = rescue:Done\nlimit run 1\n");
    assert_eq!(named.version(), None);
}
