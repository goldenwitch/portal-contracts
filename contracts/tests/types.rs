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
                Err(Refusal::OpeningDoesNotMatch { .. })
            ),
            "{n}"
        );
        assert_eq!(support::next(&mut a), None, "{n}: nothing sent");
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

/// A conversation whose second message is typed: a opens it, and b says a word and a number.
const SAY: &str = "\
kind say = a:Go b:Say(word text 4, n u64) a:Ok
limit say 1
";

#[test]
fn a_later_message_is_held_to_its_fields_when_sent() {
    let mut link = support::Link::new(SAY, "a", "b");
    let id = link.a.open("say", "Go", vec![]).expect("open");
    link.run();
    let theirs = support::flip(id);
    support::journal(&mut link.b, theirs);
    let b = &mut link.b;
    let n = 1u64.to_le_bytes().to_vec();
    for word in [
        vec![0xff],
        "abcde".as_bytes().to_vec(),
        "ab\u{20ac}".as_bytes().to_vec(),
    ] {
        assert_eq!(
            b.send(theirs, "Say", vec![word.clone(), n.clone()]),
            Err(Refusal::ValuesDoNotMatch(theirs)),
            "{word:?}"
        );
    }
    assert_eq!(
        b.send(theirs, "Say", vec![b"ab".to_vec(), vec![0; 7]]),
        Err(Refusal::ValuesDoNotMatch(theirs)),
        "a short u64"
    );
    // Text of exactly its size, a character of three bytes at its end.
    b.send(theirs, "Say", vec!["a\u{20ac}".as_bytes().to_vec(), n])
        .expect("text of four bytes");
}

/// Opens a `say` on side a, and has the peer's `Say` arrive with these lengths and bytes.
fn said(lengths: Vec<u64>, bytes: Vec<u8>) -> Vec<Entry> {
    let mut a = support::engine(SAY, "a");
    let id = a.open("say", "Go", vec![]).expect("open");
    while support::next(&mut a).is_some() {}
    a.receive(
        Stream::Conversation(id),
        Frame::Message {
            opens: None,
            label: "Say".into(),
            lengths,
        },
    )
    .expect("a message on an open conversation");
    if !bytes.is_empty() {
        a.receive(Stream::Conversation(id), Frame::Part(bytes))
            .expect("a part");
    }
    std::iter::from_fn(|| a.journal(id)).collect()
}

#[test]
fn a_later_message_of_the_peers_that_does_not_match_is_a_violation() {
    let n = 1u64.to_le_bytes();
    // By its lengths, as it arrives.
    assert_eq!(said(vec![5, 8], Vec::new()).last(), Some(&violation()));
    assert_eq!(said(vec![2, 7], Vec::new()).last(), Some(&violation()));
    // By its bytes, once it is whole.
    let bad = [&[0xff, 0xfe][..], &n].concat();
    assert_eq!(said(vec![2, 8], bad).last(), Some(&violation()));
    // An empty word matches.
    let entries = said(vec![0, 8], n.to_vec());
    let last = entries.last().expect("entries");
    assert_eq!(
        last.message.as_ref().map(|m| m.values.clone()),
        Some(vec![vec![], n.to_vec()])
    );
}

#[test]
fn a_reason_of_exactly_its_size_is_allowed_and_one_a_character_takes_past_it_is_not() {
    let mut a = engine("a");
    let id = a.open("probe", "Ask", good()).expect("open");
    let past = format!("{}\u{e9}", "x".repeat(15));
    assert_eq!(past.len(), 17);
    assert_eq!(
        a.cancel(id, past.into_bytes()),
        Err(Refusal::ReasonDoesNotMatch(id))
    );
    a.cancel(id, "x".repeat(16).into_bytes())
        .expect("a reason of sixteen bytes");
}

#[test]
fn an_opening_that_waits_for_room_is_held_to_its_fields_once_taken_in() {
    let mut b = engine("b");
    let values = good();
    let lengths: Vec<u64> = values.iter().map(|v| v.len() as u64).collect();
    // The first fills the kind's limit of one; the second waits, with a bool of 2.
    opened_with(&mut b, lengths.clone(), values.concat());
    let second = ConversationId {
        opener: Who::Peer,
        number: 1,
    };
    let mut bad = values.clone();
    bad[1] = vec![2];
    for frame in [
        Frame::Message {
            opens: Some("probe".into()),
            label: "Ask".into(),
            lengths,
        },
        Frame::Part(bad.concat()),
    ] {
        b.receive(Stream::Conversation(second), frame)
            .expect("a frame of a waiting opening");
    }
    assert!(!b.is_open(second), "it waits");
    // The first ends, and its stream is done: the second is taken in, and its values do not
    // match.
    taken(&mut b);
    b.send(THEIRS, "Done", vec![]).expect("Done");
    taken(&mut b);
    while support::next(&mut b).is_some() {}
    b.done(THEIRS);
    let entries: Vec<Entry> = std::iter::from_fn(|| b.journal(second)).collect();
    assert_eq!(entries, [violation()]);
}
