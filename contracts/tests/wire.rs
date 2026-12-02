// SPDX-License-Identifier: BUSL-1.1
//! Frames on a byte stream.

use contracts::wire::{Decoder, WireError, encode, longest_frame};
use contracts::{ConversationId, Engine, Frame, Position, Who, WireId, check};

fn frames() -> Vec<Frame> {
    let id = |opened_by_sender, number| WireId {
        opened_by_sender,
        number,
    };
    vec![
        Frame::Message {
            id: id(true, 0),
            opens: Some("run_command".into()),
            label: "Run".into(),
            values: vec![b"ls".to_vec(), vec![]],
        },
        Frame::Message {
            id: id(false, u64::MAX),
            opens: None,
            label: "Stdout".into(),
            values: vec![vec![0xff; 300]],
        },
        Frame::Message {
            id: id(true, 128),
            opens: None,
            label: "Done".into(),
            values: vec![],
        },
        Frame::Cancel {
            id: id(false, 7),
            reason: b"enough".to_vec(),
        },
        Frame::Violation { id: id(true, 1) },
        Frame::Credit {
            id: id(false, 2),
            limit: 1 << 40,
        },
        Frame::Close,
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
            id: WireId {
                opened_by_sender: true,
                number: 0,
            },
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
        (&[1, 0x85], "a session's frame names a conversation"),
        (&[2, 3, 0x80], "a frame ends within a number"),
        (&[3, 3, 0x80, 0], "a number not in its shortest form"),
        (&[3, 3, 0, 9], "bytes past the end of a frame"),
        (&[4, 0, 0, 1, 0xff], "a string not in UTF-8"),
        (&[5, 0, 0, 3, 0xff, 0xff], "a frame ends within a string"),
        (&[4, 0, 0, 0, 9], "more values than bytes"),
        (
            &[
                11, 3, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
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
kind run_command = desk:Run(argv 64) running
running = output running / outcome
output  = rescue:Stdout(bytes 512) / rescue:Stderr(bytes 512)
outcome = rescue:Exited(code 4) / rescue:Failed(reason 64)
cancel run_command desk 32
pace run_command rescue 2
";

#[test]
fn the_longest_frame_a_contract_allows_bounds_what_its_sides_send() {
    let contract = check::check(CONTRACT).expect("contract");
    let longest = longest_frame(&contract).expect("sized");
    let mut stream = Vec::new();
    encode(
        &Frame::Message {
            id: WireId {
                opened_by_sender: true,
                number: u64::MAX,
            },
            opens: Some("run_command".into()),
            label: "Stdout".into(),
            values: vec![vec![0; 512]],
        },
        &mut stream,
    );
    assert!(stream.len() as u64 <= longest);
    let open_ended = check::check("kind note = a:Note(text)\n").expect("contract");
    assert_eq!(longest_frame(&open_ended), None);
}

/// Two engines over a byte stream, each reading with a decoder limited by the contract.
#[test]
fn two_engines_hold_a_conversation_over_bytes() {
    let contract = check::check(CONTRACT).expect("contract");
    let longest = longest_frame(&contract).expect("sized");
    let mut desk = Engine::new(contract.clone(), "desk").expect("desk");
    let mut rescue = Engine::new(contract, "rescue").expect("rescue");
    let (mut to_rescue, mut to_desk) = (Decoder::new(longest), Decoder::new(longest));

    let pump = |from: &mut Engine, decoder: &mut Decoder, to: &mut Engine| {
        let mut bytes = Vec::new();
        while let Some(frame) = from.transmit() {
            encode(&frame, &mut bytes);
        }
        decoder.push(&bytes);
        while let Some(frame) = decoder.next_frame().expect("frame") {
            to.receive(frame).expect("no session violation");
        }
    };

    let id = desk
        .open("run_command", "Run", vec![b"yes".to_vec()])
        .expect("open");
    pump(&mut desk, &mut to_rescue, &mut rescue);
    let theirs = ConversationId {
        opener: Who::Peer,
        number: id.number,
    };
    let mut lines = 0;
    while lines < 10 {
        while rescue.awaiting_me().iter().any(|(c, _)| *c == theirs) && lines < 10 {
            rescue
                .send(theirs, "Stdout", vec![b"y\n".to_vec()])
                .expect("Stdout");
            lines += 1;
        }
        pump(&mut rescue, &mut to_desk, &mut desk);
        while desk.journal(id).is_some() {}
        pump(&mut desk, &mut to_rescue, &mut rescue);
    }
    desk.cancel(id, b"enough".to_vec()).expect("cancel");
    pump(&mut desk, &mut to_rescue, &mut rescue);
    let last = std::iter::from_fn(|| rescue.journal(theirs)).last();
    assert!(matches!(
        last.map(|e| e.to),
        Some(Position::Cancelled { by: Who::Peer, .. })
    ));
}
