// SPDX-License-Identifier: BUSL-1.1
//! Sessions that stalled, or held what they should have let go, because a task was not told
//! of a change. Each test runs on one thread with Tokio's clock paused, which nothing under test
//! reads, so a timeout fires only when every task waits and what is awaited cannot happen.

use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::{ConversationId, Refusal, Who};
use contracts_portal::memory::{Memory, pair};
use contracts_portal::{Contracted, Session, Stream};
use tokio::io::AsyncWriteExt;

async fn within<T>(what: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3600), what)
        .await
        .expect("happens before every task waits")
}

/// Returns once no task can go on.
async fn idle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

fn peer(id: ConversationId) -> ConversationId {
    ConversationId {
        opener: Who::Peer,
        number: id.number,
    }
}

async fn start(
    text: &str,
    first: &str,
    second: &str,
    settings: Settings,
) -> (Contracted<Memory>, Contracted<Memory>) {
    let compiled = contracts::check::notation::compile(text).expect("contract");
    let (x, y) = (
        compiled.side(first).expect("side"),
        compiled.side(second).expect("side"),
    );
    let contract = compiled.into_contract();
    let (a, b) = pair();
    let p = Contracted::start_with(a, contract.clone(), x, &settings)
        .await
        .expect("start");
    let q = Contracted::start_with(b, contract, y, &settings)
        .await
        .expect("start");
    (p, q)
}

/// Opens a conversation, waiting while its kind is at its limit.
async fn open(side: &Contracted<Memory>, kind: &str, label: &str, value: &[u8]) -> ConversationId {
    loop {
        let mut changes = side.subscribe();
        match side.open(kind, label, vec![value.to_vec()]) {
            Ok(id) => return id,
            Err(Refusal::AtLimit(_)) => {
                let _ = changes.changed().await;
            }
            Err(refusal) => panic!("{refusal}"),
        }
    }
}

/// `ack` names side `b`, which sends nothing else.
const PRECEDENCE: &str = "\
kind ping = a:Ping
kind bulk = a:Blob(b bytes 65536)
kind ack = b:Ack
limit ping 1
limit bulk 1
limit ack 1
precede ping bulk
";

#[tokio::test(start_paused = true)]
async fn a_part_held_back_for_room_is_written_once_room_returns() {
    // A stream's window of 64 KiB and the session's of 128 KiB: of a 64 KiB message, the last
    // part is held for the room `ping` keeps, until what was handed to Portal is written.
    let settings = Settings {
        stream_window_bytes: 1 << 16,
        session_window_bytes: 1 << 17,
        ..Settings::default()
    };
    let (a, b) = start(PRECEDENCE, "a", "b", settings).await;
    let id = a
        .open("bulk", "Blob", vec![vec![7u8; 65536]])
        .expect("open");
    within(b.until(|engine| engine.journaled().contains(&peer(id)))).await;
}

const ONE_RUN: &str = "\
kind run = desk:Run(argv bytes 4096) running
running = rescue:Done
limit run 1
";

#[tokio::test(start_paused = true)]
async fn an_opening_that_waited_is_taken_once_the_conversation_before_it_is_let_go() {
    let (desk, rescue) = start(ONE_RUN, "desk", "rescue", Settings::default()).await;
    let a = desk.open("run", "Run", vec![b"a".to_vec()]).expect("open");
    within(rescue.until(|engine| engine.is_open(peer(a)))).await;
    // The rescue gives up on it, which resets its stream, done at once for the desk.
    rescue.abandon(peer(a)).expect("abandon");
    within(desk.until(|engine| !engine.is_open(a))).await;
    while desk.journal(a).is_some() {}
    // The desk has room and opens the next, which waits at the rescue until it lets go of the
    // first.
    let b = within(open(&desk, "run", "Run", b"b")).await;
    idle().await;
    assert!(!rescue.is_open(peer(b)), "it waits");
    while rescue.journal(peer(a)).is_some() {}
    within(rescue.until(|engine| engine.awaiting_me().iter().any(|(id, _)| *id == peer(b)))).await;
}

#[tokio::test(start_paused = true)]
async fn streams_reset_before_their_first_frame_are_let_go() {
    let (desk, _rescue) = start(ONE_RUN, "desk", "rescue", Settings::default()).await;
    let alive = || {
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
    };
    let mut counts = Vec::new();
    for _ in 0..20 {
        // Abandoned before it is written: its stream is opened, then reset, with no frame.
        let id = within(open(&desk, "run", "Run", b"a")).await;
        desk.abandon(id).expect("abandon");
        while desk.journal(id).is_some() {}
        idle().await;
        counts.push(alive());
    }
    assert!(
        counts.windows(2).all(|pair| pair[0] == pair[1]),
        "no task is left behind for each stream: {counts:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_peer_stream_ended_before_its_first_frame_does_not_keep_the_session_open() {
    let compiled = contracts::check::notation::compile(ONE_RUN).expect("contract");
    let rescue_side = compiled.side("rescue").expect("rescue");
    let contract = compiled.into_contract();
    let (a, raw) = pair();
    let observer = raw.handle();
    let rescue = Contracted::start_with(a, contract, rescue_side, &Settings::default())
        .await
        .expect("rescue");
    // A peer written by hand: it closes, saying it opened one conversation, and ends that
    // conversation's stream with no frame.
    let mut control = raw.open_stream().await.expect("control");
    let mut bytes = Vec::new();
    contracts::wire::encode(&contracts::Frame::Close { opened: 1 }, &mut bytes);
    control.write_all(&bytes).await.expect("close");
    let mut stream = raw.open_stream().await.expect("a stream");
    stream.shutdown().await.expect("ended");
    rescue.close();
    within(rescue.until(contracts::Engine::is_finished)).await;
    tokio::spawn(Stream::close(control));
    tokio::spawn(Stream::close(stream));
    let theirs = raw
        .accept_stream()
        .await
        .expect("the rescue's control stream");
    tokio::spawn(Stream::close(theirs));
    raw.close();
    within(observer.ended()).await;
}

#[tokio::test(start_paused = true)]
async fn a_peer_stream_that_ends_part_way_through_its_first_frame_is_a_violation_of_the_session() {
    let compiled = contracts::check::notation::compile(ONE_RUN).expect("contract");
    let rescue_side = compiled.side("rescue").expect("rescue");
    let contract = compiled.into_contract();
    let (a, raw) = pair();
    let rescue = Contracted::start_with(a, contract, rescue_side, &Settings::default())
        .await
        .expect("rescue");
    // A peer written by hand: its control stream, then a stream that carries three bytes of an
    // `Opening` and ends.
    let _control = raw.open_stream().await.expect("control");
    let mut bytes = Vec::new();
    contracts::wire::encode(
        &contracts::Frame::Message {
            opens: Some("run".into()),
            label: "Run".into(),
            lengths: vec![1],
        },
        &mut bytes,
    );
    let mut stream = raw.open_stream().await.expect("a stream");
    stream
        .write_all(&bytes[..3])
        .await
        .expect("part of a frame");
    stream.shutdown().await.expect("ended");
    within(rescue.until(contracts::Engine::is_finished)).await;
    assert_eq!(rescue.violations().len(), 1, "{:?}", rescue.violations());
}

#[tokio::test(start_paused = true)]
async fn a_part_held_back_for_room_is_written_once_the_peer_acknowledges_bytes() {
    // A stream's window of 64 KiB and the session's of 128 KiB: `bulk` keeps 64 KiB for `ping`,
    // so of a 64 KiB message, the last part is held until the peer acknowledges what came first.
    let settings = Settings {
        stream_window_bytes: 1 << 16,
        session_window_bytes: 1 << 17,
        ..Settings::default()
    };
    let compiled = contracts::check::notation::compile(PRECEDENCE).expect("contract");
    let side = compiled.side("a").expect("a");
    let contract = compiled.into_contract();
    let longest = contracts::wire::longest_frame(&contract);
    let (mine, raw) = pair();
    let a = Contracted::start_with(mine, contract, side, &settings)
        .await
        .expect("start");
    // A peer written by hand, which reads, and so acknowledges, only when the test says.
    let _control = raw.accept_stream().await.expect("a's control stream");
    let id = a
        .open("bulk", "Blob", vec![vec![7u8; 65536]])
        .expect("open");
    let mut stream = within(raw.accept_stream())
        .await
        .expect("the bulk's stream");
    idle().await;
    assert!(a.has_unwritten(id), "precedence holds the last part");
    let unacked = a.session().unacked();
    assert!(
        unacked > 0,
        "what a wrote is unacknowledged until it is read"
    );

    // Reading what a wrote acknowledges it. Nothing else changes on a's side, so only the
    // acknowledgement can let the held part be written.
    let mut decoder = contracts::wire::Decoder::new(longest);
    let mut values = 0;
    let mut buffer = vec![0u8; 1 << 17];
    while values < 65536 {
        let n = within(tokio::io::AsyncReadExt::read(&mut stream, &mut buffer))
            .await
            .expect("read");
        assert!(n > 0, "the stream ends only once the message is whole");
        decoder.push(&buffer[..n]);
        while let Some(frame) = decoder.next_frame().expect("frames") {
            if let contracts::Frame::Part(bytes) = frame {
                values += bytes.len();
            }
        }
    }
    assert_eq!(values, 65536);
    assert!(!a.has_unwritten(id), "the held part was written");
}
