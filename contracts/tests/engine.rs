// SPDX-License-Identifier: BUSL-1.1
//! Two engines held to one contract, and engines against a peer that breaks it.

mod support;

use contracts::{
    ConversationId, Engine, Entry, FRAGMENT, Frame, Out, Position, Refusal, Sent, SessionViolation,
    Stream, Who,
};
use support::{Link, Side, flip as peer, journal};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv bytes 65536) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 8) / rescue:Failed(reason bytes 256)
limit run_command 8
kind note = rescue:Note(text bytes 64)
limit note 8
cancel run_command desk 64
cancel run_command rescue 64
";

/// The desk is side A, and the rescue side B.
fn link() -> Link {
    Link::new(CONTRACT, "desk", "rescue")
}

fn engine(side: &str) -> Engine {
    support::engine(CONTRACT, side)
}

/// The number of a state, by its name in the kind whose message `label` is.
fn number(label: &str, state: &str) -> usize {
    let kind = if label == "Note" {
        "note"
    } else {
        "run_command"
    };
    support::state(CONTRACT, kind, state)
}

fn entered(state: &str, by: Who, label: &str, values: &[&[u8]]) -> Entry {
    Entry {
        to: Position::State(number(label, state)),
        message: Some(Sent {
            by,
            label: label.into(),
            values: values.iter().map(|v| v.to_vec()).collect(),
        }),
    }
}

fn ended(to: Position) -> Entry {
    Entry { to, message: None }
}

fn message(opens: Option<&str>, label: &str, values: &[&[u8]]) -> Vec<Frame> {
    let mut frames = vec![Frame::Message {
        opens: opens.map(Into::into),
        label: label.into(),
        lengths: values.iter().map(|v| v.len() as u64).collect(),
    }];
    let bytes: Vec<u8> = values.concat();
    frames.extend(
        bytes
            .chunks(FRAGMENT)
            .map(|part| Frame::Part(part.to_vec())),
    );
    frames
}

/// Gives an engine a message's frames on a conversation's stream.
fn receive(engine: &mut Engine, id: ConversationId, frames: Vec<Frame>) {
    for frame in frames {
        engine
            .receive(Stream::Conversation(id), frame)
            .expect("no violation of the session");
    }
}

fn outs(engine: &mut Engine) -> Vec<Out> {
    std::iter::from_fn(|| support::next(engine)).collect()
}

#[test]
fn a_conversation_runs_to_its_end_on_both_sides() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);

    let theirs = peer(id);
    assert_eq!(link.b.kind_of(theirs), Some("run_command"));
    assert_eq!(link.b.awaiting_me(), [(theirs, number("Run", "running"))]);
    assert!(link.a.awaiting_me().is_empty());

    for (label, value) in [("Stdout", b"a.txt\n"), ("Stdout", b"b.txt\n")] {
        link.b
            .send(theirs, label, vec![value.to_vec()])
            .expect(label);
    }
    link.b
        .send(theirs, "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    link.flow(Side::B);

    let expected = |me: Who, them: Who| {
        vec![
            entered("running", me, "Run", &[b"ls"]),
            entered("running", them, "Stdout", &[b"a.txt\n"]),
            entered("running", them, "Stdout", &[b"b.txt\n"]),
            entered("end", them, "Exited", &[b"0"]),
        ]
    };
    assert_eq!(link.drain(Side::A, id), expected(Who::Me, Who::Peer));
    assert_eq!(link.drain(Side::B, theirs), expected(Who::Peer, Who::Me));
    assert!(!link.a.is_open(id));
    assert!(!link.b.is_open(theirs));

    // Each side ends its half once its journal is taken, and the stream is done.
    link.run();
    assert!(link.done(Side::A, id));
    assert_eq!(link.a.kind_of(id), None, "let go once done");
    assert_eq!(link.b.kind_of(theirs), None, "let go once taken");
}

#[test]
fn a_side_reads_a_conversation_as_its_journal_is_taken() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    let theirs = peer(id);
    for line in [b"1", b"2", b"3"] {
        link.b
            .send(theirs, "Stdout", vec![line.to_vec()])
            .expect("Stdout");
    }
    link.flow(Side::B);
    assert_eq!(
        link.a.held(),
        1,
        "one message read, the rest left on the stream"
    );
    assert!(!link.a.wants(id));
    assert_eq!(journal(&mut link.a, id).len(), 2);
    assert!(link.a.wants(id));
    link.flow(Side::B);
    assert_eq!(link.a.held(), 1);
}

#[test]
fn a_large_message_travels_in_parts() {
    let mut link = link();
    let big = vec![7u8; 2 * FRAGMENT + 5];
    let id = link
        .a
        .open("run_command", "Run", vec![big.clone()])
        .expect("open");
    let frames = outs(&mut link.a);
    assert_eq!(frames.len(), 4, "a start and three parts");
    assert!(frames.iter().all(|out| matches!(
        out,
        Out::Frame(Stream::Conversation(c), Frame::Message { .. } | Frame::Part(_)) if *c == id
    )));
    for out in frames {
        let Out::Frame(_, frame) = out else {
            unreachable!()
        };
        link.b
            .receive(Stream::Conversation(peer(id)), frame)
            .expect("frame");
    }
    assert_eq!(
        journal(&mut link.b, peer(id)),
        [entered("running", Who::Peer, "Run", &[&big])]
    );
}

#[test]
fn a_one_way_conversation_ends_once_sent_and_once_received() {
    let mut link = link();
    let id = link
        .b
        .open("note", "Note", vec![b"booted".to_vec()])
        .expect("open");
    assert!(!link.b.is_open(id));
    link.flow(Side::B);
    assert_eq!(
        journal(&mut link.a, peer(id)),
        [entered("end", Who::Peer, "Note", &[b"booted"])]
    );
    assert!(!link.a.is_open(peer(id)));
}

#[test]
fn opening_is_refused_where_this_side_does_not_send_first() {
    let mut desk = engine("desk");
    let mut rescue = engine("rescue");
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
    // The right message, without its value.
    assert_eq!(
        desk.open("run_command", "Run", vec![]),
        Err(Refusal::OpeningDoesNotMatch {
            kind: "run_command".into(),
            label: "Run".into()
        })
    );
    assert!(
        support::next(&mut desk).is_none(),
        "a refused open sends nothing"
    );
}

#[test]
fn a_move_this_side_may_not_make_ends_the_conversation_and_the_peer_learns_of_it() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, id);
    journal(&mut link.b, peer(id));

    assert_eq!(
        link.a.send(id, "Stdout", vec![b"x".to_vec()]),
        Err(Refusal::Violated(id))
    );
    assert_eq!(
        journal(&mut link.a, id),
        [ended(Position::Violation { found_by: Who::Me })]
    );
    assert_eq!(support::next(&mut link.a), Some(Out::Reset(id)));
    link.b
        .peer_reset(peer(id))
        .expect("no violation of the session");
    assert_eq!(
        journal(&mut link.b, peer(id)),
        [ended(Position::Violation {
            found_by: Who::Peer
        })]
    );
    assert_eq!(
        link.b.send(peer(id), "Exited", vec![b"0".to_vec()]),
        Err(Refusal::Ended(peer(id)))
    );
}

#[test]
fn a_stream_is_reset_as_soon_as_its_violation_is_found() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    link.a
        .send(id, "Stdout", vec![])
        .expect_err("not the desk's");
    // A reset needs nothing of the peer, so it does not wait for the journal to be taken.
    assert_eq!(support::next(&mut link.a), Some(Out::Reset(id)));
    journal(&mut link.a, id);
    assert_eq!(support::next(&mut link.a), None, "the stream ends once");
}

#[test]
fn a_message_from_the_peer_its_position_does_not_allow_ends_the_conversation() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    outs(&mut desk);
    journal(&mut desk, id);

    // The peer sends the desk's own message, as if it were the desk.
    receive(&mut desk, id, message(None, "Run", &[b"rm"]));
    assert_eq!(
        journal(&mut desk, id),
        [ended(Position::Violation { found_by: Who::Me })]
    );
    assert_eq!(outs(&mut desk), [Out::Reset(id)]);
}

#[test]
fn a_message_with_the_wrong_number_of_values_ends_the_conversation() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    outs(&mut desk);
    receive(&mut desk, id, message(None, "Stdout", &[]));
    assert!(!desk.is_open(id));
}

#[test]
fn parts_must_match_the_lengths_their_message_gave() {
    let lengths = |n| Frame::Message {
        opens: None,
        label: "Stdout".into(),
        lengths: vec![n],
    };
    for frames in [
        vec![lengths(2), Frame::Part(b"abc".to_vec())],
        vec![Frame::Part(b"a".to_vec())],
        vec![lengths(4), Frame::Part(b"ab".to_vec()), lengths(1)],
        vec![Frame::Close { opened: 0 }],
        vec![Frame::Message {
            opens: Some("run_command".into()),
            label: "Stdout".into(),
            lengths: vec![1],
        }],
    ] {
        let mut desk = engine("desk");
        let id = desk
            .open("run_command", "Run", vec![b"ls".to_vec()])
            .expect("open");
        outs(&mut desk);
        receive(&mut desk, id, frames.clone());
        assert_eq!(
            journal(&mut desk, id).last(),
            Some(&ended(Position::Violation { found_by: Who::Me })),
            "{frames:?}"
        );
    }
}

#[test]
fn a_cancellation_after_part_of_a_message_discards_that_part() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.b, peer(id));
    link.b
        .send(peer(id), "Stdout", vec![vec![b'y'; 3 * FRAGMENT]])
        .expect("Stdout");
    // The start and one part are written; then the rescue cancels.
    let start = support::next(&mut link.b).expect("start");
    let part = support::next(&mut link.b).expect("part");
    link.b.cancel(peer(id), b"stop".to_vec()).expect("cancel");
    let rest = outs(&mut link.b);
    assert_eq!(
        rest,
        [Out::Frame(
            Stream::Conversation(peer(id)),
            Frame::Cancel {
                reason: b"stop".to_vec()
            }
        )],
        "the parts not yet written are dropped"
    );
    for out in [start, part].into_iter().chain(rest) {
        let Out::Frame(_, frame) = out else {
            unreachable!()
        };
        link.a
            .receive(Stream::Conversation(id), frame)
            .expect("frame");
    }
    assert_eq!(
        journal(&mut link.a, id),
        [
            entered("running", Who::Me, "Run", &[b"yes"]),
            ended(Position::Cancelled {
                by: Who::Peer,
                reason: b"stop".to_vec()
            }),
        ]
    );
    assert_eq!(link.a.held(), 0);
}

#[test]
fn cancelling_before_the_opening_is_written_still_sends_the_opening() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![vec![1; FRAGMENT + 1]])
        .expect("open");
    desk.cancel(id, b"never mind".to_vec()).expect("cancel");
    let frames: Vec<Frame> = outs(&mut desk)
        .into_iter()
        .filter_map(|out| match out {
            Out::Frame(_, frame) => Some(frame),
            _ => None,
        })
        .collect();
    assert!(matches!(
        frames.as_slice(),
        [Frame::Message { opens: Some(_), .. }, Frame::Cancel { .. }]
    ));
    let mut rescue = engine("rescue");
    receive(&mut rescue, peer(id), frames);
    assert_eq!(
        journal(&mut rescue, peer(id)),
        [ended(Position::Cancelled {
            by: Who::Peer,
            reason: b"never mind".to_vec()
        })]
    );
}

#[test]
fn a_message_that_crosses_a_cancellation_is_dropped() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, id);
    journal(&mut link.b, peer(id));

    // Each acts before hearing from the other.
    link.a.cancel(id, b"interrupted".to_vec()).expect("cancel");
    link.b
        .send(peer(id), "Stdout", vec![b"y\n".to_vec()])
        .expect("Stdout");
    link.run();

    assert_eq!(
        journal(&mut link.a, id),
        [ended(Position::Cancelled {
            by: Who::Me,
            reason: b"interrupted".to_vec()
        })]
    );
    assert_eq!(
        link.drain(Side::B, peer(id)),
        [
            entered("running", Who::Me, "Stdout", &[b"y\n"]),
            ended(Position::Cancelled {
                by: Who::Peer,
                reason: b"interrupted".to_vec()
            }),
        ]
    );
}

#[test]
fn a_cancellation_that_crosses_the_last_message_leaves_the_sides_with_different_ends() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"true".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, id);
    journal(&mut link.b, peer(id));

    link.a.cancel(id, b"impatient".to_vec()).expect("cancel");
    link.b
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    link.run();

    assert_eq!(
        journal(&mut link.a, id),
        [ended(Position::Cancelled {
            by: Who::Me,
            reason: b"impatient".to_vec()
        })]
    );
    assert_eq!(
        journal(&mut link.b, peer(id)),
        [entered("end", Who::Me, "Exited", &[b"0"])]
    );
    link.run();
    assert!(link.done(Side::A, id));
}

#[test]
fn both_sides_number_their_own_conversations() {
    let mut link = Link::new(
        "kind ping = a:Ping b:Pong\nkind poke = b:Poke a:Ack\nlimit ping 4\nlimit poke 4\n",
        "a",
        "b",
    );
    let ping = link.a.open("ping", "Ping", vec![]).expect("ping");
    let poke = link.b.open("poke", "Poke", vec![]).expect("poke");
    assert_eq!(ping.number, poke.number);
    link.run();
    link.b.send(peer(ping), "Pong", vec![]).expect("Pong");
    link.a.send(peer(poke), "Ack", vec![]).expect("Ack");
    link.run();
    assert!(!link.a.is_open(ping) && !link.a.is_open(peer(poke)));
    assert!(!link.b.is_open(poke) && !link.b.is_open(peer(ping)));
}

#[test]
fn a_frame_no_conversation_answers_for_ends_the_session() {
    let mut link = link();
    let open = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, open);

    // The rescue's control stream carries a conversation's frame.
    assert_eq!(
        link.a.receive(Stream::Control, Frame::Credit { total: 1 }),
        Err(SessionViolation::ConversationFrameOnControl)
    );
    assert_eq!(
        journal(&mut link.a, open),
        [ended(Position::Violation { found_by: Who::Me })]
    );
    assert_eq!(
        link.a.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::SessionOver)
    );
    assert_eq!(
        link.a.receive(Stream::Control, Frame::Credit { total: 1 }),
        Ok(())
    );
    assert!(link.a.is_finished());

    // The peer is told once, and the session is closed, which resets each stream.
    assert_eq!(
        outs(&mut link.a),
        [Out::Frame(Stream::Control, Frame::Fatal), Out::CloseSession]
    );
    link.b
        .receive(Stream::Control, Frame::Fatal)
        .expect("fatal");
    assert_eq!(
        journal(&mut link.b, peer(open)).last(),
        Some(&ended(Position::Violation {
            found_by: Who::Peer
        }))
    );
    assert!(link.b.is_finished());
    assert_eq!(
        link.b.send(peer(open), "Exited", vec![b"0".to_vec()]),
        Err(Refusal::SessionOver)
    );
    assert_eq!(outs(&mut link.b), [Out::CloseSession]);
}

#[test]
fn an_unreadable_stream_ends_its_conversation_or_the_session() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    outs(&mut desk);
    desk.unreadable(Stream::Conversation(id))
        .expect("a conversation's");
    assert!(!desk.is_open(id));
    assert_eq!(
        desk.unreadable(Stream::Control),
        Err(SessionViolation::UnreadableControl)
    );
    assert!(desk.is_finished());
}

#[test]
fn a_stream_of_the_peer_that_does_not_open_a_conversation_ends_the_session() {
    let mut rescue = engine("rescue");
    let id = ConversationId {
        opener: Who::Peer,
        number: 0,
    };
    assert_eq!(
        rescue.receive(Stream::Conversation(id), Frame::Cancel { reason: vec![] }),
        Err(SessionViolation::NotOpened(id))
    );
}

#[test]
fn an_ended_conversation_is_let_go_once_its_journal_is_taken() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    link.b
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    link.flow(Side::B);
    assert_eq!(
        link.b.kind_of(peer(id)),
        Some("run_command"),
        "held until taken"
    );
    assert_eq!(link.drain(Side::A, id).len(), 2);
    assert_eq!(link.drain(Side::B, peer(id)).len(), 2);
    link.run();
    assert_eq!(link.a.kind_of(id), None);
    assert_eq!(link.b.kind_of(peer(id)), None);
    assert_eq!(link.a.cancel(id, vec![]), Err(Refusal::Ended(id)));
    assert_eq!(
        link.b.cancel(peer(id), vec![]),
        Err(Refusal::Ended(peer(id)))
    );
    assert!(link.a.journaled().is_empty());
}

#[test]
fn a_peer_that_ends_its_half_early_ends_the_conversation() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    link.a.peer_ended(id).expect("no violation of the session");
    assert_eq!(
        journal(&mut link.a, id).last(),
        Some(&ended(Position::Violation { found_by: Who::Me }))
    );
}

#[test]
fn opening_frames_are_checked() {
    let id = |number| ConversationId {
        opener: Who::Peer,
        number,
    };
    let opening = |kind: &str, label: &str| Frame::Message {
        opens: Some(kind.into()),
        label: label.into(),
        lengths: vec![1],
    };

    let mut rescue = engine("rescue");
    assert_eq!(
        rescue.receive(Stream::Conversation(id(0)), opening("nothing", "Run")),
        Err(SessionViolation::UnknownKind("nothing".into()))
    );

    let mut desk = engine("desk");
    assert_eq!(
        desk.receive(Stream::Conversation(id(0)), opening("run_command", "Run")),
        Err(SessionViolation::NotOpener("run_command".into()))
    );

    // An opening whose first message is wrong opens the conversation and ends it.
    let mut rescue = engine("rescue");
    rescue
        .receive(
            Stream::Conversation(id(0)),
            opening("run_command", "Stdout"),
        )
        .expect("a conversation's violation");
    assert_eq!(
        journal(&mut rescue, id(0)),
        [ended(Position::Violation { found_by: Who::Me })]
    );

    // Streams of the peer's can arrive out of order.
    let mut rescue = engine("rescue");
    for number in [1, 0] {
        receive(
            &mut rescue,
            id(number),
            message(Some("run_command"), "Run", &[b"x"]),
        );
        assert!(rescue.is_open(id(number)));
    }
}

#[test]
fn losing_the_session_ends_each_open_conversation_as_lost() {
    let mut link = link();
    let running = link
        .a
        .open("run_command", "Run", vec![b"sleep".to_vec()])
        .expect("open");
    let note = link
        .b
        .open("note", "Note", vec![b"hi".to_vec()])
        .expect("note");
    link.run();
    journal(&mut link.a, running);
    journal(&mut link.a, peer(note));
    link.b
        .send(peer(running), "Stdout", vec![b"z".to_vec()])
        .expect("Stdout");
    link.b
        .send(peer(running), "Stdout", vec![b"z".to_vec()])
        .expect("Stdout");
    link.flow(Side::B);

    // Before it loses the session, a side takes the whole messages that reached it.
    link.lose();
    assert_eq!(
        journal(&mut link.a, running),
        [
            entered("running", Who::Peer, "Stdout", &[b"z"]),
            entered("running", Who::Peer, "Stdout", &[b"z"]),
            ended(Position::Lost),
        ]
    );
    assert!(
        journal(&mut link.a, peer(note)).is_empty(),
        "an ended conversation is not lost"
    );
    assert_eq!(
        link.a.send(running, "Run", vec![]),
        Err(Refusal::SessionOver)
    );
    assert_eq!(support::next(&mut link.a), None);
}

#[test]
fn a_closed_side_opens_nothing_and_lets_open_conversations_end() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    link.a.close();
    assert_eq!(
        link.a.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::Closed)
    );
    link.b
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    link.flow(Side::B);
    link.drain(Side::A, id);
    assert!(!link.a.is_open(id));
}

#[test]
fn closing_tells_the_peer_and_the_session_closes_once_both_have_closed() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.a.close();
    link.a.close();
    link.flow(Side::A);

    // The closed side's peer may still open conversations, and the closed side answers them.
    let note = link
        .b
        .open("note", "Note", vec![b"bye".to_vec()])
        .expect("note");
    link.b.close();
    assert!(!link.b.is_finished(), "desk's conversation is open there");
    link.b
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    link.run();
    assert!(link.closed.is_empty(), "the journals are not yet taken");
    link.drain(Side::A, id);
    link.drain(Side::A, peer(note));
    link.drain(Side::B, peer(id));
    link.drain(Side::B, note);
    link.run();
    assert!(link.b.is_finished() && link.a.is_finished());
    assert_eq!(link.closed.len(), 2, "each side closes the session once");
    assert!(link.violations.is_empty());
}

#[test]
fn opening_after_closing_is_a_violation_of_the_session() {
    let mut rescue = engine("rescue");
    rescue
        .receive(Stream::Control, Frame::Close { opened: 1 })
        .expect("close");
    receive(
        &mut rescue,
        ConversationId {
            opener: Who::Peer,
            number: 0,
        },
        message(Some("run_command"), "Run", &[b"ls"]),
    );
    let late = ConversationId {
        opener: Who::Peer,
        number: 1,
    };
    assert_eq!(
        rescue.receive(
            Stream::Conversation(late),
            Frame::Message {
                opens: Some("run_command".into()),
                label: "Run".into(),
                lengths: vec![2],
            }
        ),
        Err(SessionViolation::OpenedAfterClose(late))
    );
}

#[test]
fn a_violation_before_the_opening_is_written_resets_its_stream_and_the_peer_counts_it() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    // Not desk's turn to send: the conversation ends before any of its frames is written.
    assert_eq!(
        desk.send(id, "Run", vec![b"ls".to_vec()]),
        Err(Refusal::Violated(id))
    );
    desk.close();
    // The stream is opened and reset, with no frame on it, so the close counts what the peer
    // will see.
    assert_eq!(
        outs(&mut desk),
        [
            Out::Frame(Stream::Control, Frame::Close { opened: 1 }),
            Out::Reset(id),
        ]
    );

    // The peer sees a stream reset before its first frame: it has arrived, with no entry.
    let mut rescue = engine("rescue");
    rescue
        .receive(Stream::Control, Frame::Close { opened: 1 })
        .expect("a close");
    rescue.peer_reset(peer(id)).expect("not past the close");
    assert!(rescue.journaled().is_empty());
    rescue.close();
    while support::next(&mut rescue).is_some() {}
    assert!(
        rescue.is_finished(),
        "the stream the close counts has arrived"
    );
}

#[test]
fn a_second_close_is_a_violation_of_the_session() {
    let mut rescue = engine("rescue");
    rescue
        .receive(Stream::Control, Frame::Close { opened: 0 })
        .expect("a close");
    assert_eq!(
        rescue.receive(Stream::Control, Frame::Close { opened: 0 }),
        Err(SessionViolation::SecondClose)
    );
    assert!(rescue.is_finished());
}

#[test]
fn losing_the_session_lets_go_of_a_message_still_arriving() {
    let mut desk = engine("desk");
    let id = desk
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    while support::next(&mut desk).is_some() {}
    desk.receive(
        Stream::Conversation(id),
        Frame::Message {
            opens: None,
            label: "Stdout".into(),
            lengths: vec![100],
        },
    )
    .expect("a message begins");
    desk.receive(Stream::Conversation(id), Frame::Part(vec![0; 50]))
        .expect("half of it");
    assert_eq!(desk.held(), 50);
    desk.lose();
    assert_eq!(desk.held(), 0);
}

#[test]
fn a_cancellation_from_the_peer_drops_what_was_not_yet_written() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, id);
    journal(&mut link.b, peer(id));

    link.b
        .send(peer(id), "Stdout", vec![b"y\n".to_vec()])
        .expect("Stdout");
    link.b
        .receive(
            Stream::Conversation(peer(id)),
            Frame::Cancel {
                reason: b"enough".to_vec(),
            },
        )
        .expect("a cancel");
    journal(&mut link.b, peer(id));
    let written = outs(&mut link.b);
    assert!(
        !written
            .iter()
            .any(|out| matches!(out, Out::Frame(_, Frame::Message { .. } | Frame::Part(_)))),
        "{written:?}"
    );
}

#[test]
fn a_control_stream_that_ends_before_its_close_is_a_violation_of_the_session() {
    let mut rescue = engine("rescue");
    assert_eq!(
        rescue.control_ended(),
        Err(SessionViolation::ControlEndedBeforeClose)
    );
    assert!(rescue.is_finished());

    let mut rescue = engine("rescue");
    rescue
        .receive(Stream::Control, Frame::Close { opened: 0 })
        .expect("a close");
    assert_eq!(rescue.control_ended(), Ok(()));
}

#[test]
fn opening_past_the_streams_a_session_allows_is_refused() {
    let mut desk = engine("desk");
    desk.set_session(&contracts::check::Session {
        stream_total: 2,
        ..contracts::check::Session::default()
    });
    desk.open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("the one stream left after the control stream");
    assert_eq!(
        desk.open("run_command", "Run", vec![b"ls".to_vec()]),
        Err(Refusal::OutOfStreams)
    );
}

#[test]
fn each_side_learns_that_a_conversation_settled_once_the_other_took_its_end() {
    let mut link = link();
    link.a.learn_settled("run_command").expect("a kind");
    link.b.learn_settled("run_command").expect("a kind");
    let id = link
        .a
        .open("run_command", "Run", vec![b"reboot".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.b, peer(id));
    link.b
        .send(peer(id), "Exited", vec![b"0".to_vec()])
        .expect("Exited");
    journal(&mut link.b, peer(id));
    link.run();
    assert_eq!(link.b.settled(), None, "the desk has not taken the end");

    journal(&mut link.a, id);
    link.run();
    assert_eq!(link.b.settled(), Some(peer(id)));
    assert_eq!(link.a.settled(), Some(id));
    assert_eq!(link.b.settled(), None);
    assert_eq!(link.b.kind_of(peer(id)), None, "let go once learned");
}

#[test]
fn a_reset_conversation_does_not_settle() {
    let mut link = link();
    link.a.learn_settled("run_command").expect("a kind");
    link.b.learn_settled("run_command").expect("a kind");
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.a, id);
    // A message the desk may not send resets the stream.
    let _ = link.a.send(id, "Run", vec![b"ls".to_vec()]);
    journal(&mut link.a, id);
    link.run();
    journal(&mut link.b, peer(id));
    link.run();
    assert_eq!(link.a.settled(), None);
    assert_eq!(link.b.settled(), None);
    assert_eq!(link.a.kind_of(id), None);
    assert_eq!(link.b.kind_of(peer(id)), None);
}

#[test]
fn a_conversation_let_go_is_read_no_further() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.run();
    link.b
        .send(peer(id), "Exited", vec![vec![0]])
        .expect("Exited");
    link.flow(Side::B);
    journal(&mut link.a, id);
    assert!(!link.a.is_open(id), "ended at the desk");
    // Taken whole and ended, the desk lets it go: its half of the stream ends, and the
    // rescue's has not, so the engine still holds the conversation, but reads none of it.
    link.flow(Side::A);
    assert!(
        !link.a.wants(id),
        "a conversation let go is read no further"
    );
}

#[test]
fn a_conversation_ended_here_reads_on_to_discard_what_still_arrives() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.run();
    for line in [b"1", b"2"] {
        link.b
            .send(peer(id), "Stdout", vec![line.to_vec()])
            .expect("Stdout");
    }
    link.flow(Side::B);
    assert!(
        !link.a.wants(id),
        "a message of the rescue's waits in the journal"
    );
    // The desk cancels with that message still untaken: what the stream still holds is read,
    // to be discarded, so the stream does not stall behind it.
    link.a.cancel(id, b"enough".to_vec()).expect("cancel");
    assert!(
        link.a.wants(id),
        "an ended conversation reads on, to discard"
    );
}

#[test]
fn what_is_given_in_turn_waits_until_the_last_was_written() {
    let mut link = link();
    let id = link
        .a
        .open("run_command", "Run", vec![b"ls".to_vec()])
        .expect("open");
    link.run();
    let id = peer(id);
    for line in [b"1", b"2", b"3"] {
        link.b
            .send(id, "Stdout", vec![line.to_vec()])
            .expect("Stdout");
    }
    let first = message(None, "Stdout", &[b"1"]);
    let given = link.b.transmit();
    assert_eq!(
        given,
        Some(Out::Frame(Stream::Conversation(id), first[0].clone()))
    );
    assert_eq!(link.b.transmit(), None, "the first is being written");
    // Another can be written with it, and what is left can still be dropped.
    assert_eq!(link.b.transmit_with_it(id), Some(first[1].clone()));
    assert!(link.b.has_unwritten(id));
    link.b.written(id);
    assert_eq!(
        link.b.transmit_with_it(id),
        None,
        "nothing is being written"
    );
    link.b.abandon(id).expect("abandon");
    assert_eq!(link.b.transmit(), Some(Out::Reset(id)));
    assert_eq!(link.b.transmit(), None);
    assert!(!link.b.has_unwritten(id));
}

/// Its stream's reader waits to be told.
#[test]
fn an_opening_that_waits_and_goes_away_is_said_to_have_changed() {
    let contract = support::compile("kind k = a:A x\nx = b:B\nlimit k 1\n");
    let (side, contract) = (support::side(&contract, "b"), contract.into_contract());
    let theirs = |number| ConversationId {
        opener: Who::Peer,
        number,
    };
    for goes in [0, 1, 2] {
        let mut engine = Engine::new(contract.clone(), side);
        for number in 0..2 {
            let opening = message(Some("k"), "A", &[]).remove(0);
            engine
                .receive(Stream::Conversation(theirs(number)), opening)
                .expect("an opening");
        }
        assert!(
            !engine.is_open(theirs(1)) && engine.holds(theirs(1)),
            "it waits"
        );
        engine.take_changed();
        match goes {
            0 => engine.peer_reset(theirs(1)).expect("a reset"),
            1 => engine
                .unreadable(Stream::Conversation(theirs(1)))
                .expect("its stream's"),
            _ => engine.lose(),
        }
        assert!(!engine.holds(theirs(1)));
        assert!(engine.take_changed().contains(&theirs(1)), "{goes}");
    }
}

/// A conversation's number is its stream's, so the stream of one that was given up is made in its
/// turn.
#[test]
fn a_conversation_given_up_before_it_is_written_waits_for_those_before_it() {
    let text = "kind ask = a:Ask answer\nanswer = b:Answer\nlimit ask 2\n";
    let mut a = support::engine(text, "a");
    let [one, two] = [(); 2].map(|()| a.open("ask", "Ask", vec![]).expect("open"));
    a.abandon(two).expect("open");
    let first = a.transmit();
    assert!(
        matches!(first, Some(Out::Frame(Stream::Conversation(id), _)) if id == one),
        "{first:?}"
    );
    assert_eq!(a.transmit(), Some(Out::Reset(two)));
}

#[test]
fn a_conversation_let_go_has_its_last_frame_to_write_until_it_is_written() {
    let mut a = support::engine("kind note = a:Note\nlimit note 1\n", "a");
    let id = a.open("note", "Note", vec![]).expect("open");
    journal(&mut a, id);
    assert!(matches!(a.transmit(), Some(Out::Frame(..))));
    assert_eq!(a.transmit(), Some(Out::Finish(id)));
    assert!(a.has_unwritten(id));
    a.written(id);
    assert!(!a.has_unwritten(id));
}
