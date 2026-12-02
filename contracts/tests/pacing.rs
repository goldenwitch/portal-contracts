// SPDX-License-Identifier: BUSL-1.1
//! Pacing: a side paced by its peer sends within the credit the peer grants.

use contracts::{
    ConversationId, Engine, Entry, Frame, Granting, Position, Refusal, Who, WireId, check,
};

/// `rescue`'s output is paced with a window of `window` messages.
fn engines(window: u32) -> (Engine, Engine) {
    let contract = check::check(&format!(
        "\
kind run_command = desk:Run(argv) running
running = output running / outcome
output  = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome = rescue:Exited(code) / rescue:Failed(reason)
pace run_command rescue {window}
cancel run_command desk 64
"
    ))
    .expect("contract");
    (
        Engine::new(contract.clone(), "desk").expect("desk"),
        Engine::new(contract, "rescue").expect("rescue"),
    )
}

fn deliver(from: &mut Engine, to: &mut Engine) {
    while let Some(frame) = from.transmit() {
        to.receive(frame).expect("no session violation");
    }
}

fn drain(engine: &mut Engine, id: ConversationId) -> Vec<Entry> {
    std::iter::from_fn(|| engine.journal(id)).collect()
}

/// Opens a conversation at the desk, delivers it, and returns its id on each side.
fn run(desk: &mut Engine, rescue: &mut Engine) -> (ConversationId, ConversationId) {
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    deliver(desk, rescue);
    let theirs = ConversationId {
        opener: Who::Peer,
        number: id.number,
    };
    (id, theirs)
}

/// Sends output until the credit runs out, and returns how many were sent.
fn output(rescue: &mut Engine, id: ConversationId) -> usize {
    let mut sent = 0;
    loop {
        match rescue.send(id, "Stdout", vec![b"y".to_vec()]) {
            Ok(()) => sent += 1,
            Err(Refusal::NoCredit(refused)) => {
                assert_eq!(refused, id);
                return sent;
            }
            Err(other) => panic!("{other}"),
        }
    }
}

#[test]
fn a_paced_side_sends_within_its_window_and_more_as_entries_are_taken() {
    for window in [1, 4] {
        let (mut desk, mut rescue) = engines(window);
        let (id, theirs) = run(&mut desk, &mut rescue);
        assert_eq!(rescue.awaiting_me(), [(theirs, "running")]);
        assert_eq!(output(&mut rescue, theirs), window as usize);
        assert!(rescue.awaiting_me().is_empty(), "not asked without credit");
        assert!(rescue.is_open(theirs), "running out of credit ends nothing");

        // Delivered but not taken from the journal, the messages earn no credit.
        deliver(&mut rescue, &mut desk);
        assert_eq!(desk.transmit(), None);

        // Taking them grants as many again, in one frame.
        assert_eq!(drain(&mut desk, id).len(), 1 + window as usize);
        let grant = desk.transmit().expect("a grant");
        assert_eq!(
            grant,
            Frame::Credit {
                id: WireId {
                    opened_by_sender: true,
                    number: id.number
                },
                limit: 2 * u64::from(window)
            }
        );
        assert_eq!(desk.transmit(), None);
        rescue.receive(grant).expect("credit");
        assert_eq!(output(&mut rescue, theirs), window as usize);
    }
}

#[test]
fn a_paced_first_message_needs_no_grant() {
    let contract = check::check("kind upload = a:Begin a:Chunk(bytes)* a:Done\npace upload a 1\n")
        .expect("contract");
    let mut a = Engine::new(contract.clone(), "a").expect("a");
    let mut b = Engine::new(contract, "b").expect("b");
    let id = a.open("upload", "Begin", vec![]).expect("open");
    assert_eq!(
        a.send(id, "Chunk", vec![b"x".to_vec()]),
        Err(Refusal::NoCredit(id))
    );
    deliver(&mut a, &mut b);
    let theirs = ConversationId {
        opener: Who::Peer,
        number: id.number,
    };
    drain(&mut b, theirs);
    deliver(&mut b, &mut a);
    a.send(id, "Chunk", vec![b"x".to_vec()]).expect("granted");
}

#[test]
fn an_application_that_grants_paces_the_peer_itself() {
    let (mut desk, mut rescue) = engines(4);
    desk.set_granting("run_command", Granting::Application)
        .expect("kind");
    let (id, theirs) = run(&mut desk, &mut rescue);
    assert_eq!(output(&mut rescue, theirs), 4);
    deliver(&mut rescue, &mut desk);
    assert_eq!(desk.grant(id, 1), Ok(0), "nothing taken, nothing to grant");
    drain(&mut desk, id);
    assert_eq!(desk.transmit(), None, "taking entries grants nothing");

    // As its work completes, one message at a time, and never past the window.
    assert_eq!(desk.grant(id, 1), Ok(1));
    deliver(&mut desk, &mut rescue);
    assert_eq!(output(&mut rescue, theirs), 1);
    assert_eq!(desk.grant(id, 100), Ok(3));
    assert_eq!(desk.grant(id, 1), Ok(0));
    deliver(&mut desk, &mut rescue);
    assert_eq!(output(&mut rescue, theirs), 3);

    assert_eq!(rescue.grant(theirs, 1), Err(Refusal::NotPaced(theirs)));
    assert!(desk.set_granting("nothing", Granting::Library).is_err());
}

#[test]
fn a_peer_that_sends_past_its_credit_ends_the_conversation() {
    let (mut desk, _) = engines(2);
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    let wire = WireId {
        opened_by_sender: false,
        number: id.number,
    };
    let stdout = || Frame::Message {
        id: wire,
        opens: None,
        label: "Stdout".into(),
        values: vec![b"y".to_vec()],
    };
    desk.receive(stdout()).expect("within");
    desk.receive(stdout()).expect("within");
    desk.receive(stdout()).expect("a conversation's violation");
    assert_eq!(
        drain(&mut desk, id).last(),
        Some(&Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None
        })
    );
}

#[test]
fn credit_must_grow_within_the_window_and_only_for_a_paced_side() {
    let wire = WireId {
        opened_by_sender: true,
        number: 0,
    };
    let credit = |limit| Frame::Credit { id: wire, limit };
    let violated = |engine: &mut Engine, id| {
        drain(engine, id).last()
            == Some(&Entry {
                to: Position::Violation { found_by: Who::Me },
                message: None,
            })
    };
    for (limit, sent, ok) in [(2, 0, false), (3, 0, false), (3, 1, true), (4, 1, false)] {
        let (mut desk, mut rescue) = engines(2);
        let (_, theirs) = run(&mut desk, &mut rescue);
        for _ in 0..sent {
            rescue
                .send(theirs, "Stdout", vec![b"y".to_vec()])
                .expect("sent");
        }
        rescue
            .receive(credit(limit))
            .expect("a conversation's matter");
        assert_eq!(
            !violated(&mut rescue, theirs),
            ok,
            "limit {limit} after {sent}"
        );
    }

    // The desk is not paced, so credit for it is a violation.
    let (mut desk, _) = engines(2);
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    desk.receive(Frame::Credit {
        id: WireId {
            opened_by_sender: false,
            number: id.number,
        },
        limit: 1,
    })
    .expect("a conversation's matter");
    assert!(violated(&mut desk, id));
}

#[test]
fn credit_is_settled_when_a_conversation_ends() {
    let (mut desk, mut rescue) = engines(2);
    let (id, theirs) = run(&mut desk, &mut rescue);
    output(&mut rescue, theirs);
    deliver(&mut rescue, &mut desk);
    let entries = drain(&mut desk, id);
    assert_eq!(entries.len(), 3);
    desk.cancel(id, b"enough".to_vec()).expect("cancel");
    assert!(matches!(desk.transmit(), Some(Frame::Cancel { .. })));
    assert_eq!(desk.transmit(), None, "no credit after the end");
}
