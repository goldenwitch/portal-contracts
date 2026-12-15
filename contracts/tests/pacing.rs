// SPDX-License-Identifier: BUSL-1.1
//! Pacing: a side paced by its peer sends within the credit the peer grants.

mod support;

use contracts::{
    ConversationId, Engine, Entry, Frame, Granting, Out, Position, Refusal, Stream, Who,
};
use support::{Link, Side, flip, journal};

/// `rescue`'s output is paced with a window of `window` messages.
fn contract(window: u32) -> String {
    format!(
        "\
kind run_command = desk:Run(argv bytes 65536) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 8) / rescue:Failed(reason bytes 256)
limit run_command 8
pace run_command rescue {window}
cancel run_command desk 64
"
    )
}

/// The desk is side A, and the rescue side B.
fn link(window: u32) -> Link {
    Link::new(&contract(window), "desk", "rescue")
}

fn engine(window: u32, side: &str) -> Engine {
    support::engine(&contract(window), side)
}

/// Opens a conversation at the desk, delivers it, and returns its id on each side. The rescue
/// takes the opening from its journal, so that it reads the credit that follows on the stream.
fn run(link: &mut Link) -> (ConversationId, ConversationId) {
    let id = link
        .a
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    link.flow(Side::A);
    journal(&mut link.b, flip(id));
    (id, flip(id))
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

fn violated(engine: &mut Engine, id: ConversationId) -> bool {
    journal(engine, id).last()
        == Some(&Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None,
        })
}

fn stdout(engine: &mut Engine, id: ConversationId) {
    for frame in [
        Frame::Message {
            opens: None,
            label: "Stdout".into(),
            lengths: vec![1],
        },
        Frame::Part(b"y".to_vec()),
    ] {
        engine
            .receive(Stream::Conversation(id), frame)
            .expect("no violation of the session");
    }
}

#[test]
fn a_paced_side_sends_within_its_window_and_more_as_entries_are_taken() {
    for window in [1, 4] {
        let mut link = link(window);
        let (id, theirs) = run(&mut link);
        assert_eq!(
            link.b.awaiting_me(),
            [(
                theirs,
                support::state(&contract(1), "run_command", "running")
            )]
        );
        assert_eq!(output(&mut link.b, theirs), window as usize);
        assert!(link.b.awaiting_me().is_empty(), "not asked without credit");
        assert!(link.b.is_open(theirs), "running out of credit ends nothing");

        // Delivered but not taken from the journal, the messages earn no credit.
        link.flow(Side::B);
        assert_eq!(link.a.transmit(), None);

        // Taking them grants as many again, in one frame.
        assert_eq!(link.drain(Side::A, id).len(), 1 + window as usize);
        assert_eq!(
            link.a.transmit(),
            Some(Out::Frame(
                Stream::Conversation(id),
                Frame::Credit {
                    total: 2 * u64::from(window)
                }
            ))
        );
        assert_eq!(link.a.transmit(), None);
        link.b
            .receive(
                Stream::Conversation(theirs),
                Frame::Credit {
                    total: 2 * u64::from(window),
                },
            )
            .expect("credit");
        assert_eq!(output(&mut link.b, theirs), window as usize);
    }
}

#[test]
fn a_paced_first_message_needs_no_grant() {
    let mut link = Link::new(
        "kind upload = a:Begin a:Chunk(bytes bytes 1024)* a:Done\nlimit upload 1\npace upload a 1\n",
        "a",
        "b",
    );
    let id = link.a.open("upload", "Begin", vec![]).expect("open");
    assert_eq!(
        link.a.send(id, "Chunk", vec![b"x".to_vec()]),
        Err(Refusal::NoCredit(id))
    );
    link.flow(Side::A);
    journal(&mut link.b, flip(id));
    link.flow(Side::B);
    link.a
        .send(id, "Chunk", vec![b"x".to_vec()])
        .expect("granted");
}

#[test]
fn an_application_that_grants_paces_the_peer_itself() {
    let mut link = link(4);
    link.a
        .set_granting("run_command", Granting::Application)
        .expect("kind");
    let (id, theirs) = run(&mut link);
    assert_eq!(output(&mut link.b, theirs), 4);
    link.flow(Side::B);
    assert_eq!(
        link.a.grant(id, 1),
        Ok(0),
        "nothing taken, nothing to grant"
    );
    link.drain(Side::A, id);
    assert_eq!(link.a.transmit(), None, "taking entries grants nothing");

    // As its work completes, one message at a time, and never past the window.
    assert_eq!(link.a.grant(id, 1), Ok(1));
    link.flow(Side::A);
    assert_eq!(output(&mut link.b, theirs), 1);
    assert_eq!(link.a.grant(id, 100), Ok(3));
    assert_eq!(link.a.grant(id, 1), Ok(0));
    link.flow(Side::A);
    assert_eq!(output(&mut link.b, theirs), 3);

    assert_eq!(link.b.grant(theirs, 1), Err(Refusal::NotPaced(theirs)));
    assert!(link.a.set_granting("nothing", Granting::Library).is_err());
}

#[test]
fn a_peer_that_sends_past_its_credit_ends_the_conversation() {
    let mut desk = engine(2, "desk");
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    stdout(&mut desk, id);
    stdout(&mut desk, id);
    stdout(&mut desk, id);
    assert!(violated(&mut desk, id));
}

#[test]
fn credit_must_grow_within_the_window_and_only_for_a_paced_side() {
    for (total, sent, ok) in [(2, 0, false), (3, 0, false), (3, 1, true), (4, 1, false)] {
        let mut link = link(2);
        let (_, theirs) = run(&mut link);
        for _ in 0..sent {
            link.b
                .send(theirs, "Stdout", vec![b"y".to_vec()])
                .expect("sent");
        }
        link.b
            .receive(Stream::Conversation(theirs), Frame::Credit { total })
            .expect("a conversation's matter");
        assert_eq!(
            !violated(&mut link.b, theirs),
            ok,
            "total {total} after {sent}"
        );
    }

    // The desk is not paced, so credit for it is a violation.
    let mut desk = engine(2, "desk");
    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    desk.receive(Stream::Conversation(id), Frame::Credit { total: 1 })
        .expect("a conversation's matter");
    assert!(violated(&mut desk, id));
}

#[test]
fn credit_is_settled_when_a_conversation_ends() {
    let mut link = link(2);
    let (id, theirs) = run(&mut link);
    output(&mut link.b, theirs);
    link.flow(Side::B);
    let entries = link.drain(Side::A, id);
    assert_eq!(entries.len(), 3);
    link.a.cancel(id, b"enough".to_vec()).expect("cancel");
    journal(&mut link.a, id);
    assert!(matches!(
        link.a.transmit(),
        Some(Out::Frame(_, Frame::Cancel { .. }))
    ));
    assert_eq!(
        link.a.transmit(),
        Some(Out::Finish(id)),
        "no credit after the end"
    );
}

#[test]
fn a_message_that_arrives_after_the_end_is_not_credited() {
    let mut link = link(2);
    let (id, theirs) = run(&mut link);
    assert_eq!(output(&mut link.b, theirs), 2);
    link.flow(Side::B);
    assert_eq!(link.drain(Side::A, id).len(), 3);
    // Taking the two outputs granted two more, which reach the rescue.
    link.flow(Side::A);
    assert_eq!(output(&mut link.b, theirs), 2);

    // The desk cancels before the rescue's outputs reach it; they cross on the wire.
    link.a.cancel(id, b"enough".to_vec()).expect("cancel");
    journal(&mut link.a, id);
    link.flow(Side::B);
    assert_eq!(link.in_flight(Side::A, id), 0, "the desk read them");
    assert!(
        journal(&mut link.a, id).is_empty(),
        "what arrives after the end is dropped"
    );
    assert_eq!(link.a.held(), 0);
    assert!(matches!(
        link.a.transmit(),
        Some(Out::Frame(_, Frame::Cancel { .. }))
    ));
    assert_eq!(
        link.a.transmit(),
        Some(Out::Finish(id)),
        "no credit for a message taken after the end"
    );
    assert_eq!(link.a.transmit(), None);
}

#[test]
fn a_credit_behind_a_message_not_yet_taken_still_reaches_the_paced_side() {
    // Both sides send; `a` is paced with a window of one.
    let mut link = Link::new(
        "\
kind talk = a:Say(x bytes 1) reply
reply = b:Back(x bytes 1) talk / b:Bye
limit talk 1
pace talk a 1
",
        "a",
        "b",
    );
    let id = link
        .a
        .open("talk", "Say", vec![b"1".to_vec()])
        .expect("Say");
    link.flow(Side::A);
    // `b` answers before it takes `Say`, then takes it: its credit follows `Back`.
    link.b
        .send(flip(id), "Back", vec![b"2".to_vec()])
        .expect("Back");
    link.flow(Side::B);
    journal(&mut link.b, flip(id));
    link.run();
    // `a` has `Back` waiting, not taken; the credit behind it lets `a` send its next `Say`.
    assert_eq!(
        link.a.send(id, "Say", vec![b"3".to_vec()]),
        Ok(()),
        "the credit was read past the message waiting to be taken"
    );
}
