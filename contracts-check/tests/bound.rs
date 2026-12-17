// SPDX-License-Identifier: BUSL-1.1
//! The bound on what the library holds for a member, from the contract and its community.

use contracts_check::{Session, longest_frame, notation};

#[test]
fn the_bound_is_the_slots_times_what_each_may_hold() {
    let compiled = notation::compile(
        "kind put = a:Put(data bytes 100) b:Ok(n bytes 4) (a:More(d bytes 10))* a:Done\n\
         kind note = b:Note(text bytes 7)\n\
         limit put 2\nlimit note 3\ncancel put a 50\n",
    )
    .expect("contract");
    let (a, b) = (
        compiled.side("a").expect("a"),
        compiled.side("b").expect("b"),
    );
    let contract = compiled.contract();
    let session = Session {
        stream_limit: 5,
        ..Session::default()
    };
    let frame = longest_frame(contract);

    // b's peer is a: in `put`, a sends at most 100 at once, or a reason of 50; in `note`,
    // nothing. Without pacing, the loop of `More` is still bounded: one message at a time.
    let bound = contract.bound(b, &session).expect("bounded");
    assert_eq!(bound.largest_message, 100);
    assert_eq!(bound.slots, 2 + 3 + 5 + 1);
    assert_eq!(bound.most_held, 2 * (100 + frame) + 3 * frame + 6 * frame);

    let bound = contract.bound(a, &session).expect("bounded");
    assert_eq!(bound.largest_message, 7);
    assert_eq!(
        bound.most_held,
        2 * (4 + frame) + 3 * (7 + frame) + 6 * frame
    );
}

#[test]
fn a_contract_whose_bound_does_not_fit_in_64_bits_is_refused() {
    let compiled =
        notation::compile("kind ping = a:Ping(n bytes 4) b:Pong(n bytes 4)\nlimit ping 1\n")
            .expect("contract");
    let a = compiled.side("a").expect("a");
    let huge = Session {
        stream_limit: u64::MAX,
        ..Session::default()
    };
    assert_eq!(
        compiled.contract().bound(a, &huge),
        Err(contracts_check::Unbounded)
    );
}

#[test]
fn the_longest_frame_is_the_number_the_spec_gives() {
    // F = 10 + max(16385, max over messages of 31 + K + |m| + 10 f, max over reasons of 11 + r).
    // Here the part of a fragment is the longest: F = 10 + 16385.
    let small = notation::compile(
        "kind put = a:Put(data bytes 100) b:Ok(n bytes 4) (a:More(d bytes 10))* a:Done\n\
         kind note = b:Note(text bytes 7)\n\
         limit put 2\nlimit note 3\ncancel put a 50\n",
    )
    .expect("contract");
    assert_eq!(longest_frame(small.contract()), 16_395);

    // A reason longer than a fragment: F = 10 + 11 + 20000.
    let reason = notation::compile("kind put = a:Put b:Ok\nlimit put 1\ncancel put b 20000\n")
        .expect("contract");
    assert_eq!(longest_frame(reason.contract()), 20_021);

    // A message with 2000 fields: its opening, with K = 3 (`big`) and |m| = 3 (`Big`), is
    // 31 + 3 + 3 + 10 * 2000 bytes, so F = 10 + 20037.
    let fields: Vec<String> = (0..2000).map(|n| format!("f{n} bytes 1")).collect();
    let many = notation::compile(&format!(
        "kind big = a:Big({})\nlimit big 1\n",
        fields.join(", ")
    ))
    .expect("contract");
    assert_eq!(longest_frame(many.contract()), 20_047);
}

#[test]
fn a_reason_larger_than_any_message_is_what_a_conversation_may_hold() {
    let compiled = notation::compile(
        "kind put = a:Put(data bytes 10) b:Ok(n bytes 4)\n\
         limit put 3\ncancel put a 50\ncancel put b 2\n",
    )
    .expect("contract");
    let (a, b) = (
        compiled.side("a").expect("a"),
        compiled.side("b").expect("b"),
    );
    let contract = compiled.contract();
    let session = Session {
        stream_limit: 4,
        ..Session::default()
    };
    let frame = longest_frame(contract);

    // b's peer, a, sends at most 10 bytes in a message, but may cancel with a reason of 50.
    let bound = contract.bound(b, &session).expect("bounded");
    assert_eq!(bound.largest_message, 50);
    assert_eq!(bound.most_held, 3 * (50 + frame) + 5 * frame);

    // a's peer, b, sends 4 bytes in a message, more than its reason of 2.
    let bound = contract.bound(a, &session).expect("bounded");
    assert_eq!(bound.largest_message, 4);
    assert_eq!(bound.most_held, 3 * (4 + frame) + 5 * frame);
}
