// SPDX-License-Identifier: BUSL-1.1
//! Two engines held to one contract, and engines against a peer that breaks it.

use contracts::{
    ConversationId, Engine, Entry, Frame, Position, Refusal, Sent, SessionViolation, Who, WireId,
    check,
};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv) running
running = output running / outcome
output  = rescue:Stdout(bytes) / rescue:Stderr(bytes)
outcome = rescue:Exited(code) / rescue:Failed(reason)
kind note = rescue:Note(text)
cancel run_command desk 64
cancel run_command rescue 64
";

fn engines() -> (Engine, Engine) {
    let contract = check::check(CONTRACT).expect("contract");
    (
        Engine::new(contract.clone(), "desk").expect("desk"),
        Engine::new(contract, "rescue").expect("rescue"),
    )
}

/// Delivers each frame `from` has to send to `to`.
fn deliver(from: &mut Engine, to: &mut Engine) {
    while let Some(frame) = from.transmit() {
        to.receive(frame).expect("no session violation");
    }
}

fn journal(engine: &mut Engine, id: ConversationId) -> Vec<Entry> {
    std::iter::from_fn(|| engine.journal(id)).collect()
}

fn entered(state: &str, by: Who, label: &str, values: &[&[u8]]) -> Entry {
    Entry {
        to: Position::State(state.into()),
        message: Some(Sent {
            by,
            label: label.into(),
            values: values.iter().map(|v| v.to_vec()).collect(),
        }),
    }
}

fn peer(id: ConversationId) -> ConversationId {
    let opener = match id.opener {
        Who::Me => Who::Peer,
        Who::Peer => Who::Me,
    };
    ConversationId {
        opener,
        number: id.number,
    }
}

#[test]
fn a_conversation_runs_to_its_end_on_both_sides() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);

    let theirs = peer(id);
    assert_eq!(rescue.kind_of(theirs), Some("run_command"));
    assert_eq!(rescue.awaiting_me(), [(theirs, "running")]);
    assert!(desk.awaiting_me().is_empty());

    rescue
        .send(theirs, "Stdout", vec![b"a.txt\n".to_vec()])
        .expect("Stdout");
    rescue
        .send(theirs, "Stdout", vec![b"b.txt\n".to_vec()])
        .expect("Stdout");
    rescue
        .send(theirs, "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    deliver(&mut rescue, &mut desk);

    let expected = |me: Who, them: Who| {
        vec![
            entered("running", me, "Run", &[b"ls"]),
            entered("running", them, "Stdout", &[b"a.txt\n"]),
            entered("running", them, "Stdout", &[b"b.txt\n"]),
            entered("end", them, "Exited", &[b"0"]),
        ]
    };
    assert_eq!(journal(&mut desk, id), expected(Who::Me, Who::Peer));
    assert_eq!(journal(&mut rescue, theirs), expected(Who::Peer, Who::Me));
    assert!(!desk.is_open(id));
    assert!(!rescue.is_open(theirs));
    assert!(desk.transmit().is_none() && rescue.transmit().is_none());
}

#[test]
fn a_one_way_conversation_ends_once_sent_and_once_received() {
    let (mut desk, mut rescue) = engines();
    let id = rescue
        .open("note", "Note", vec![b"booted".to_vec()])
        .expect("open");
    assert!(!rescue.is_open(id));
    deliver(&mut rescue, &mut desk);
    assert_eq!(
        journal(&mut desk, peer(id)),
        [entered("end", Who::Peer, "Note", &[b"booted"])]
    );
    assert!(!desk.is_open(peer(id)));
}

#[test]
fn opening_is_refused_where_this_side_does_not_send_first() {
    let (mut desk, mut rescue) = engines();
    assert_eq!(
        rescue.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::NotOpener("run_command".into()))
    );
    assert_eq!(
        desk.open("nothing", "Run", vec![]),
        Err(Refusal::UnknownKind("nothing".into()))
    );
    assert_eq!(
        desk.open("run_command", "Stdout", vec![b"x".to_vec()]),
        Err(Refusal::NotFirst {
            kind: "run_command".into(),
            label: "Stdout".into()
        })
    );
    assert_eq!(
        desk.open("run_command", "Run", vec![]),
        Err(Refusal::NotFirst {
            kind: "run_command".into(),
            label: "Run".into()
        })
    );
    assert!(desk.transmit().is_none(), "a refused open sends nothing");
}

#[test]
fn a_move_this_side_may_not_make_ends_the_conversation_and_the_peer_learns_of_it() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    journal(&mut desk, id);
    journal(&mut rescue, peer(id));

    assert_eq!(
        desk.send(id, "Stdout", vec![b"x".to_vec()]),
        Err(Refusal::Violated(id))
    );
    assert_eq!(
        journal(&mut desk, id),
        [Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None
        }]
    );
    deliver(&mut desk, &mut rescue);
    assert_eq!(
        journal(&mut rescue, peer(id)),
        [Entry {
            to: Position::Violation {
                found_by: Who::Peer
            },
            message: None
        }]
    );
    assert_eq!(
        rescue.send(peer(id), "Exited", vec![b"0".to_vec()]),
        Err(Refusal::Ended(peer(id)))
    );
}

#[test]
fn a_message_from_the_peer_its_position_does_not_allow_ends_the_conversation() {
    let (mut desk, _) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    desk.transmit();
    journal(&mut desk, id);
    let wire = WireId {
        opened_by_sender: false,
        number: id.number,
    };

    // The peer sends the desk's own message, as if it were the desk.
    desk.receive(Frame::Message {
        id: wire,
        opens: None,
        label: "Run".into(),
        values: vec![b"rm".to_vec()],
    })
    .expect("a conversation's violation, not the session's");
    assert_eq!(
        journal(&mut desk, id),
        [Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None
        }]
    );
    assert_eq!(
        desk.transmit(),
        Some(Frame::Violation {
            id: WireId {
                opened_by_sender: true,
                number: id.number
            }
        })
    );
}

#[test]
fn a_message_with_the_wrong_number_of_values_ends_the_conversation() {
    let (mut desk, _) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    desk.transmit();
    journal(&mut desk, id);
    let wire = WireId {
        opened_by_sender: false,
        number: id.number,
    };
    desk.receive(Frame::Message {
        id: wire,
        opens: None,
        label: "Stdout".into(),
        values: vec![],
    })
    .expect("a conversation's violation");
    assert!(!desk.is_open(id));
}

#[test]
fn a_message_that_crosses_a_cancellation_is_dropped() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    journal(&mut desk, id);
    journal(&mut rescue, peer(id));

    // Each acts before hearing from the other.
    desk.cancel(id, b"interrupted".to_vec()).expect("cancel");
    rescue
        .send(peer(id), "Stdout", vec![b"y\n".to_vec()])
        .expect("Stdout");
    deliver(&mut desk, &mut rescue);
    deliver(&mut rescue, &mut desk);

    assert_eq!(
        journal(&mut desk, id),
        [Entry {
            to: Position::Cancelled {
                by: Who::Me,
                reason: b"interrupted".to_vec()
            },
            message: None
        }]
    );
    assert_eq!(
        journal(&mut rescue, peer(id)),
        [
            entered("running", Who::Me, "Stdout", &[b"y\n"]),
            Entry {
                to: Position::Cancelled {
                    by: Who::Peer,
                    reason: b"interrupted".to_vec()
                },
                message: None
            },
        ]
    );
}

#[test]
fn a_cancellation_that_crosses_the_last_message_leaves_the_sides_with_different_ends() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"true".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    journal(&mut desk, id);
    journal(&mut rescue, peer(id));

    desk.cancel(id, b"impatient".to_vec()).expect("cancel");
    rescue
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    deliver(&mut desk, &mut rescue);
    deliver(&mut rescue, &mut desk);

    assert_eq!(
        journal(&mut desk, id),
        [Entry {
            to: Position::Cancelled {
                by: Who::Me,
                reason: b"impatient".to_vec()
            },
            message: None
        }]
    );
    assert_eq!(
        journal(&mut rescue, peer(id)),
        [entered("end", Who::Me, "Exited", &[b"0"])]
    );
}

#[test]
fn both_sides_number_their_own_conversations() {
    let contract =
        check::check("kind ping = a:Ping b:Pong\nkind poke = b:Poke a:Ack\n").expect("contract");
    let (mut a, mut b) = (
        Engine::new(contract.clone(), "a").expect("a"),
        Engine::new(contract, "b").expect("b"),
    );
    let ping = a.open("ping", "Ping", vec![]).expect("ping");
    let poke = b.open("poke", "Poke", vec![]).expect("poke");
    assert_eq!(ping.number, poke.number);
    deliver(&mut a, &mut b);
    deliver(&mut b, &mut a);
    b.send(peer(ping), "Pong", vec![]).expect("Pong");
    a.send(peer(poke), "Ack", vec![]).expect("Ack");
    deliver(&mut a, &mut b);
    deliver(&mut b, &mut a);
    assert!(!a.is_open(ping) && !a.is_open(peer(poke)));
    assert!(!b.is_open(poke) && !b.is_open(peer(ping)));
}

#[test]
fn a_frame_no_conversation_answers_for_ends_the_session() {
    let (mut desk, mut rescue) = engines();
    let open = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    journal(&mut desk, open);

    let unopened = WireId {
        opened_by_sender: true,
        number: 7,
    };
    assert_eq!(
        desk.receive(Frame::Cancel {
            id: unopened,
            reason: vec![]
        }),
        Err(SessionViolation::UnopenedConversation(unopened))
    );
    assert_eq!(
        journal(&mut desk, open),
        [Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None
        }]
    );
    assert_eq!(
        desk.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::SessionOver)
    );
    assert_eq!(
        desk.receive(Frame::Cancel {
            id: unopened,
            reason: vec![]
        }),
        Ok(())
    );
    assert!(desk.is_finished());

    // The peer is told once, and its open conversations end as a violation it did not find.
    assert_eq!(desk.transmit(), Some(Frame::Fatal));
    assert_eq!(desk.transmit(), None);
    rescue.receive(Frame::Fatal).expect("fatal");
    assert_eq!(
        journal(&mut rescue, peer(open)).last(),
        Some(&Entry {
            to: Position::Violation {
                found_by: Who::Peer
            },
            message: None
        })
    );
    assert!(rescue.is_finished());
    assert_eq!(
        rescue.send(peer(open), "Exited", vec![b"0".to_vec()]),
        Err(Refusal::SessionOver)
    );
}

#[test]
fn a_conversation_opened_out_of_turn_ends_the_session() {
    let opening = |number| Frame::Message {
        id: WireId {
            opened_by_sender: true,
            number,
        },
        opens: Some("run_command".into()),
        label: "Run".into(),
        values: vec![b"x".to_vec()],
    };
    let (_, mut rescue) = engines();
    let skipped = WireId {
        opened_by_sender: true,
        number: 1,
    };
    assert_eq!(
        rescue.receive(opening(1)),
        Err(SessionViolation::BadNumber(skipped))
    );

    let (_, mut rescue) = engines();
    rescue.receive(opening(0)).expect("open");
    let unopened = WireId {
        opened_by_sender: true,
        number: 1,
    };
    assert_eq!(
        rescue.receive(Frame::Cancel {
            id: unopened,
            reason: vec![]
        }),
        Err(SessionViolation::UnopenedConversation(unopened))
    );
}

#[test]
fn an_ended_conversation_is_let_go_once_its_journal_is_taken() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    rescue
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    deliver(&mut rescue, &mut desk);
    assert_eq!(desk.kind_of(id), Some("run_command"), "held until taken");
    assert_eq!(journal(&mut desk, id).len(), 2);
    assert_eq!(desk.kind_of(id), None, "let go once taken");
    assert_eq!(desk.cancel(id, vec![]), Err(Refusal::Ended(id)));

    // A frame that crossed the end is still recognized as late, and dropped.
    desk.receive(Frame::Cancel {
        id: WireId {
            opened_by_sender: false,
            number: id.number,
        },
        reason: vec![],
    })
    .expect("a late frame is dropped");
    assert!(desk.journaled().is_empty());
}

#[test]
fn an_engine_holds_a_side_its_contract_names() {
    let contract = check::check(CONTRACT).expect("contract");
    assert!(Engine::new(contract, "viewer").is_err());
    let one_sided = check::check("kind note = a:Note(text)\n").expect("contract");
    assert!(Engine::new(one_sided, "b").is_ok());
}

#[test]
fn opening_frames_are_checked() {
    let opening = |number, kind: &str, label: &str| Frame::Message {
        id: WireId {
            opened_by_sender: true,
            number,
        },
        opens: Some(kind.into()),
        label: label.into(),
        values: vec![b"x".to_vec()],
    };

    let (_, mut rescue) = engines();
    rescue
        .receive(opening(0, "run_command", "Run"))
        .expect("open");
    assert_eq!(
        rescue.receive(opening(0, "run_command", "Run")),
        Err(SessionViolation::BadNumber(WireId {
            opened_by_sender: true,
            number: 0
        }))
    );

    let (_, mut rescue) = engines();
    assert_eq!(
        rescue.receive(opening(0, "nothing", "Run")),
        Err(SessionViolation::UnknownKind("nothing".into()))
    );

    let (mut desk, _) = engines();
    assert_eq!(
        desk.receive(opening(0, "run_command", "Run")),
        Err(SessionViolation::NotOpener("run_command".into()))
    );

    // An opening whose first message is wrong opens the conversation and ends it.
    let (_, mut rescue) = engines();
    rescue
        .receive(opening(0, "run_command", "Stdout"))
        .expect("a conversation's violation");
    let id = ConversationId {
        opener: Who::Peer,
        number: 0,
    };
    assert_eq!(
        journal(&mut rescue, id),
        [Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None
        }]
    );
}

#[test]
fn losing_the_session_ends_each_open_conversation_as_lost() {
    let (mut desk, mut rescue) = engines();
    let running = desk
        .open("run_command", "Run", vec![b"sleep".to_vec()])
        .expect("open");
    let note = rescue
        .open("note", "Note", vec![b"hi".to_vec()])
        .expect("note");
    deliver(&mut desk, &mut rescue);
    deliver(&mut rescue, &mut desk);
    journal(&mut desk, running);
    journal(&mut desk, peer(note));

    desk.lose();
    assert_eq!(
        journal(&mut desk, running),
        [Entry {
            to: Position::Lost,
            message: None
        }]
    );
    assert!(
        journal(&mut desk, peer(note)).is_empty(),
        "an ended conversation is not lost"
    );
    assert_eq!(desk.send(running, "Run", vec![]), Err(Refusal::SessionOver));
}

#[test]
fn a_closed_side_opens_nothing_and_lets_open_conversations_end() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    deliver(&mut desk, &mut rescue);
    desk.close();
    assert_eq!(
        desk.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::Closed)
    );
    rescue
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    deliver(&mut rescue, &mut desk);
    assert!(!desk.is_open(id));
}

#[test]
fn closing_tells_the_peer_and_the_session_finishes_once_both_have_closed() {
    let (mut desk, mut rescue) = engines();
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    desk.close();
    desk.close();
    assert!(matches!(desk.transmit(), Some(Frame::Message { .. })));
    assert_eq!(desk.transmit(), Some(Frame::Close), "told once");
    assert_eq!(desk.transmit(), None);
    rescue
        .receive(Frame::Message {
            id: WireId {
                opened_by_sender: true,
                number: id.number,
            },
            opens: Some("run_command".into()),
            label: "Run".into(),
            values: vec![b"ls".to_vec()],
        })
        .expect("open");
    rescue.receive(Frame::Close).expect("close");

    // The closed side's peer may still open conversations, and the closed side answers them.
    let note = rescue
        .open("note", "Note", vec![b"bye".to_vec()])
        .expect("note");
    rescue.close();
    assert!(!rescue.is_finished(), "desk's conversation is open there");
    rescue
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    deliver(&mut rescue, &mut desk);
    assert!(rescue.is_finished() && desk.is_finished());
    assert!(!desk.is_open(peer(note)));

    // The closed side opening anyway is a violation of the session.
    let (_, mut rescue) = engines();
    rescue.receive(Frame::Close).expect("close");
    let late = WireId {
        opened_by_sender: true,
        number: 0,
    };
    assert_eq!(
        rescue.receive(Frame::Message {
            id: late,
            opens: Some("run_command".into()),
            label: "Run".into(),
            values: vec![b"ls".to_vec()],
        }),
        Err(SessionViolation::OpenedAfterClose(late))
    );
}
