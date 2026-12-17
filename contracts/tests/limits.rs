// SPDX-License-Identifier: BUSL-1.1
//! What a contract says about cancelling, the size of values, and how many conversations are
//! open at once.

mod support;

use contracts::{ConversationId, Engine, Entry, Frame, Position, Refusal, Stream, Who};
use support::{Link, Side, flip as theirs, journal};

const CONTRACT: &str = "\
kind job = a:Start(spec bytes 8) b:Done
kind note = a:Note(text bytes 4)
limit note 8
cancel job a 4
limit job 2
";

fn link() -> Link {
    Link::new(CONTRACT, "a", "b")
}

fn engine(side: &str) -> Engine {
    support::engine(CONTRACT, side)
}

fn violated_by_me(entries: &[Entry]) -> bool {
    entries.last()
        == Some(&Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None,
        })
}

fn peers(number: u64) -> ConversationId {
    ConversationId {
        opener: Who::Peer,
        number,
    }
}

fn start(engine: &mut Engine, number: u64, spec: &[u8]) {
    for frame in [
        Frame::Message {
            opens: Some("job".into()),
            label: "Start".into(),
            lengths: vec![spec.len() as u64],
        },
        Frame::Part(spec.to_vec()),
    ] {
        engine
            .receive(Stream::Conversation(peers(number)), frame)
            .expect("no violation of the session");
    }
}

#[test]
fn only_a_side_the_contract_lets_cancel_may_cancel() {
    let mut link = link();
    let job = link
        .a
        .open("job", "Start", vec![b"x".to_vec()])
        .expect("open");
    link.flow(Side::A);

    // b may not cancel the job: refused, and nothing is sent.
    assert_eq!(
        link.b.cancel(theirs(job), vec![]),
        Err(Refusal::MayNotCancel(theirs(job)))
    );
    assert_eq!(link.b.transmit(), None);
    assert!(link.b.is_open(theirs(job)));

    // a may, within its reason's size, and b learns why.
    assert_eq!(
        link.a.cancel(job, b"too long".to_vec()),
        Err(Refusal::ReasonDoesNotMatch(job))
    );
    link.a.cancel(job, b"stop".to_vec()).expect("cancel");
    link.flow(Side::A);
    assert_eq!(
        link.drain(Side::B, theirs(job)).last(),
        Some(&Entry {
            to: Position::Cancelled {
                by: Who::Peer,
                reason: b"stop".to_vec()
            },
            message: None
        })
    );
}

#[test]
fn a_cancellation_the_contract_does_not_allow_ends_the_conversation_as_a_violation() {
    let mut a = engine("a");
    let job = a.open("job", "Start", vec![b"x".to_vec()]).expect("open");
    while a.transmit().is_some() {}
    a.receive(Stream::Conversation(job), Frame::Cancel { reason: vec![] })
        .expect("a conversation's matter");
    assert!(violated_by_me(&journal(&mut a, job)), "b may not cancel");

    let mut b = engine("b");
    start(&mut b, 0, b"x");
    b.receive(
        Stream::Conversation(peers(0)),
        Frame::Cancel {
            reason: b"far too long".to_vec(),
        },
    )
    .expect("a conversation's matter");
    assert!(
        violated_by_me(&journal(&mut b, peers(0))),
        "reason too long"
    );
}

#[test]
fn values_keep_to_their_sizes() {
    let mut a = engine("a");
    assert_eq!(
        a.open("note", "Note", vec![b"12345".to_vec()]),
        Err(Refusal::OpeningDoesNotMatch {
            kind: "note".into(),
            label: "Note".into()
        })
    );
    a.open("note", "Note", vec![b"1234".to_vec()])
        .expect("matches");

    // A message is judged from its lengths, before its values arrive.
    let mut b = engine("b");
    b.receive(
        Stream::Conversation(peers(0)),
        Frame::Message {
            opens: Some("note".into()),
            label: "Note".into(),
            lengths: vec![5],
        },
    )
    .expect("a conversation's matter");
    assert!(violated_by_me(&journal(&mut b, peers(0))));
}

#[test]
fn a_kind_keeps_to_its_limit_of_open_conversations() {
    let mut link = link();
    let first = link
        .a
        .open("job", "Start", vec![b"1".to_vec()])
        .expect("first");
    let second = link
        .a
        .open("job", "Start", vec![b"2".to_vec()])
        .expect("second");
    assert_eq!(
        link.a.open("job", "Start", vec![b"3".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    link.a
        .open("note", "Note", vec![])
        .expect_err("a note needs its text");
    link.a
        .open("note", "Note", vec![b"n".to_vec()])
        .expect("other kinds are not limited");
    link.run();

    // A conversation the opener ended still counts until its stream is done, which takes the
    // peer's taking what was sent in it.
    link.a.cancel(first, vec![]).expect("cancel");
    journal(&mut link.a, first);
    link.run();
    assert!(!link.done(Side::A, first));
    assert_eq!(
        link.a.open("job", "Start", vec![b"3".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    link.drain(Side::B, theirs(first));
    link.run();
    assert!(link.done(Side::A, first));
    let third = link
        .a
        .open("job", "Start", vec![b"3".to_vec()])
        .expect("third");
    link.run();

    // When the peer ends one, the opener can open another once it has taken the end and the
    // stream is done.
    journal(&mut link.b, theirs(second));
    link.b.send(theirs(second), "Done", vec![]).expect("Done");
    link.run();
    assert_eq!(
        link.a.open("job", "Start", vec![b"4".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    link.drain(Side::A, second);
    link.drain(Side::B, theirs(second));
    link.run();
    link.a
        .open("job", "Start", vec![b"4".to_vec()])
        .expect("fourth");
    link.run();
    assert!(link.violations.is_empty());
    assert!(link.b.is_open(theirs(third)));
}

#[test]
fn an_opening_past_the_limit_waits_until_one_is_taken() {
    let mut b = engine("b");
    start(&mut b, 0, b"x");
    start(&mut b, 1, b"y");
    start(&mut b, 2, b"z");
    assert!(b.is_open(peers(0)) && b.is_open(peers(1)));
    assert!(
        !b.is_open(peers(2)),
        "it waits, unread past its first frame"
    );
    assert!(!b.wants(peers(2)));

    // Once one has ended, its journal is taken, and its stream is done, the waiting one is
    // taken in.
    journal(&mut b, peers(0));
    b.send(peers(0), "Done", vec![]).expect("Done");
    journal(&mut b, peers(0));
    while b.transmit().is_some() {}
    assert!(!b.is_open(peers(2)), "its stream is not yet done");
    b.done(peers(0));
    assert!(b.is_open(peers(2)));
    assert_eq!(
        journal(&mut b, peers(2)),
        [Entry {
            to: Position::State(support::state(CONTRACT, "job", "b:Done")),
            message: Some(contracts::Sent {
                by: Who::Peer,
                label: "Start".into(),
                values: vec![b"z".to_vec()],
            }),
        }]
    );
}

/// Lets go of a job of the peer's that `b` holds: answers it, takes its journal, and is told its
/// stream is done.
fn finish(b: &mut Engine, number: u64) {
    journal(b, peers(number));
    b.send(peers(number), "Done", vec![]).expect("Done");
    journal(b, peers(number));
    while b.transmit().is_some() {}
    b.done(peers(number));
}

/// Gives `b` a job of the peer's as an adapter reads it: its first frame, then its part only
/// once `b` wants it. Returns the part, if it was not read.
fn arrive(b: &mut Engine, number: u64) -> Option<Frame> {
    let mut frames = vec![
        Frame::Message {
            opens: Some("job".into()),
            label: "Start".into(),
            lengths: vec![1],
        },
        Frame::Part(vec![b'0' + number as u8]),
    ];
    let part = frames.pop();
    b.receive(Stream::Conversation(peers(number)), frames.remove(0))
        .expect("no violation of the session");
    if b.wants(peers(number)) {
        b.receive(Stream::Conversation(peers(number)), part.expect("a part"))
            .expect("no violation of the session");
        return None;
    }
    part
}

fn opening_length() -> u64 {
    let mut bytes = Vec::new();
    contracts::wire::encode(
        &Frame::Message {
            opens: None,
            label: "Start".into(),
            lengths: vec![1],
        },
        &mut bytes,
    );
    bytes.len() as u64
}

#[test]
fn openings_that_wait_are_taken_in_the_order_they_arrived() {
    let mut b = engine("b");
    arrive(&mut b, 0);
    arrive(&mut b, 1);
    // Streams 4, 2 and 3 arrive in that order, past the limit of 2.
    let mut parts = std::collections::BTreeMap::new();
    for number in [4, 2, 3] {
        parts.insert(
            number,
            arrive(&mut b, number).expect("not read past its opening"),
        );
    }
    // Each holds its first frame, its opening, and no more.
    assert_eq!(b.held(), 2 + 3 * opening_length());
    for (freed, taken) in [(0, 4), (1, 2), (4, 3)] {
        if freed == 4 {
            b.receive(
                Stream::Conversation(peers(4)),
                parts.remove(&4).expect("4's part"),
            )
            .expect("no violation of the session");
        }
        finish(&mut b, freed);
        assert!(
            b.is_open(peers(taken)),
            "{taken} is taken when {freed} goes"
        );
        for later in [4, 2, 3].into_iter().skip_while(|n| *n != taken).skip(1) {
            assert!(!b.is_open(peers(later)), "{later} still waits");
        }
    }
}

#[test]
fn an_opening_reset_while_it_waits_is_dropped_and_the_next_takes_its_place() {
    let mut b = engine("b");
    arrive(&mut b, 0);
    arrive(&mut b, 1);
    arrive(&mut b, 2).expect("waits");
    let part = arrive(&mut b, 3).expect("waits");
    b.peer_reset(peers(2)).expect("no violation of the session");
    assert!(!b.holds(peers(2)), "nothing is held for it");
    assert_eq!(b.held(), 2 + opening_length());
    finish(&mut b, 0);
    assert!(b.is_open(peers(3)), "the next one takes its place");
    assert!(!b.is_open(peers(2)));
    assert!(journal(&mut b, peers(2)).is_empty(), "it leaves no entry");
    b.receive(Stream::Conversation(peers(3)), part)
        .expect("no violation of the session");
    assert_eq!(journal(&mut b, peers(3)).len(), 1, "with its message");
}

#[test]
fn an_opening_of_another_kind_does_not_wait_behind_those_that_wait() {
    let mut b = engine("b");
    for number in 0..4 {
        start(&mut b, number, b"j");
    }
    assert!(!b.is_open(peers(2)) && !b.is_open(peers(3)));
    for frame in [
        Frame::Message {
            opens: Some("note".into()),
            label: "Note".into(),
            lengths: vec![2],
        },
        Frame::Part(b"hi".to_vec()),
    ] {
        b.receive(Stream::Conversation(peers(4)), frame)
            .expect("no violation of the session");
    }
    assert_eq!(b.kind_of(peers(4)), Some("note"), "a note is taken at once");
    assert_eq!(journal(&mut b, peers(4)).len(), 1);
}

#[test]
fn reading_an_opening_that_waits_past_its_first_frame_is_counted() {
    let mut b = engine("b");
    start(&mut b, 0, b"a");
    start(&mut b, 1, b"b");
    b.receive(
        Stream::Conversation(peers(2)),
        Frame::Message {
            opens: Some("job".into()),
            label: "Start".into(),
            lengths: vec![1],
        },
    )
    .expect("no violation of the session");
    assert!(!b.wants(peers(2)), "its stream is read no further");
    assert_eq!(b.held(), 2 + opening_length());
    // A reader that read on regardless would hold more, and the count shows it.
    b.receive(Stream::Conversation(peers(2)), Frame::Part(b"w".to_vec()))
        .expect("no violation of the session");
    assert!(b.held() > 2 + opening_length());
}

#[test]
fn a_stream_of_the_peers_unreadable_before_its_first_frame_ends_the_session() {
    let mut b = engine("b");
    start(&mut b, 0, b"a");
    assert_eq!(
        b.unreadable(Stream::Conversation(peers(1))),
        Err(contracts::SessionViolation::NotOpened(peers(1)))
    );
    assert!(b.is_finished());
    assert!(violated_by_me(&journal(&mut b, peers(0))));
}

#[test]
fn a_conversation_the_peer_answers_and_resets_counts_until_its_answer_is_taken() {
    let mut a = engine("a");
    let mut ids = Vec::new();
    for _ in 0..2 {
        let id = a.open("job", "Start", vec![b"go".to_vec()]).expect("open");
        while a.transmit().is_some() {}
        journal(&mut a, id);
        // The peer answers, then resets; Portal answers the reset at once, so the stream is
        // done while the answer still waits in the journal.
        a.receive(
            Stream::Conversation(id),
            Frame::Message {
                opens: None,
                label: "Done".into(),
                lengths: vec![],
            },
        )
        .expect("no violation of the session");
        a.peer_reset(id).expect("no violation of the session");
        a.done(id);
        ids.push(id);
    }
    assert_eq!(
        a.open("job", "Start", vec![b"go".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    journal(&mut a, ids[0]);
    while a.transmit().is_some() {}
    a.open("job", "Start", vec![b"go".to_vec()])
        .expect("room, once an answer is taken");
}

#[test]
fn values_that_do_not_fit_are_refused_with_nothing_sent() {
    let mut link = link();
    let id = link
        .a
        .open("job", "Start", vec![b"go".to_vec()])
        .expect("open");
    link.run();
    let theirs = support::flip(id);
    journal(&mut link.b, theirs);
    // `Done` has no fields: a value for it does not match, which is the application's mistake.
    assert_eq!(
        link.b.send(theirs, "Done", vec![b"x".to_vec()]),
        Err(Refusal::ValuesDoNotMatch(theirs))
    );
    assert!(
        link.b.is_open(theirs),
        "nothing was sent, and nothing ended"
    );
    link.b
        .send(theirs, "Done", vec![])
        .expect("the message that fits");
}
