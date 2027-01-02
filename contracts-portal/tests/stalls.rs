// SPDX-License-Identifier: BUSL-1.1
//! Sessions that stalled, or held what they should have let go, because a task was not told
//! of a change. Each test runs on one thread with Tokio's clock paused, which nothing under test
//! reads, so a timeout fires only when every task waits and what is awaited cannot happen.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::wire::{encode, longest_frame};
use contracts::{ConversationId, Frame, Refusal, SessionViolation, Who};
use contracts_portal::memory::{Memory, MemoryStream, lose, pair};
use contracts_portal::{Contracted, Ended, Session, Stream};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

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
async fn a_cancel_waits_only_for_what_is_being_written() {
    let (sender, taker) = start(FLOOD, "sender", "taker", Settings::default()).await;
    // Much more is waiting than the stream's window holds, some of it before anything was written.
    let id = sender
        .open("flood", "Item", vec![vec![7; 16384]])
        .expect("open");
    for _ in 0..500 {
        sender.send(id, "Item", vec![vec![7; 16384]]).expect("Item");
    }
    idle().await;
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
    let (asker, opened) = (Arc::new(asker), tokio::sync::mpsc::channel(100));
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

const ONE_ASK: &str = "\
kind ask = asker:Ask(x bytes 4) answering
answering = answerer:Answer
limit ask 1
";

/// Opens an `ask` once there is room.
async fn ask(asker: &Contracted<Memory>, bytes: usize) -> Result<ConversationId, Refusal> {
    let open = || match asker.open("ask", "Ask", vec![vec![0; bytes]]) {
        Err(Refusal::AtLimit(_)) => None,
        opened => Some(opened),
    };
    asker.when_room("ask", open).await
}

/// Answers the conversation, and lets both sides let go of it.
async fn answer(asker: &Contracted<Memory>, answerer: &Contracted<Memory>, id: ConversationId) {
    answerer.send(peer(id), "Answer", vec![]).expect("answer");
    while answerer.journal(peer(id)).is_some() {}
    idle().await;
    while asker.journal(id).is_some() {}
    idle().await;
}

#[tokio::test(start_paused = true)]
async fn room_that_one_opening_has_no_use_for_goes_to_another() {
    let (asker, answerer) = start(ONE_ASK, "asker", "answerer", Settings::default()).await;
    let asker = Arc::new(asker);
    let id = asker.open("ask", "Ask", vec![vec![1]]).expect("open");
    let mut waiting = Vec::new();
    // The first to wait has a value past its size.
    for bytes in [9, 1] {
        idle().await;
        let asker = asker.clone();
        waiting.push(tokio::spawn(async move { ask(&asker, bytes).await }));
    }
    idle().await;
    answer(&asker, &answerer, id).await;
    let opened = within(waiting.pop().expect("two")).await.expect("ran");
    opened.expect("the room is there");
    let refused = within(waiting.pop().expect("two")).await.expect("ran");
    assert!(matches!(refused, Err(Refusal::OpeningDoesNotMatch { .. })));
}

#[tokio::test(start_paused = true)]
async fn an_opening_that_is_not_polled_does_not_keep_the_room() {
    let (asker, answerer) = start(ONE_ASK, "asker", "answerer", Settings::default()).await;
    let id = asker.open("ask", "Ask", vec![vec![1]]).expect("open");
    let mut held = std::pin::pin!(ask(&asker, 1));
    tokio::select! { biased; _ = &mut held => panic!("no room"), () = idle() => {} }
    let (opened, ()) =
        within(async { tokio::join!(ask(&asker, 1), answer(&asker, &answerer, id)) }).await;
    opened.expect("the room is there");
}

#[tokio::test(start_paused = true)]
async fn openings_that_wait_are_told_when_there_are_no_more_streams() {
    let settings = Settings {
        stream_total: 3,
        ..Settings::default()
    };
    let (asker, answerer) = start(ONE_ASK, "asker", "answerer", settings).await;
    let asker = Arc::new(asker);
    let waiting: Vec<_> = (0..6)
        .map(|_| {
            let asker = asker.clone();
            tokio::spawn(async move { ask(&asker, 1).await })
        })
        .collect();
    for number in 0..2 {
        idle().await;
        let opener = Who::Me;
        answer(&asker, &answerer, ConversationId { opener, number }).await;
    }
    let mut opened = 0;
    for waiting in waiting {
        match within(waiting).await.expect("ran") {
            Ok(_) => opened += 1,
            Err(refusal) => assert_eq!(refusal, Refusal::OutOfStreams),
        }
    }
    assert_eq!(opened, 2);
}

#[tokio::test(start_paused = true)]
async fn a_frame_longer_than_any_may_be_is_refused_before_it_comes() {
    for over in [0, 1] {
        let compiled = contracts::check::notation::compile(ONE_RUN).expect("contract");
        let side = compiled.side("rescue").expect("rescue");
        let contract = compiled.into_contract();
        let length = longest_frame(&contract) + over;
        let (a, raw) = pair();
        let rescue = Contracted::start_with(a, contract, side, &Settings::default())
            .await
            .expect("start");
        let _control = raw.open_stream().await.expect("control");
        let mut stream = raw.open_stream().await.expect("a stream");
        // Only how long the frame is, in three bytes, which are counted too.
        let body = length - 3;
        let bytes = [body | 0x80, body >> 7 | 0x80, body >> 14].map(|n| n.to_le_bytes()[0]);
        stream.write_all(&bytes).await.expect("write");
        idle().await;
        let opener = Who::Peer;
        let unread = SessionViolation::NotOpened(ConversationId { opener, number: 0 });
        let found = if over == 0 { vec![] } else { vec![unread] };
        assert_eq!(rescue.violations(), found);
    }
}

#[tokio::test(start_paused = true)]
async fn a_first_frame_that_ends_the_session_is_answered_at_once() {
    for opens in [None, Some("other".to_owned())] {
        let compiled = contracts::check::notation::compile(ONE_RUN).expect("contract");
        let side = compiled.side("rescue").expect("side");
        let (a, raw) = pair();
        let rescue =
            Contracted::start_with(a, compiled.into_contract(), side, &Settings::default())
                .await
                .expect("start");
        let _control = raw.open_stream().await.expect("control");
        let mut stream = raw.open_stream().await.expect("stream");
        let mut bytes = Vec::new();
        let frame = Frame::Message {
            opens,
            label: "Run".into(),
            lengths: vec![],
        };
        encode(&frame, &mut bytes);
        stream.write_all(&bytes).await.expect("write");
        let mut theirs = within(raw.accept_stream()).await.expect("their control");
        let mut said = [0; 2];
        within(theirs.read_exact(&mut said)).await.expect("Fatal");
        let mut fatal = Vec::new();
        encode(&Frame::Fatal, &mut fatal);
        assert_eq!(said[..], fatal[..]);
        assert!(rescue.is_finished());
    }
}

/// A reset can come between a side's taking a frame to send and its writing it. The conversation's
/// stream, which is let go of, is not opened again. One session in some tens meets the race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reset_that_meets_a_send_opens_no_second_stream() {
    let text = "\
kind feed = feeder:Start going
going = feeder:Item going / feeder:Last ending
ending = taker:Done
limit feed 4
";
    for _ in 0..400 {
        let (feeder, taker) = start(text, "feeder", "taker", Settings::default()).await;
        let (feeder, taker) = (Arc::new(feeder), Arc::new(taker));
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let id = feeder.open("feed", "Start", vec![]).expect("open");
            let sends = feeder.clone();
            tasks.push(tokio::spawn(async move {
                while sends.send(id, "Item", vec![]).is_ok() {
                    tokio::task::yield_now().await;
                }
            }));
            let resets = taker.clone();
            tasks.push(tokio::spawn(async move {
                resets.until(|engine| engine.is_open(peer(id))).await;
                for _ in 0..3 {
                    while resets.journal(peer(id)).is_some() {}
                    tokio::task::yield_now().await;
                }
                let _ = resets.abandon(peer(id));
            }));
        }
        for task in tasks {
            let _ = tokio::time::timeout(Duration::from_secs(60), task)
                .await
                .expect("ends");
        }
        assert_eq!((feeder.violations(), taker.violations()), (vec![], vec![]));
    }
}

/// `Memory`, whose streams count how often they are read from.
struct Counting(Memory, Arc<AtomicUsize>);
struct CountingStream(MemoryStream, Arc<AtomicUsize>);

impl Session for Counting {
    type Stream = CountingStream;

    async fn open_stream(&self) -> std::io::Result<CountingStream> {
        Ok(CountingStream(self.0.open_stream().await?, self.1.clone()))
    }

    async fn accept_stream(&self) -> Option<CountingStream> {
        let stream = self.0.accept_stream().await?;
        Some(CountingStream(stream, self.1.clone()))
    }

    fn close(&self) {
        self.0.close();
    }

    fn started(&self) -> impl Future<Output = Result<(), portal::NotStarted>> + Send + 'static {
        self.0.started()
    }

    fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        self.0.ended()
    }
}

impl Stream for CountingStream {
    fn number(&self) -> u64 {
        self.0.number()
    }

    fn reset(&self, code: u64) {
        self.0.reset(code);
    }

    fn reset_by_peer(&self) -> Option<u64> {
        self.0.reset_by_peer()
    }

    fn done(&self) -> impl Future<Output = ()> + Send + 'static {
        self.0.done()
    }

    fn close(self) -> impl Future<Output = Ended> + Send + 'static {
        self.0.close()
    }
}

impl AsyncRead for CountingStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Pin::new(&mut self.0).poll_read(context, out)
    }
}

impl AsyncWrite for CountingStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_has_only_its_own_stream_read() {
    let compiled = contracts::check::notation::compile(ASKS).expect("contract");
    let sides = ["asker", "answerer"].map(|side| compiled.side(side).expect("side"));
    let contract = compiled.into_contract();
    let (a, b) = pair();
    let reads = Arc::new(AtomicUsize::new(0));
    let (settings, counting) = (Settings::default(), Counting(a, reads.clone()));
    let asker = Contracted::start_with(counting, contract.clone(), sides[0], &settings)
        .await
        .expect("start");
    let answerer = Contracted::start_with(b, contract, sides[1], &settings)
        .await
        .expect("start");
    for _ in 0..40 {
        asker.open("ask", "Ask", vec![]).expect("open");
    }
    let news = asker.open("news", "Start", vec![]).expect("open");
    idle().await;
    reads.store(0, Ordering::SeqCst);
    answerer
        .send(peer(news), "Item", vec![vec![0; 1000]])
        .expect("send");
    idle().await;
    let reads = reads.load(Ordering::SeqCst);
    assert!((1..15).contains(&reads), "{reads} reads for one message");
}

#[tokio::test(start_paused = true)]
async fn what_is_refused_wakes_no_one() {
    let text = "\
kind feed = asker:Start telling
telling = teller:Item telling / teller:Last
limit feed 1
pace feed teller 2
";
    let (asker, teller) = start(text, "asker", "teller", Settings::default()).await;
    let id = asker.open("feed", "Start", vec![]).expect("open");
    idle().await;
    while teller.send(peer(id), "Item", vec![]).is_ok() {}
    idle().await;
    let mut changes = teller.subscribe();
    let refused = [
        teller.send(peer(id), "Item", vec![]),
        teller.cancel(peer(id), vec![]),
        teller.open("feed", "Start", vec![]).map(|_| ()),
    ];
    assert!(refused.iter().all(Result::is_err), "{refused:?}");
    assert!(!changes.has_changed().expect("it runs"));
    // Credit does.
    while asker.journal(id).is_some() {}
    within(changes.changed()).await.expect("it runs");
}

/// The session ends for `side` too, though nothing more is said on it.
async fn ends(side: &Memory) {
    let ended = tokio::time::timeout(Duration::from_secs(3600), side.ended()).await;
    assert!(ended.is_ok(), "{} streams are open", side.open_streams());
}

const NOTES: &str = "\
kind note = a:Note
kind ask = b:Ask answering
answering = a:Answer
limit note 4
limit ask 4
";

/// The two sides of [`NOTES`], and a handle on their session.
async fn noting(first: &str, second: &str) -> (Contracted<Memory>, Contracted<Memory>, Memory) {
    let (p, q) = start(NOTES, first, second, Settings::default()).await;
    let session = p.session().handle();
    (p, q, session)
}

/// One side of [`NOTES`], and its peer's end of the session, for a peer that keeps to no contract.
async fn noting_with(side: &str) -> (Contracted<Memory>, Memory) {
    let compiled = contracts::check::notation::compile(NOTES).expect("contract");
    let side = compiled.side(side).expect("side");
    let (a, b) = pair();
    let settings = Settings::default();
    let side = Contracted::start_with(a, compiled.into_contract(), side, &settings).await;
    (side.expect("start"), b)
}

fn encoded(frame: &Frame) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode(frame, &mut bytes);
    bytes
}

/// Neither side holds a conversation for the other's stream, whose first frame is the violation.
#[tokio::test(start_paused = true)]
async fn a_session_whose_members_hold_the_same_side_ends() {
    let (p, q, session) = noting("a", "a").await;
    for side in [&p, &q] {
        let id = side.open("note", "Note", vec![]).expect("open");
        while side.journal(id).is_some() {}
    }
    idle().await;
    assert!(!p.violations().is_empty() && !q.violations().is_empty());
    ends(&session).await;
}

#[tokio::test(start_paused = true)]
async fn a_note_that_arrives_after_the_session_was_violated_does_not_hold_it() {
    let (side, peer) = noting_with("b").await;
    let mut control = peer.open_stream().await.expect("a stream");
    let mut note = peer.open_stream().await.expect("a stream");
    idle().await;
    control
        .write_all(&encoded(&Frame::Fatal))
        .await
        .expect("written");
    tokio::spawn(control.close());
    tokio::spawn(peer.accept_stream().await.expect("a stream").close());
    peer.close();
    idle().await;
    assert!(side.is_finished());
    let opening = Frame::Message {
        opens: Some("note".into()),
        label: "Note".into(),
        lengths: vec![],
    };
    let _ = note.write_all(&encoded(&opening)).await;
    tokio::spawn(note.close());
    ends(&peer).await;
}

#[tokio::test(start_paused = true)]
async fn a_control_stream_reset_before_its_close_is_a_violation_of_the_session() {
    let (side, peer) = noting_with("b").await;
    let control = peer.open_stream().await.expect("a stream");
    idle().await;
    control.reset(0);
    idle().await;
    assert_eq!(
        side.violations(),
        [SessionViolation::ControlEndedBeforeClose]
    );
    assert!(side.is_finished());
}

/// What was said is heard, whether or not the side was closed before it was dropped.
#[tokio::test(start_paused = true)]
async fn a_side_that_is_dropped_says_what_it_said_and_ends_the_session() {
    for closed in [false, true] {
        let (p, q, session) = noting("a", "b").await;
        let id = p.open("note", "Note", vec![]).expect("open");
        if closed {
            p.close();
        }
        drop(p);
        idle().await;
        assert!(q.journal(peer(id)).is_some(), "the note arrives");
        q.close();
        ends(&session).await;
    }
}

/// No one can answer once the side is dropped, before or after it was asked.
#[tokio::test(start_paused = true)]
async fn what_a_dropped_side_was_asked_ends() {
    let (p, q, session) = noting("a", "b").await;
    let before = q.open("ask", "Ask", vec![]).expect("open");
    idle().await;
    drop(p);
    let after = q.open("ask", "Ask", vec![]).expect("open");
    idle().await;
    for id in [before, after] {
        assert!(!q.is_open(id));
        while q.journal(id).is_some() {}
    }
    q.close();
    ends(&session).await;
}

/// Streams that arrive as the session is lost are let go, whichever is seen first.
#[test]
fn no_task_outlives_a_session_that_is_lost_as_streams_arrive() {
    for _ in 0..100 {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let (side, peer) = noting_with("b").await;
            for _ in 0..20 {
                peer.open_stream().await.expect("a stream");
            }
            lose(&peer);
            drop(side);
            let tasks = tokio::runtime::Handle::current().metrics();
            let gone = async {
                while tasks.num_alive_tasks() > 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            };
            let gone = tokio::time::timeout(Duration::from_secs(5), gone).await;
            assert!(gone.is_ok(), "a task is left");
        });
    }
}

/// Each side resets the streams of the conversations that it holds.
#[tokio::test(start_paused = true)]
async fn a_violation_of_the_session_ends_it_with_conversations_open() {
    let (side, peer) = noting_with("b").await;
    let mut control = peer.open_stream().await.expect("a stream");
    side.open("ask", "Ask", vec![]).expect("open");
    idle().await;
    let credit = Frame::Credit { total: 1 };
    control.write_all(&encoded(&credit)).await.expect("written");
    idle().await;
    assert!(side.is_finished());
    for number in 1..=2 {
        let stream = peer.accept_stream().await.expect("a stream");
        assert_eq!(stream.reset_by_peer().is_some(), number == 2);
        tokio::spawn(stream.close());
    }
    tokio::spawn(control.close());
    peer.close();
    ends(&peer).await;
}

/// It learns of what settles, which no one is left to take.
#[tokio::test(start_paused = true)]
async fn a_side_that_is_dropped_lets_go_of_what_settled() {
    let (p, q, session) = noting("a", "b").await;
    p.learn_settled("note").expect("a kind");
    let id = p.open("note", "Note", vec![]).expect("open");
    drop(p);
    idle().await;
    while q.journal(peer(id)).is_some() {}
    q.close();
    ends(&session).await;
}
