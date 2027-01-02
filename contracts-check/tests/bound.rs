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
    // A part, where nothing else is as long.
    let small = notation::compile(
        "kind put = a:Put(data bytes 100) b:Ok(n bytes 4) (a:More(d bytes 10))* a:Done\n\
         kind note = b:Note(text bytes 7)\n\
         limit put 2\nlimit note 3\ncancel put a 50\n",
    )
    .expect("contract");
    assert_eq!(longest_frame(small.contract()), 16_395);

    // A reason for cancelling, of either side's, in a kind that isn't the first.
    for side in ["a", "b"] {
        let reason = notation::compile(&format!(
            "kind note = b:Ack\nkind put = a:Put b:Ok\nlimit note 1\nlimit put 1\n\
             cancel put {side} 20000\n"
        ))
        .expect("contract");
        assert_eq!(longest_frame(reason.contract()), 20_021);
    }

    // The start of a message with many fields, where the longest name of a kind is another's.
    let fields: Vec<String> = (0..2000).map(|n| format!("f{n} bytes 2")).collect();
    let many = notation::compile(&format!(
        "kind big = a:Big({})\nkind longest = b:Ack\nlimit big 1\nlimit longest 1\n",
        fields.join(", ")
    ))
    .expect("contract");
    assert_eq!(longest_frame(many.contract()), 20_051);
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
