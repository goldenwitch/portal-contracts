// SPDX-License-Identifier: BUSL-1.1
//! Precedence: a backlog in the kinds below does not take the room the kinds above need.

mod support;

use contracts::check::Session;
use contracts::{Engine, FRAGMENT, Frame, Out, Stream};

const CONTRACT: &str = "\
kind ping = a:Ping(n 8) b:Pong
kind upload = a:Begin a:Chunk(bytes 65536)* a:Done
limit ping 1
limit upload 1
precede ping upload
";

fn session() -> Session {
    Session {
        stream_window_bytes: 4 * FRAGMENT as u64,
        session_window_bytes: 8 * FRAGMENT as u64,
        ..Session::default()
    }
}

fn parts(outs: &[Out]) -> usize {
    outs.iter()
        .filter(|out| matches!(out, Out::Frame(_, Frame::Part(_))))
        .count()
}

#[test]
fn the_kinds_below_fill_the_window_up_to_the_room_kept_for_those_above() {
    let contract = support::compile(CONTRACT).into_contract();
    assert_eq!(contract.fits(&session()), Ok(()));
    let mut a = Engine::new(contract, support::side(&support::compile(CONTRACT), "a"));
    a.set_session(&session());
    let upload = a.open("upload", "Begin", vec![]).expect("upload");
    for _ in 0..8 {
        a.send(upload, "Chunk", vec![vec![0; FRAGMENT - 8]])
            .expect("Chunk");
    }

    // With the peer reading nothing, the upload's parts stop where the room for a ping begins.
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert_eq!(parts(&outs), 4);

    // A ping is still written.
    let ping = a.open("ping", "Ping", vec![b"1".to_vec()]).expect("ping");
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert!(outs.iter().any(
        |out| matches!(out, Out::Frame(Stream::Conversation(c), Frame::Part(_)) if *c == ping)
    ));
    assert_eq!(parts(&outs), 1, "the ping's part, and none of the upload's");

    // As the peer acknowledges, the upload goes on.
    a.set_unacked(0);
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert_eq!(parts(&outs), 4);
}

#[test]
fn without_precedence_every_kind_may_fill_the_window() {
    let contract =
        support::compile("kind upload = a:Begin a:Chunk(bytes 65536)* a:Done\nlimit upload 1\n")
            .into_contract();
    let mut a = Engine::new(
        contract,
        support::side(
            &support::compile(
                "kind upload = a:Begin a:Chunk(bytes 65536)* a:Done\nlimit upload 1\n",
            ),
            "a",
        ),
    );
    a.set_session(&session());
    let upload = a.open("upload", "Begin", vec![]).expect("upload");
    for _ in 0..12 {
        a.send(upload, "Chunk", vec![vec![0; FRAGMENT - 8]])
            .expect("Chunk");
    }
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert_eq!(parts(&outs), 12, "Portal, not the engine, holds it back");
}
