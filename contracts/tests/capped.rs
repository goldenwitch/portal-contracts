// SPDX-License-Identifier: BUSL-1.1
//! A peer sending as fast as it can does not take a member past what the contract's *Capped*
//! numbers say it can hold.

use contracts::{ConversationId, Engine, Frame, WireId, check};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv 16) running
running = output running / outcome
output  = rescue:Stdout(bytes 100) / rescue:Stderr(bytes 100)
outcome = rescue:Exited(code 4) / rescue:Failed(reason 32)
limit run_command 2
cancel run_command rescue 8
pace run_command rescue 3
";

#[test]
fn a_flooding_peer_stays_within_the_bound() {
    let contract = check::check(CONTRACT).expect("contract");
    let bound = contract.capped("desk").expect("capped");
    assert_eq!(bound.largest_message, 100);
    assert_eq!(bound.most_held, 2 * (3 * 100 + 8));

    let mut desk = Engine::new(contract, "desk").expect("desk");
    let ids: Vec<ConversationId> = (0..2)
        .map(|_| {
            desk.open("run_command", "Run", vec![vec![b'x'; 16]])
                .expect("open")
        })
        .collect();
    let wire = |id: ConversationId| WireId {
        opened_by_sender: false,
        number: id.number,
    };

    // The peer ignores credit: in one conversation it sends ten messages of the largest size,
    // in the other as many as it may and then cancels with the longest reason.
    let mut most = 0;
    for _ in 0..10 {
        desk.receive(Frame::Message {
            id: wire(ids[0]),
            opens: None,
            label: "Stdout".into(),
            values: vec![vec![b'y'; 100]],
        })
        .expect("a conversation's matter");
        most = most.max(desk.held());
    }
    for _ in 0..3 {
        desk.receive(Frame::Message {
            id: wire(ids[1]),
            opens: None,
            label: "Stderr".into(),
            values: vec![vec![b'z'; 100]],
        })
        .expect("within credit");
    }
    desk.receive(Frame::Cancel {
        id: wire(ids[1]),
        reason: vec![b'r'; 8],
    })
    .expect("cancel");
    most = most.max(desk.held());

    assert!(most <= bound.most_held, "{most} > {}", bound.most_held);
    assert_eq!(most, 3 * 100 + 3 * 100 + 8, "the first ended at its window");
    assert!(!desk.is_open(ids[0]) && !desk.is_open(ids[1]));

    // Taking the entries lets them go.
    for id in ids {
        while desk.journal(id).is_some() {}
    }
    assert_eq!(desk.held(), 0);
}
