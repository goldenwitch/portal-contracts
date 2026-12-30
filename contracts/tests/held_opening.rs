// SPDX-License-Identifier: BUSL-1.1
//! An opening that precedence holds for room holds every opening after it, of any kind.

mod support;

use contracts::check::Session;
use contracts::{Engine, FRAGMENT, Frame, Out};

const CONTRACT: &str = "\
kind stop = a:Stop b:Stopped
kind upload = a:Begin a:Chunk(bytes bytes 65536)* a:Done
limit stop 1
limit upload 2
precede stop upload
";

#[test]
fn an_opening_held_for_room_holds_an_opening_of_the_kind_above_it() {
    let compiled = support::compile(CONTRACT);
    let side = support::side(&compiled, "a");
    let mut a = Engine::new(compiled.into_contract(), side);
    a.set_session(&Session {
        stream_window_bytes: 4 * FRAGMENT as u64,
        session_window_bytes: 8 * FRAGMENT as u64,
        ..Session::default()
    });
    // One upload fills what precedence leaves it, and the next one's opening is held.
    let first = a.open("upload", "Begin", vec![]).expect("upload");
    for _ in 0..8 {
        a.send(first, "Chunk", vec![vec![0; FRAGMENT - 4]])
            .expect("Chunk");
    }
    let _ = std::iter::from_fn(|| a.transmit()).count();
    a.set_unacked(4 * FRAGMENT as u64);
    a.open("upload", "Begin", vec![]).expect("upload");
    // Half the window is free, kept for `stop`, and `stop` is not written.
    a.open("stop", "Stop", vec![]).expect("stop");
    let written = std::iter::from_fn(|| a.transmit())
        .any(|out| matches!(out, Out::Frame(_, Frame::Message { label, .. }) if label == "Stop"));
    assert!(!written, "the kind above is held behind the kind below");
}
