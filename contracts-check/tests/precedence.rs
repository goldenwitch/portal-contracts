// SPDX-License-Identifier: BUSL-1.1
//! Precedence between kinds of conversation, and what it asks of a community's session.

use contracts_check::{Contract, Error, Session, Unfit, notation};

fn check(text: &str) -> Result<Contract, Vec<Error>> {
    notation::compile(text).map(notation::Compiled::into_contract)
}

const CONTRACT: &str = "\
kind ping = a:Ping b:Pong
kind status = b:Status(text bytes 64)
kind upload = a:Begin a:Chunk(bytes bytes 1024)* a:Done
limit ping 4
limit status 2
limit upload 1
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
fn precedence_fits_where_the_room_kept_and_a_streams_window_fill_the_session_window() {
    let contract = check(CONTRACT).expect("contract");
    // upload keeps (4 + 2) * 1000 bytes; with a stream's window, 7000 is the whole window.
    let exact = Session {
        stream_window_bytes: 1000,
        session_window_bytes: 7000,
        ..Session::default()
    };
    assert_eq!(contract.fits(&exact), Ok(()));
    assert_eq!(
        contract.fits(&Session {
            session_window_bytes: 6999,
            ..exact
        }),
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
