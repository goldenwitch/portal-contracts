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

/// The sender may go on as long as it likes.
const FLOOD: &str = "\
kind flood = sender:Item(x bytes 16384) sending
sending = sender:Item(x bytes 16384) sending / sender:Last
limit flood 1
cancel flood sender 16
cancel flood taker 16
";

/// The conversation `FLOOD`'s sender opens, whose stream's window is full of what the taker has
/// not read, with a message that waits for room.
async fn full(sender: &Contracted<Memory>) -> ConversationId {
    let item = || vec![vec![7; 16384]];
    let id = sender.open("flood", "Item", item()).expect("open");
    for _ in 0..100 {
        idle().await;
        if sender.has_unwritten(id) {
            return id;
        }
        sender.send(id, "Item", item()).expect("Item");
    }
    panic!("the window holds 64 of them");
}

#[tokio::test(start_paused = true)]
async fn a_message_that_waits_for_its_streams_window_is_unwritten_until_it_has_room() {
    let (sender, taker) = start(FLOOD, "sender", "taker", Settings::default()).await;
    let id = full(&sender).await;
    while taker.journal(peer(id)).is_some() {
        idle().await;
    }
    assert!(!sender.has_unwritten(id));
}

#[tokio::test(start_paused = true)]
async fn an_abandoned_conversation_is_reset_though_a_write_waits() {
    let (sender, taker) = start(FLOOD, "sender", "taker", Settings::default()).await;
    let id = full(&sender).await;
    sender.abandon(id).expect("abandon");
    // The taker, which reads nothing more, is told all the same.
    within(taker.until(|engine| !engine.is_open(peer(id)))).await;
    while sender.journal(id).is_some() {}
    within(sender.until(|engine| engine.kind_of(id).is_none())).await;
}

#[tokio::test(start_paused = true)]
async fn a_cancel_waits_only_for_the_frame_being_written() {
    let (sender, taker) = start(FLOOD, "sender", "taker", Settings::default()).await;
    let id = full(&sender).await;
    // Much more is waiting than the stream's window holds.
    for _ in 0..500 {
        sender.send(id, "Item", vec![vec![7; 16384]]).expect("Item");
    }
    sender.cancel(id, b"enough".to_vec()).expect("cancel");
    let mut taken = 0;
    within(async {
        while taker.is_open(peer(id)) {
            while taker.journal(peer(id)).is_some() {
                taken += 1;
            }
            idle().await;
        }
    })
    .await;
    assert!(taken < 70, "{taken} messages came before the cancel");
}

const ASKS: &str = "\
kind ask = asker:Ask answering
answering = answerer:Answer
limit ask 40
kind news = asker:Start telling
telling = answerer:Item(x bytes 1000) telling / answerer:Last
limit news 1
";

/// So what each task does for a change follows from the change, and not from what is open.
#[tokio::test(start_paused = true)]
async fn a_change_in_one_conversation_tells_of_no_other() {
    let (asker, answerer) = start(ASKS, "asker", "answerer", Settings::default()).await;
    asker.follow();
    for _ in 0..20 {
        asker.open("ask", "Ask", vec![]).expect("open");
    }
    let news = asker.open("news", "Start", vec![]).expect("open");
    idle().await;
    assert_eq!(asker.take_changed().len(), 21);

    answerer
        .send(peer(news), "Item", vec![vec![0; 1000]])
        .expect("send");
    idle().await;
    assert_eq!(asker.take_changed().into_iter().collect::<Vec<_>>(), [news]);
    idle().await;
    assert!(asker.take_changed().is_empty());
}

/// Each conversation that stops counting lets one in, and closing lets the rest know.
#[tokio::test(start_paused = true)]
async fn openings_that_wait_for_room_each_get_it_in_turn() {
    let text = "kind ask = asker:Ask answering\nanswering = answerer:Answer\nlimit ask 2\n";
    let (asker, answerer) = start(text, "asker", "answerer", Settings::default()).await;
    let (asker, opened) = (std::sync::Arc::new(asker), tokio::sync::mpsc::channel(100));
    let (told, mut opened) = opened;
    for _ in 0..12 {
        let (asker, told) = (asker.clone(), told.clone());
        tokio::spawn(async move {
            let open = || match asker.open("ask", "Ask", vec![]) {
                Err(Refusal::AtLimit(_)) => None,
                opened => Some(opened),
            };
            let _ = told.send(asker.when_room("ask", open).await).await;
        });
    }
    for _ in 0..10 {
        let id = within(opened.recv()).await.expect("told").expect("opened");
        idle().await;
        while answerer.journal(peer(id)).is_some() {}
        answerer.send(peer(id), "Answer", vec![]).expect("answer");
        while answerer.journal(peer(id)).is_some() {}
        idle().await;
        while asker.journal(id).is_some() {}
        idle().await;
    }
    // Two are open now, and none waits.
    for _ in 0..2 {
        within(opened.recv()).await.expect("told").expect("opened");
    }
    let waits = asker.when_room("ask", || match asker.open("ask", "Ask", vec![]) {
        Err(Refusal::AtLimit(_)) => None,
        opened => Some(opened),
    });
    let (refused, ()) = within(async {
        tokio::join!(waits, async {
            idle().await;
            asker.close();
        })
    })
    .await;
    assert_eq!(refused, Err(Refusal::Closed));
}
