// SPDX-License-Identifier: BUSL-1.1
//! Frames on a stream.

mod support;

use contracts::wire::{Decoder, WireError, encode, longest_frame};
use contracts::{FRAGMENT, Frame, Position, Who};
use support::{Link, Side, flip};

fn frames() -> Vec<Frame> {
    vec![
        Frame::Message {
            opens: Some("run_command".into()),
            label: "Run".into(),
            lengths: vec![2, 0],
        },
        Frame::Part(b"ls".to_vec()),
        Frame::Message {
            opens: None,
            label: "Stdout".into(),
            lengths: vec![u64::MAX],
        },
        Frame::Part(vec![0xff; FRAGMENT]),
        Frame::Message {
            opens: None,
            label: "Done".into(),
            lengths: vec![],
        },
        Frame::Cancel {
            reason: b"enough".to_vec(),
        },
        Frame::Credit { total: 1 << 40 },
        Frame::Close { opened: 300 },
        Frame::Fatal,
    ]
}

#[test]
fn each_frame_reads_back_as_written_however_its_bytes_arrive() {
    let mut stream = Vec::new();
    for frame in frames() {
        encode(&frame, &mut stream);
    }
    // All at once.
    let mut decoder = Decoder::new(1 << 20);
    decoder.push(&stream);
    let read: Vec<Frame> = std::iter::from_fn(|| decoder.next_frame().expect("frame")).collect();
    assert_eq!(read, frames());

    // A byte at a time.
    let mut decoder = Decoder::new(1 << 20);
    let mut read = Vec::new();
    for byte in &stream {
        decoder.push(std::slice::from_ref(byte));
        while let Some(frame) = decoder.next_frame().expect("frame") {
            read.push(frame);
        }
    }
    assert_eq!(read, frames());
}

#[test]
fn a_frame_past_the_limit_is_refused_from_its_length() {
    let mut stream = Vec::new();
    encode(
        &Frame::Cancel {
            reason: vec![0; 1000],
        },
        &mut stream,
    );
    let mut decoder = Decoder::new(100);
    decoder.push(&stream[..2]);
    assert!(matches!(decoder.next_frame(), Err(WireError::TooLong(_))));
}

#[test]
fn malformed_bodies_are_refused() {
    let cases: &[(&[u8], &str)] = &[
        (&[0], "an empty frame"),
        (&[1, 9], "an unknown tag"),
        (&[1, 2], "a part of no bytes, or past 16384"),
        (&[1, 4], "a frame ends within a number"),
        (&[2, 4, 0x80], "a frame ends within a number"),
        (&[3, 4, 0x80, 0], "a number not in its shortest form"),
        (&[3, 4, 0, 9], "bytes past the end of a frame"),
        (&[2, 6, 0], "bytes past the end of a frame"),
        (&[3, 0, 1, 0xff], "a string not in UTF-8"),
        (&[4, 0, 3, 0xff, 0xff], "a frame ends within a string"),
        (&[3, 0, 0, 9], "more lengths than bytes"),
        (
            &[
                11, 4, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
            ],
            "a number past 64 bits",
        ),
    ];
    for (bytes, what) in cases {
        let mut decoder = Decoder::new(1 << 20);
        decoder.push(bytes);
        assert_eq!(
            decoder.next_frame(),
            Err(WireError::Malformed(what)),
            "{bytes:?}"
        );
    }

    // A part past the most a part carries.
    let mut stream = Vec::new();
    encode(&Frame::Part(vec![0; FRAGMENT + 1]), &mut stream);
    let mut decoder = Decoder::new(1 << 20);
    decoder.push(&stream);
    assert_eq!(
        decoder.next_frame(),
        Err(WireError::Malformed("a part of no bytes, or past 16384"))
    );
}

#[test]
fn arbitrary_bytes_never_panic_the_decoder() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for _ in 0..2000 {
        let mut decoder = Decoder::new(64);
        let mut bytes = Vec::new();
        for _ in 0..(seed % 64) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            bytes.push(seed as u8);
        }
        decoder.push(&bytes);
        while let Ok(Some(_)) = decoder.next_frame() {}
    }
}

const CONTRACT: &str = "\
kind run_command = desk:Run(argv bytes 64) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 4) / rescue:Failed(reason bytes 64)
limit run_command 1
cancel run_command desk 32
pace run_command rescue 2
";

#[test]
fn the_longest_frame_a_contract_allows_bounds_what_its_sides_send() {
    let contract = support::compile(CONTRACT).into_contract();
    let longest = longest_frame(&contract);
    for frame in [
        Frame::Message {
            opens: Some("run_command".into()),
            label: "Stdout".into(),
            lengths: vec![u64::MAX],
        },
        Frame::Part(vec![0; FRAGMENT]),
        Frame::Cancel {
            reason: vec![0; 32],
        },
        Frame::Credit { total: u64::MAX },
        Frame::Close { opened: u64::MAX },
    ] {
        let mut stream = Vec::new();
        encode(&frame, &mut stream);
        assert!(stream.len() as u64 <= longest, "{frame:?}");
    }
}

/// Two engines over streams, each frame through the wire format, with output past what one
/// part carries.
#[test]
fn two_engines_hold_a_conversation_over_bytes() {
    let mut link = Link::new(CONTRACT, "desk", "rescue");
    let id = link
        .a
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    link.flow(Side::A);
    let theirs = flip(id);
    while link.b.journal(theirs).is_some() {}
    let line = vec![b'y'; FRAGMENT + 100];
    let mut lines = 0;
    let mut read = 0;
    while lines < 10 {
        while link.b.awaiting_me().iter().any(|(c, _)| *c == theirs) && lines < 10 {
            link.b
                .send(theirs, "Stdout", vec![line.clone()])
                .expect("Stdout");
            lines += 1;
        }
        link.run();
        read += link
            .drain(Side::A, id)
            .iter()
            .filter(|e| {
                e.message
                    .as_ref()
                    .is_some_and(|m| m.values == [line.clone()])
            })
            .count();
        link.run();
    }
    assert_eq!(read, 10);
    link.a.cancel(id, b"enough".to_vec()).expect("cancel");
    link.run();
    let last = link.drain(Side::B, theirs).pop();
    assert!(matches!(
        last.map(|e| e.to),
        Some(Position::Cancelled { by: Who::Peer, .. })
    ));
    assert!(link.violations.is_empty());
}

#[test]
fn the_limit_counts_a_frames_length_too() {
    // A reader that holds at most `most` bytes of a stream must always be able to hold a
    // whole frame: a frame whose length and body together pass `most` is refused.
    let mut frame = Vec::new();
    encode(&Frame::Part(vec![0; 300]), &mut frame);
    let whole = frame.len() as u64;
    let mut fits = Decoder::new(whole);
    fits.push(&frame);
    assert!(matches!(fits.next_frame(), Ok(Some(Frame::Part(_)))));
    let mut past = Decoder::new(whole - 1);
    past.push(&frame[..2]);
    assert!(matches!(past.next_frame(), Err(WireError::TooLong(_))));
}
