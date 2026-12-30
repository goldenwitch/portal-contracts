// SPDX-License-Identifier: BUSL-1.1
//! What a side can hold unacknowledged, as a contract alone gives it.

use contracts_check::{Contract, Session, Side, notation};

const CONTRACT: &str = "\
kind stop = a:Stop(number u64) b:Stopped
kind copy = b:Ask sending
sending = a:Data(data bytes 1000) sending / a:Sent
kind log = b:Follow lines
lines = a:Line(text text 100) lines / a:Over
limit stop 3
limit copy 2
limit log 4
pace copy a 8
";

fn contract() -> Contract {
    notation::compile(CONTRACT)
        .expect("contract")
        .into_contract()
}

fn ahead(contract: &Contract, kind: &str, side: Side) -> Option<u64> {
    contract.ahead(contract.kind(kind).expect("a kind"), side)
}

#[test]
fn turns_and_credit_bound_what_a_side_sends_and_a_loop_without_credit_does_not() {
    let contract = contract();
    // `Ask` comes first among the labels, so `b`, which asks, is side 0.
    let (a, b) = (Side::One, Side::Zero);
    // An `Opening` of 1 + 1 + 5 + 5 + 1 + 1 bytes, and a part of 1 + 1 + 8.
    assert_eq!(ahead(&contract, "stop", a), Some(24));
    assert_eq!(ahead(&contract, "stop", b), Some(1 + 1 + 8 + 1));
    // Eight messages, each 1 + 1 + 5 + 1 + 2 bytes, and a part of 2 + 1 + 1000.
    assert_eq!(ahead(&contract, "copy", a), Some(8 * (10 + 1003)));
    // An `Opening` of 1 + 1 + 5 + 4 + 1 bytes, and eight credits of at most 12.
    assert_eq!(ahead(&contract, "copy", b), Some(12 + 8 * 12));
    assert_eq!(ahead(&contract, "log", a), None);
}

#[test]
fn a_session_that_fits_has_room_for_what_every_conversation_holds() {
    let contract = contract();
    let base = Session {
        stream_window_bytes: 4096,
        ..Session::default()
    };
    // Three stops, two copies that can fill their streams' windows, four logs that can too, and
    // the control stream's 14 bytes.
    assert_eq!(
        contract.room(Side::One, &base),
        3 * 24 + 2 * 4096 + 4 * 4096 + 14
    );
    let session = contract.session(&base);
    assert_eq!(
        session.session_window_bytes,
        contract.room(Side::One, &base)
    );
    // `b` opens two copies and four logs, beside its control stream.
    assert_eq!(session.stream_limit, 7);
}
