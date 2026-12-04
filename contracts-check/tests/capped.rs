// SPDX-License-Identifier: BUSL-1.1
//! What a peer can make a side hold, computed from the contract.

use contracts_check::{Capped, Uncapped, check};

const RUN: &str = "\
kind run_command = desk:Run(argv 4096) running
running = output running / outcome
output  = rescue:Stdout(bytes 65536) / rescue:Stderr(bytes 65536)
outcome = rescue:Exited(code 4) / rescue:Failed(reason 256)
limit run_command 8
cancel run_command desk 64
cancel run_command rescue 64
";

#[test]
fn a_paced_loop_is_bounded_by_its_window() {
    let contract = check(&format!("{RUN}pace run_command rescue 16\n")).expect("contract");
    assert_eq!(
        contract.capped("desk"),
        Ok(Capped {
            largest_message: 65536,
            most_conversations: 8,
            most_held: 8 * (16 * 65536 + 64),
        })
    );
    // The rescue side receives one message in each conversation, and perhaps a cancellation.
    assert_eq!(
        contract.capped("rescue"),
        Ok(Capped {
            largest_message: 4096,
            most_conversations: 8,
            most_held: 8 * (4096 + 64),
        })
    );
}

#[test]
fn an_unpaced_loop_of_the_peers_is_not_capped() {
    let contract = check(RUN).expect("contract");
    assert_eq!(
        contract.capped("desk"),
        Err(vec![Uncapped::Unpaced("run_command".into())])
    );
    assert!(
        contract.capped("rescue").is_ok(),
        "the loop is not rescue's peer's"
    );
}

#[test]
fn without_a_loop_the_heaviest_path_bounds_a_conversation() {
    let contract =
        check("kind put = a:Put(data 100) b:Ok(n 4) (a:Commit(x 10) / a:Abort)\nlimit put 2\n")
            .expect("contract");
    assert_eq!(
        contract.capped("b"),
        Ok(Capped {
            largest_message: 100,
            most_conversations: 2,
            most_held: 2 * 110,
        })
    );

    // A loop of this side's own messages leaves the peer's bounded.
    let contract =
        check("kind stream = a:Open(x 5) b:Chunk(d 9)* b:End\nlimit stream 1\n").expect("contract");
    assert_eq!(contract.capped("b").map(|c| c.most_held), Ok(5));
    assert_eq!(
        contract.capped("a"),
        Err(vec![Uncapped::Unpaced("stream".into())])
    );
}

#[test]
fn the_smaller_of_window_and_path_bounds_a_paced_conversation() {
    let contract = check("kind pair = a:One(x 10) a:Two(x 10)\nlimit pair 1\npace pair a 1\n")
        .expect("contract");
    assert_eq!(contract.capped("b").map(|c| c.most_held), Ok(10));
}

#[test]
fn each_reason_a_contract_is_not_capped_is_named() {
    let contract =
        check("kind put = a:Put(name, data 8) b:Ok\nkind note = a:Note(t 1)\n").expect("contract");
    let mut problems = contract.capped("b").expect_err("not capped");
    problems.sort_by_key(|p| format!("{p:?}"));
    assert_eq!(
        problems,
        [
            Uncapped::NoLimit("note".into()),
            Uncapped::NoLimit("put".into()),
            Uncapped::Unsized {
                label: "Put".into(),
                field: "name".into()
            },
        ]
    );
    // a's peer sends only `Ok`, which carries no values, but still in a kind with no limit.
    assert_eq!(
        contract.capped("a"),
        Err(vec![Uncapped::NoLimit("put".into())])
    );
}

#[test]
fn capped_is_for_a_side_the_contract_names() {
    let contract = contracts_check::check("kind ping = a:Ping(n 4) b:Pong(n 4)\nlimit ping 1\n")
        .expect("contract");
    assert_eq!(
        contract.capped("viewer"),
        Err(vec![contracts_check::Uncapped::UnknownSide(
            "viewer".into()
        )])
    );
}

#[test]
fn a_session_adds_what_portal_holds() {
    let contract = contracts_check::check("kind ping = a:Ping(n 4) b:Pong(n 4)\nlimit ping 1\n")
        .expect("contract");
    let session = contracts_check::Session {
        stream_total: 1000,
        session_window_bytes: 1 << 16,
        ..contracts_check::Session::default()
    };
    let capped = contract.capped_in("a", &session).expect("capped");
    assert_eq!(capped.contract.most_held, 4);
    assert_eq!(capped.portal_held, 1 << 16);
    assert_eq!(capped.most_streams, 2000);
}
