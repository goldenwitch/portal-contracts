// SPDX-License-Identifier: BUSL-1.1
//! A value matches its field when it is one the field's type and size allow, and a reason is
//! text: a side sends only what matches, and treats what does not as a violation.

mod support;

use contracts::{ConversationId, Engine, Entry, Frame, Position, Refusal, Stream, Who};

const CONTRACT: &str = "\
kind probe = a:Ask(n u64, flag bool, name text 8, id exact 4) b:Done
limit probe 1
cancel probe a 16
cancel probe b 16
";

fn engine(side: &str) -> Engine {
    support::engine(CONTRACT, side)
}

/// The peer's first conversation, on this side.
const THEIRS: ConversationId = ConversationId {
    opener: Who::Peer,
    number: 0,
};

/// Values that match `Ask`'s fields.
fn good() -> Vec<Vec<u8>> {
    vec![
        10u64.to_le_bytes().to_vec(),
        vec![1],
        "café".as_bytes().to_vec(),
        vec![0xde, 0xad, 0xbe, 0xef],
    ]
}

/// The peer opens with `Ask`, whose lengths and bytes are given as they are, matching or not.
fn opened_with(b: &mut Engine, lengths: Vec<u64>, bytes: Vec<u8>) {
    b.receive(
        Stream::Conversation(THEIRS),
        Frame::Message {
            opens: Some("probe".into()),
            label: "Ask".into(),
            lengths,
        },
    )
    .expect("an opening of a kind the contract has");
    if !bytes.is_empty() {
        b.receive(Stream::Conversation(THEIRS), Frame::Part(bytes))
            .expect("a part");
    }
}

fn taken(b: &mut Engine) -> Vec<Entry> {
    std::iter::from_fn(|| b.journal(THEIRS)).collect()
}

fn violation() -> Entry {
    Entry {
        to: Position::Violation { found_by: Who::Me },
        message: None,
    }
}

#[test]
fn values_that_match_their_fields_are_received() {
    let mut b = engine("b");
    let values = good();
    opened_with(
        &mut b,
        values.iter().map(|v| v.len() as u64).collect(),
        values.concat(),
    );
    let entries = taken(&mut b);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].message.as_ref().map(|m| m.values.clone()),
        Some(values)
    );
}

#[test]
fn lengths_no_matching_value_has_are_a_violation_as_the_message_arrives() {
    // A u64 of 7 bytes, a bool of 2, text past its size, and an exact of 3: each is found from
    // the lengths alone, before any part arrives.
    for lengths in [
        vec![7, 1, 1, 4],
        vec![8, 2, 1, 4],
        vec![8, 1, 9, 4],
        vec![8, 1, 1, 3],
    ] {
        let mut b = engine("b");
        opened_with(&mut b, lengths.clone(), Vec::new());
        assert_eq!(taken(&mut b), [violation()], "{lengths:?}");
    }
}

#[test]
fn bytes_no_matching_value_has_are_a_violation_once_the_message_is_whole() {
    // A bool of 2, and text that is not UTF-8, of lengths that could match.
    for (flag, name) in [(vec![2], b"ok".to_vec()), (vec![1], vec![0xff, 0xfe])] {
        let mut b = engine("b");
        let values = [10u64.to_le_bytes().to_vec(), flag, name, vec![0, 0, 0, 0]];
        opened_with(
            &mut b,
            values.iter().map(|v| v.len() as u64).collect(),
            values.concat(),
        );
        assert_eq!(taken(&mut b), [violation()]);
    }
}

#[test]
fn text_split_across_parts_is_checked_whole() {
    // A character of two bytes, the first in one part and the second in the next.
    let mut b = engine("b");
    let values = good();
    let all = values.concat();
    let split = 8 + 1 + 4; // within `é`, the fourth character of the name
    opened_with(
        &mut b,
        values.iter().map(|v| v.len() as u64).collect(),
        all[..split].to_vec(),
    );
    b.receive(
        Stream::Conversation(THEIRS),
        Frame::Part(all[split..].to_vec()),
    )
    .expect("a part");
    let entries = taken(&mut b);
    assert_eq!(
        entries[0].message.as_ref().map(|m| m.values.clone()),
        Some(values)
    );
}

#[test]
fn values_that_do_not_match_are_refused_with_nothing_sent() {
    for (n, values) in [
        ("a u64 of 4 bytes", {
            let mut v = good();
            v[0] = vec![0; 4];
            v
        }),
        ("a bool of 2", {
            let mut v = good();
            v[1] = vec![2];
            v
        }),
        ("text past its size", {
            let mut v = good();
            v[2] = b"ninechars".to_vec();
            v
        }),
        ("text that is not UTF-8", {
            let mut v = good();
            v[2] = vec![0xc3];
            v
        }),
        ("an exact of 5", {
            let mut v = good();
            v[3] = vec![0; 5];
            v
        }),
    ] {
        let mut a = engine("a");
        assert!(
            matches!(
                a.open("probe", "Ask", values),
                Err(Refusal::NotFirst { .. })
            ),
            "{n}"
        );
        assert_eq!(a.transmit(), None, "{n}: nothing sent");
    }
    let mut a = engine("a");
    a.open("probe", "Ask", good()).expect("values that match");
}

#[test]
fn a_reason_is_text_within_its_size() {
    let mut a = engine("a");
    let id = a.open("probe", "Ask", good()).expect("open");
    assert_eq!(
        a.cancel(id, vec![0xff]),
        Err(Refusal::ReasonDoesNotMatch(id)),
        "not UTF-8"
    );
    assert_eq!(
        a.cancel(id, vec![b'x'; 17]),
        Err(Refusal::ReasonDoesNotMatch(id)),
        "past its size"
    );
    a.cancel(id, "assez".as_bytes().to_vec())
        .expect("text within its size");

    // A reason from the peer that is not text is a violation.
    let mut b = engine("b");
    let values = good();
    opened_with(
        &mut b,
        values.iter().map(|v| v.len() as u64).collect(),
        values.concat(),
    );
    taken(&mut b);
    b.receive(
        Stream::Conversation(THEIRS),
        Frame::Cancel { reason: vec![0xff] },
    )
    .expect("within the conversation");
    assert_eq!(taken(&mut b), [violation()]);
}
