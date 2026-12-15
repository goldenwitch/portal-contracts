// SPDX-License-Identifier: BUSL-1.1
//! Precedence: a backlog in the kinds below does not take the room the kinds above need.

mod support;

use contracts::check::Session;
use contracts::{Engine, FRAGMENT, Frame, Out, Stream};

const CONTRACT: &str = "\
kind ping = a:Ping(n bytes 8) b:Pong
kind upload = a:Begin a:Chunk(bytes bytes 65536)* a:Done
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
    // Each chunk leaves room in its fragment for the frames around its part, which count too.
    for _ in 0..8 {
        a.send(upload, "Chunk", vec![vec![0; FRAGMENT - 64]])
            .expect("Chunk");
    }

    // With the peer reading nothing, the upload's parts stop where the room for a ping begins.
    assert!(!a.waits_for_room(), "nothing has been held yet");
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert_eq!(parts(&outs), 4);
    assert!(a.waits_for_room(), "the rest waits for acknowledgements");

    // A ping is still written.
    let ping = a.open("ping", "Ping", vec![b"1".to_vec()]).expect("ping");
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert!(outs.iter().any(
        |out| matches!(out, Out::Frame(Stream::Conversation(c), Frame::Part(_)) if *c == ping)
    ));
    assert_eq!(parts(&outs), 1, "the ping's part, and none of the upload's");

    // As the peer acknowledges, the upload goes on.
    a.set_unacked(0);
    assert!(!a.waits_for_room(), "there is room again");
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert_eq!(parts(&outs), 4);
}

#[test]
fn without_precedence_every_kind_may_fill_the_window() {
    let contract = support::compile(
        "kind upload = a:Begin a:Chunk(bytes bytes 65536)* a:Done\nlimit upload 1\n",
    )
    .into_contract();
    let mut a = Engine::new(
        contract,
        support::side(
            &support::compile(
                "kind upload = a:Begin a:Chunk(bytes bytes 65536)* a:Done\nlimit upload 1\n",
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

#[test]
fn messages_with_no_fields_are_held_for_the_room_kept_for_those_above() {
    const CHATTER: &str = "\
kind ping = a:Ping(n bytes 8) b:Pong
kind chatter = a:Start talk
talk = a:Say talk / a:Stop
limit ping 1
limit chatter 1
precede ping chatter
";
    let small = Session {
        stream_window_bytes: 256,
        session_window_bytes: 512,
        ..Session::default()
    };
    let contract = support::compile(CHATTER).into_contract();
    assert_eq!(contract.fits(&small), Ok(()));
    let mut a = Engine::new(contract, support::side(&support::compile(CHATTER), "a"));
    a.set_session(&small);
    let chatter = a.open("chatter", "Start", vec![]).expect("chatter");
    for _ in 0..200 {
        a.send(chatter, "Say", vec![]).expect("Say");
    }
    // With the peer reading nothing, the chatter stops where the room for a ping begins: each
    // `Say` is a frame of a few bytes, and 200 of them would pass it.
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    let written: usize = outs
        .iter()
        .map(|out| match out {
            Out::Frame(_, frame) => {
                let mut bytes = Vec::new();
                contracts::wire::encode(frame, &mut bytes);
                bytes.len()
            }
            _ => 0,
        })
        .sum();
    assert!(written <= 256, "{written} bytes written of a kind below");
    assert!(outs.len() < 200);

    // A ping is still written.
    let ping = a.open("ping", "Ping", vec![b"1".to_vec()]).expect("ping");
    let outs: Vec<Out> = std::iter::from_fn(|| a.transmit()).collect();
    assert!(outs.iter().any(
        |out| matches!(out, Out::Frame(Stream::Conversation(c), Frame::Part(_)) if *c == ping)
    ));
}
