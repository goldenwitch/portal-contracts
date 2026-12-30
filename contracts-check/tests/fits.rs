// SPDX-License-Identifier: BUSL-1.1
//! What a contract asks of a community's session: the room its conversations need in the window,
//! and the streams its limits hold open.

use contracts_check::{Contract, Holds, Session, Side, Unfit, notation};

const CONTRACT: &str = "\
kind ping = a:Ping b:Pong
kind status = b:Status(text bytes 64)
kind upload = a:Begin a:Chunk(bytes bytes 1024)* a:Done
limit ping 4
limit status 2
limit upload 1
";

fn contract() -> Contract {
    notation::compile(CONTRACT)
        .expect("contract")
        .into_contract()
}

/// The settings that the contract just fits.
fn exact() -> Session {
    contract().session(&Session {
        stream_window_bytes: 1000,
        ..Session::default()
    })
}

#[test]
fn a_contract_fits_the_settings_made_for_it() {
    let contract = contract();
    // `a` sends an opening of 13 bytes in each of four pings, fills the stream of its upload, and
    // has its control stream's 14. It opens those five streams beside its control stream.
    assert_eq!(exact().session_window_bytes, 4 * 13 + 1000 + 14);
    assert_eq!(exact().stream_limit, 6);
    assert_eq!(contract.fits(&exact()), Ok(()));
}

#[test]
fn a_contract_does_not_fit_a_window_a_byte_smaller() {
    let session = Session {
        session_window_bytes: exact().session_window_bytes - 1,
        ..exact()
    };
    let unfit = contract().fits(&session).expect_err("too small");
    let holds = |kind: &str, limit, each| Holds {
        kind: kind.into(),
        limit,
        each,
    };
    assert_eq!(
        unfit,
        [Unfit::Room {
            side: Side::Zero,
            sends: Some("Begin".into()),
            room: 1066,
            session_window_bytes: 1065,
            most: vec![holds("upload", 1, 1000), holds("ping", 4, 13)],
        }]
    );
    assert_eq!(
        unfit[0].to_string(),
        "the side that sends `Begin` may hold 1066 bytes unacknowledged at once, past the session_window_bytes of 1065, the most of it in upload (1 of 1000), ping (4 of 13); give the community a larger window, or lower a kind's limit or that side's pace in it"
    );
}

#[test]
fn a_contract_does_not_fit_a_stream_fewer() {
    let session = Session {
        stream_limit: 5,
        ..exact()
    };
    let unfit = contract().fits(&session).expect_err("too few");
    assert_eq!(
        unfit,
        [Unfit::Streams {
            streams: 6,
            stream_limit: 5
        }]
    );
    assert_eq!(
        unfit[0].to_string(),
        "the limits let one side hold 6 streams of its own open at once, its control stream among them, past the stream_limit of 5"
    );
}

#[test]
fn a_contract_that_fits_in_neither_way_is_reported_both_ways() {
    let session = Session {
        stream_limit: 2,
        session_window_bytes: 1000,
        ..exact()
    };
    assert!(matches!(
        contract().fits(&session).expect_err("in neither way")[..],
        [Unfit::Room { .. }, Unfit::Streams { .. }]
    ));
}
