// SPDX-License-Identifier: BUSL-1.1
//! A peer sending as fast as it can does not take a member past what the contract's *Capped*
//! numbers say it can hold.

mod support;

use contracts::{ConversationId, Engine, Frame, Stream, Who};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv 16) running
running = output running / outcome
output  = rescue:Stdout(bytes 100) / rescue:Stderr(bytes 100)
outcome = rescue:Exited(code 4) / rescue:Failed(reason 32)
limit run_command 2
cancel run_command rescue 8
pace run_command rescue 3
kind note = rescue:Note(text 100)
limit note 1
";

fn message(engine: &mut Engine, id: ConversationId, opens: Option<&str>, label: &str, value: u8) {
    for frame in [
        Frame::Message {
            opens: opens.map(Into::into),
            label: label.into(),
            lengths: vec![100],
        },
        Frame::Part(vec![value; 100]),
    ] {
        engine
            .receive(Stream::Conversation(id), frame)
            .expect("no violation of the session");
    }
}

#[test]
fn a_flooding_peer_stays_within_the_bound() {
    let contract = support::compile(CONTRACT).into_contract();
    let bound = contract
        .capped(support::side(&support::compile(CONTRACT), "desk"))
        .expect("capped");
    assert_eq!(bound.largest_message, 100);
    assert_eq!(bound.most_held, 2 * (3 * 100 + 8) + 100);

    let mut desk = Engine::new(contract, support::side(&support::compile(CONTRACT), "desk"));
    let ids: Vec<ConversationId> = (0..2)
        .map(|_| {
            desk.open("run_command", "Run", vec![vec![b'x'; 16]])
                .expect("open")
        })
        .collect();

    // The peer ignores credit: in one conversation it sends ten messages of the largest size,
    // in the other as many as it may and then cancels with the longest reason. It also opens
    // five notes, which end as they open.
    let mut most = 0;
    for _ in 0..10 {
        message(&mut desk, ids[0], None, "Stdout", b'y');
        most = most.max(desk.held());
    }
    for _ in 0..3 {
        message(&mut desk, ids[1], None, "Stderr", b'z');
    }
    desk.receive(
        Stream::Conversation(ids[1]),
        Frame::Cancel {
            reason: vec![b'r'; 8],
        },
    )
    .expect("cancel");
    for number in 0..5 {
        let note = ConversationId {
            opener: Who::Peer,
            number,
        };
        message(&mut desk, note, Some("note"), "Note", b'n');
        most = most.max(desk.held());
    }

    assert!(most <= bound.most_held, "{most} > {}", bound.most_held);
    assert_eq!(
        most,
        3 * 100 + 3 * 100 + 8 + 100,
        "the first ended at its window, and one note is taken in"
    );
    assert!(!desk.is_open(ids[0]) && !desk.is_open(ids[1]));

    // Taking the entries lets them go.
    for id in desk.journaled() {
        while desk.journal(id).is_some() {}
    }
    assert_eq!(desk.held(), 0);
}
