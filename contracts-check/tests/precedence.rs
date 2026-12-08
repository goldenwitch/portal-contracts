// SPDX-License-Identifier: BUSL-1.1
//! Precedence between kinds of conversation, and what it asks of a community's session.

use contracts_check::{Contract, Error, Problem, Session, Unfit, notation};

fn check(text: &str) -> Result<Contract, Vec<Error>> {
    notation::compile(text).map(notation::Compiled::into_contract)
}

const CONTRACT: &str = "\
kind ping = a:Ping b:Pong
kind status = b:Status(text 64)
kind upload = a:Begin a:Chunk(bytes)* a:Done
limit ping 4
limit status 2
precede ping upload
precede status ping
";

#[test]
fn precedence_runs_through_chains_of_kinds() {
    let contract = check(CONTRACT).expect("contract");
    assert!(contract.takes_precedence("ping", "upload"));
    assert!(
        contract.takes_precedence("status", "upload"),
        "through ping"
    );
    assert!(!contract.takes_precedence("upload", "ping"));
    assert!(!contract.takes_precedence("ping", "ping"));
    assert_eq!(
        contract
            .kind("ping")
            .expect("ping")
            .precedes()
            .collect::<Vec<_>>(),
        ["upload"]
    );
}

#[test]
fn a_kind_keeps_room_for_each_conversation_above_it() {
    let contract = check(CONTRACT).expect("contract");
    let session = Session {
        stream_window_bytes: 1000,
        session_window_bytes: 10_000,
        ..Session::default()
    };
    assert_eq!(contract.reserve("upload", &session), (4 + 2) * 1000);
    assert_eq!(contract.reserve("ping", &session), 2 * 1000);
    assert_eq!(contract.reserve("status", &session), 0);
    assert_eq!(contract.fits(&session), Ok(()));

    let small = Session {
        session_window_bytes: 6500,
        ..session
    };
    assert_eq!(
        contract.fits(&small),
        Err(vec![Unfit {
            kind: "upload".into(),
            reserve: 6000
        }])
    );
}

#[test]
fn precedence_is_held_as_its_transitive_reduction() {
    let contract = check(CONTRACT).expect("contract");
    let redundant = check(&format!("{CONTRACT}precede status upload\n")).expect("contract");
    assert_eq!(
        redundant, contract,
        "status reaches upload through ping already"
    );
    assert_eq!(
        redundant
            .kind("status")
            .expect("status")
            .precedes()
            .collect::<Vec<_>>(),
        ["ping"]
    );
}

#[test]
fn precedence_is_checked() {
    let problems = |text: &str| -> Vec<Problem> {
        check(text)
            .expect_err("refused")
            .into_iter()
            .map(|error| error.problem)
            .collect()
    };
    let kinds =
        "kind a = x:A y:B\nkind b = x:C y:D\nkind c = x:E\nlimit a 1\nlimit b 1\nlimit c 1\n";
    assert_eq!(
        problems(&format!("{kinds}precede a nothing\n")),
        [Problem::UnknownKind {
            declaration: "precede".into(),
            kind: "nothing".into()
        }]
    );
    assert_eq!(
        problems(&format!("{kinds}precede a b\nprecede a b\n")),
        [Problem::DuplicateDeclaration {
            declaration: "precede".into(),
            kind: "a".into(),
            side: Some("b".into())
        }]
    );
    assert_eq!(
        problems(&format!("{kinds}precede a b\nprecede b c\nprecede c a\n")),
        [Problem::PrecedenceCycle(vec![
            "a".into(),
            "b".into(),
            "c".into()
        ])]
    );
    assert_eq!(
        problems(&format!("{kinds}precede a a\n")),
        [Problem::PrecedenceCycle(vec!["a".into()])]
    );
    assert_eq!(
        problems("kind a = x:A\nkind b = x:B\nprecede a b\n"),
        [Problem::PrecedenceWithoutLimit("a".into())]
    );
    assert!(
        problems("kind precede = x:A\n")
            .iter()
            .any(|p| matches!(p, Problem::Syntax(_)))
    );
}
