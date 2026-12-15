// SPDX-License-Identifier: BUSL-1.1
//! What a peer that breaks the contract can make the library hold, while the application takes
//! nothing: at most one of its messages, or reasons, for each conversation the limits count.

mod support;

use std::collections::VecDeque;

use contracts::check::Session;
use contracts::{ConversationId, Engine, Frame, Stream, Who};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv bytes 16) running
running = rescue:Stdout(bytes bytes 100) running / rescue:Exited(code bytes 4)
kind note = rescue:Note(text bytes 100)
limit run_command 2
limit note 1
cancel run_command rescue 8
";

/// A message's frames: its start, then its values.
fn message(opens: Option<&str>, label: &str, value: u8) -> Vec<Frame> {
    vec![
        Frame::Message {
            opens: opens.map(Into::into),
            label: label.into(),
            lengths: vec![100],
        },
        Frame::Part(vec![value; 100]),
    ]
}

/// Gives the engine each stream's frames as it wants them, as the adapter does: a stream of
/// the peer's is read for its first frame whatever the engine says.
fn deliver(engine: &mut Engine, streams: &mut [(ConversationId, VecDeque<Frame>, bool)]) {
    loop {
        let mut gave = false;
        for (id, frames, first) in streams.iter_mut() {
            while (*first || engine.wants(*id)) && !frames.is_empty() {
                let frame = frames.pop_front().expect("a frame");
                engine
                    .receive(Stream::Conversation(*id), frame)
                    .expect("no violation of the session");
                *first = false;
                gave = true;
            }
        }
        if !gave {
            return;
        }
    }
}

#[test]
fn a_flooding_peer_stays_within_the_bound() {
    let compiled = support::compile(CONTRACT);
    let desk = support::side(&compiled, "desk");
    let contract = compiled.into_contract();
    let bound = contract.bound(desk, &Session::default()).expect("bounded");
    let mut engine = Engine::new(contract, desk);

    // Two commands, whose peer sends ten outputs into each without waiting, and five notes,
    // of which the limit takes one in.
    let mut streams: Vec<(ConversationId, VecDeque<Frame>, bool)> = (0..2)
        .map(|_| {
            let id = engine
                .open("run_command", "Run", vec![vec![b'x'; 16]])
                .expect("open");
            let frames = (0..10)
                .flat_map(|_| message(None, "Stdout", b'y'))
                .collect();
            (id, frames, false)
        })
        .collect();
    for number in 0..5 {
        let id = ConversationId {
            opener: Who::Peer,
            number,
        };
        streams.push((id, message(Some("note"), "Note", b'n').into(), true));
    }
    deliver(&mut engine, &mut streams);

    // One message for each conversation the limits count, whatever more the peer sent, and the
    // first frame of each of the four notes that wait, read no further.
    let waiting = 4 * wire_length(&Frame::Message {
        opens: None,
        label: "Note".into(),
        lengths: vec![100],
    });
    assert_eq!(engine.held(), 2 * 100 + 100 + waiting);
    assert!(waiting <= 4 * contracts::wire::longest_frame(engine.contract()));
    assert!(engine.held() <= bound.most_held);
    assert_eq!(bound.largest_message, 100);

    // As the application takes entries, the peer's messages follow, one at a time.
    let first = streams[0].0;
    while engine.journal(first).is_some() {}
    deliver(&mut engine, &mut streams);
    assert_eq!(engine.held(), 2 * 100 + 100 + waiting);
}

fn wire_length(frame: &Frame) -> u64 {
    let mut bytes = Vec::new();
    contracts::wire::encode(frame, &mut bytes);
    bytes.len() as u64
}
