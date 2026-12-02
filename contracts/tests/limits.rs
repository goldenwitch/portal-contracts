// SPDX-License-Identifier: BUSL-1.1
//! What a contract says about cancelling, the size of values, and how many conversations are
//! open at once.

use contracts::{
    ConversationId, Engine, Entry, Frame, Position, Refusal, SessionViolation, Who, WireId, check,
};

const CONTRACT: &str = "\
kind job = a:Start(spec 8) b:Done
kind note = a:Note(text 4)
cancel job a 4
limit job 2
";

fn engines() -> (Engine, Engine) {
    let contract = check::check(CONTRACT).expect("contract");
    (
        Engine::new(contract.clone(), "a").expect("a"),
        Engine::new(contract, "b").expect("b"),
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

fn theirs(id: ConversationId) -> ConversationId {
    ConversationId {
        opener: Who::Peer,
        number: id.number,
    }
}

fn violated_by_me(entries: &[Entry]) -> bool {
    entries.last()
        == Some(&Entry {
            to: Position::Violation { found_by: Who::Me },
            message: None,
        })
}

#[test]
fn only_a_side_the_contract_lets_cancel_may_cancel() {
    let (mut a, mut b) = engines();
    let job = a.open("job", "Start", vec![b"x".to_vec()]).expect("open");
    deliver(&mut a, &mut b);

    // b may not cancel the job: refused, and nothing is sent.
    assert_eq!(
        b.cancel(theirs(job), vec![]),
        Err(Refusal::MayNotCancel(theirs(job)))
    );
    assert_eq!(b.transmit(), None);
    assert!(b.is_open(theirs(job)));

    // a may, within its reason's size, and b learns why.
    assert_eq!(
        a.cancel(job, b"too long".to_vec()),
        Err(Refusal::ReasonTooLong(job))
    );
    a.cancel(job, b"stop".to_vec()).expect("cancel");
    deliver(&mut a, &mut b);
    assert_eq!(
        drain(&mut b, theirs(job)).last(),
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
    let (mut a, mut b) = engines();
    let job = a.open("job", "Start", vec![b"x".to_vec()]).expect("open");
    deliver(&mut a, &mut b);
    let mine = WireId {
        opened_by_sender: false,
        number: job.number,
    };
    a.receive(Frame::Cancel {
        id: mine,
        reason: vec![],
    })
    .expect("a conversation's matter");
    assert!(violated_by_me(&drain(&mut a, job)), "b may not cancel");

    let (mut a, mut b) = engines();
    let job = a.open("job", "Start", vec![b"x".to_vec()]).expect("open");
    deliver(&mut a, &mut b);
    b.receive(Frame::Cancel {
        id: WireId {
            opened_by_sender: true,
            number: job.number,
        },
        reason: b"far too long".to_vec(),
    })
    .expect("a conversation's matter");
    assert!(
        violated_by_me(&drain(&mut b, theirs(job))),
        "reason too long"
    );
}

#[test]
fn values_keep_to_their_sizes() {
    let (mut a, mut b) = engines();
    assert_eq!(
        a.open("note", "Note", vec![b"12345".to_vec()]),
        Err(Refusal::NotFirst {
            kind: "note".into(),
            label: "Note".into()
        })
    );
    a.open("note", "Note", vec![b"1234".to_vec()])
        .expect("fits");
    deliver(&mut a, &mut b);

    let note = WireId {
        opened_by_sender: true,
        number: 1,
    };
    b.receive(Frame::Message {
        id: note,
        opens: Some("note".into()),
        label: "Note".into(),
        values: vec![b"12345".to_vec()],
    })
    .expect("a conversation's matter");
    assert!(violated_by_me(&drain(
        &mut b,
        ConversationId {
            opener: Who::Peer,
            number: 1
        }
    )));
}

#[test]
fn a_kind_keeps_to_its_limit_of_open_conversations() {
    let (mut a, mut b) = engines();
    let first = a.open("job", "Start", vec![b"1".to_vec()]).expect("first");
    a.open("job", "Start", vec![b"2".to_vec()]).expect("second");
    assert_eq!(
        a.open("job", "Start", vec![b"3".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    a.open("note", "Note", vec![])
        .expect_err("a note needs its text");
    a.open("note", "Note", vec![b"n".to_vec()])
        .expect("other kinds are not limited");
    deliver(&mut a, &mut b);

    // Once one ends on the opener's side, it may open another at once: whatever ended it
    // reaches the peer first.
    a.cancel(first, vec![]).expect("cancel");
    a.open("job", "Start", vec![b"3".to_vec()]).expect("third");
    deliver(&mut a, &mut b);

    // And when the peer ends one, the opener learns of it before it can open another.
    let second = ConversationId {
        opener: Who::Peer,
        number: 1,
    };
    b.send(second, "Done", vec![]).expect("Done");
    assert_eq!(
        a.open("job", "Start", vec![b"4".to_vec()]),
        Err(Refusal::AtLimit("job".into()))
    );
    deliver(&mut b, &mut a);
    a.open("job", "Start", vec![b"4".to_vec()]).expect("fourth");
    deliver(&mut a, &mut b);
}

#[test]
fn a_peer_that_opens_past_the_limit_ends_the_session() {
    let (_, mut b) = engines();
    let start = |number| Frame::Message {
        id: WireId {
            opened_by_sender: true,
            number,
        },
        opens: Some("job".into()),
        label: "Start".into(),
        values: vec![b"x".to_vec()],
    };
    b.receive(start(0)).expect("first");
    b.receive(start(1)).expect("second");
    assert_eq!(
        b.receive(start(2)),
        Err(SessionViolation::PastLimit("job".into()))
    );
}
