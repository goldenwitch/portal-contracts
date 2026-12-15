// SPDX-License-Identifier: BUSL-1.1
//! Precedence between kinds of conversation, the streams limits hold open, and what both ask
//! of a community's session.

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
        Err(vec![Unfit::Precedence {
            kind: "upload".into(),
            reserve: 6000
        }])
    );
}

#[test]
fn a_contract_needs_a_stream_for_each_conversation_its_limits_allow_and_its_control_stream() {
    let contract = check(CONTRACT).expect("contract");
    // 4 pings, 2 statuses and 1 upload, and the control stream.
    assert_eq!(contract.streams(), 8);
    let exact = Session {
        stream_limit: 8,
        ..Session::default()
    };
    assert_eq!(contract.fits(&exact), Ok(()));
    assert_eq!(
        contract.fits(&Session {
            stream_limit: 7,
            ..exact
        }),
        Err(vec![Unfit::Streams {
            streams: 8,
            stream_limit: 7
        }])
    );
}

#[test]
fn a_contract_that_fits_in_neither_way_is_reported_both_ways() {
    let contract = check(CONTRACT).expect("contract");
    let session = Session {
        stream_limit: 2,
        stream_window_bytes: 1000,
        session_window_bytes: 6500,
        ..Session::default()
    };
    let unfit = contract.fits(&session).expect_err("fits in neither way");
    assert_eq!(
        unfit,
        vec![
            Unfit::Precedence {
                kind: "upload".into(),
                reserve: 6000
            },
            Unfit::Streams {
                streams: 8,
                stream_limit: 2
            }
        ]
    );
    assert_eq!(
        unfit[1].to_string(),
        "the kinds' limits and the control stream need 8 streams open at once, past the stream_limit of 2"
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
