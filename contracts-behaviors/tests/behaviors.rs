// SPDX-License-Identifier: BUSL-1.1
//! What `design/behaviors.md` promises, shown: two sides, each bound and run over one session in
//! memory.
//!
//! Each test runs on one thread with Tokio's clock paused, and nothing under test reads the
//! clock. The paused clock moves only when every task is waiting, so waiting on it is waiting
//! for the sides to have nothing left to do ([`idle`]), and a timeout fires only when what is
//! awaited can no longer happen ([`within`]). What a test needs to happen in an order, it
//! orders with gates the test opens, not with time.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::check::notation::{self, Compiled};
use contracts_behaviors::{
    Answer, Bindings, End, Failed, Message, Running, Selection, Source, Taken, Trigger, Unbound,
    Who, Window,
};
use contracts_portal::Contracted;
use contracts_portal::memory::{Memory, lose, pair};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::timeout;

/// A feed the asker starts with how many items it wants, which the feeder sends, paced.
const FEED: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 4) items / feeder:Done
limit feed 2
pace feed feeder 2
cancel feed asker 16
";

/// As `FEED`, where the feeder may cancel and the asker may not.
const FEED_FEEDER_CANCELS: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 4) items / feeder:Done
limit feed 2
cancel feed feeder 16
";

/// How many are sent for one to meet the race, which one in some hundreds does.
const NOTES: u32 = 10_000;

fn compile(text: &str) -> Compiled {
    notation::compile(text).expect("contract")
}

/// Starts the asker and the feeder over one session, each with its bindings.
async fn run<A, F>(
    text: &str,
    bind_asker: impl FnOnce(&mut Bindings<A>, &Compiled),
    bind_feeder: impl FnOnce(&mut Bindings<F>, &Compiled),
) -> (Running<Memory, A>, Running<Memory, F>, Memory)
where
    A: Default + Send + Sync + 'static,
    F: Default + Send + Sync + 'static,
{
    let compiled = compile(text);
    let contract = compiled.contract().clone();
    let (asker_side, feeder_side) = (
        compiled.side("asker").expect("asker"),
        compiled.side("feeder").expect("feeder"),
    );
    let mut asker = Bindings::new(&contract, asker_side);
    bind_asker(&mut asker, &compiled);
    let mut feeder = Bindings::new(&contract, feeder_side);
    bind_feeder(&mut feeder, &compiled);
    let (a, b) = pair();
    let observer = a.handle();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), asker_side, &settings)
        .await
        .expect("asker");
    let b = Contracted::start_with(b, contract, feeder_side, &settings)
        .await
        .expect("feeder");
    (
        asker.run(a).expect("complete"),
        feeder.run(b).expect("complete"),
        observer,
    )
}

/// Sends the items the conversation's start asked for, then `Done`, counting how often it is
/// asked; a count of 0 is never answered.
struct Feeder {
    left: u8,
    asked: Arc<AtomicUsize>,
}

impl Source for Feeder {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async move {
            self.asked.fetch_add(1, Ordering::SeqCst);
            if self.left == 0 {
                return Ok(Message::new("Done", vec![]));
            }
            self.left -= 1;
            Ok(Message::new("Item", vec![vec![self.left]]))
        })
    }
}

fn start(count: u8) -> Message {
    Message::new("Start", vec![vec![count]])
}

/// Binds the feeder's source, counting the sources made and the times they are asked.
fn feeds(
    made: &Arc<AtomicUsize>,
    asked: &Arc<AtomicUsize>,
) -> impl FnOnce(&mut Bindings<()>, &Compiled) {
    let (made, asked) = (made.clone(), asked.clone());
    move |bindings, compiled| {
        let items = compiled.state("feed", "items").expect("items");
        bindings.source("feed", &[items], move |_, start: Message| {
            made.fetch_add(1, Ordering::SeqCst);
            Feeder {
                left: start.values[0][0],
                asked: asked.clone(),
            }
        });
    }
}

/// Awaits `what`, failing if every task comes to wait and it has not happened: the clock is
/// paused, so the timeout fires only then.
async fn within<T>(what: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(3600), what)
        .await
        .expect("happens before every task waits")
}

/// Returns once no task can go on: the sides have done all they can until something outside
/// them, such as a gate, changes.
async fn idle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

#[tokio::test(start_paused = true)]
async fn behaviors_start_for_each_message_and_a_source_is_made_once_for_its_states() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let (on_item, on_done) = (events.clone(), events.clone());
            bindings
                .on("feed", "Item", move |_, m| {
                    let _ = on_item.send(format!("Item {}", m.values[0][0]));
                    async {}
                })
                .on("feed", "Done", move |_, _| {
                    let _ = on_done.send("Done".to_owned());
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(3), ()).expect("open");
    let mut got = Vec::new();
    while got.last().is_none_or(|last| last != "Done") {
        got.push(within(seen.recv()).await.expect("an event"));
    }
    assert_eq!(got, ["Item 2", "Item 1", "Item 0", "Done"]);
    assert_eq!(made.load(Ordering::SeqCst), 1, "one source for the loop");
    assert_eq!(asked.load(Ordering::SeqCst), 4);
}

#[tokio::test(start_paused = true)]
async fn a_behavior_that_does_not_return_or_fails_leaves_its_conversation_to_its_end() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            bindings
                .on("feed", "Item", |_, m| async move {
                    if m.values[0][0] == 1 {
                        panic!("a behavior that fails");
                    }
                    std::future::pending::<()>().await;
                })
                .on_end("feed", move |_, end| {
                    let _ = ends.send(end);
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(3), ()).expect("open");
    assert_eq!(
        within(ended.recv()).await,
        Some(End::Finished(Message::new("Done", vec![])))
    );
}

#[tokio::test(start_paused = true)]
async fn a_source_is_asked_as_credit_returns_when_the_peers_work_finishes() {
    let (made, asked) = (Arc::default(), Arc::default());
    let work = Arc::new(Semaphore::new(0));
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let work = work.clone();
            bindings.on_returning_credit("feed", "Item", move |_, _| {
                let work = work.clone();
                async move {
                    work.acquire().await.expect("open").forget();
                }
            });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(5), ()).expect("open");
    // The window is two messages: the feeder is asked for two, and then waits.
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    work.add_permits(1);
    idle().await;
    assert_eq!(
        asked.load(Ordering::SeqCst),
        3,
        "one more, for the work done"
    );
    work.add_permits(10);
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 6, "five items and Done");
}

#[tokio::test(start_paused = true)]
async fn bindings_missing_a_source_are_refused_naming_the_state() {
    let compiled = compile(FEED);
    let items = compiled.state("feed", "items").expect("items");
    let feeder = Bindings::<()>::new(
        compiled.contract(),
        compiled.side("feeder").expect("feeder"),
    );
    let (_, b) = pair();
    let side = Contracted::start_with(
        b,
        compiled.contract().clone(),
        compiled.side("feeder").expect("feeder"),
        &Settings::default(),
    )
    .await
    .expect("feeder");
    assert_eq!(
        feeder.run(side).err(),
        Some(vec![Unbound::NoSource {
            kind: "feed".into(),
            state: items
        }])
    );

    let mut asker =
        Bindings::<()>::new(compiled.contract(), compiled.side("asker").expect("asker"));
    asker.on("feed", "Start", |_, _| async {});
    let (a, _) = pair();
    let side = Contracted::start_with(
        a,
        compiled.contract().clone(),
        compiled.side("asker").expect("asker"),
        &Settings::default(),
    )
    .await
    .expect("asker");
    assert_eq!(
        asker.run(side).err(),
        Some(vec![Unbound::NotThePeers {
            kind: "feed".into(),
            label: "Start".into()
        },])
    );
}

/// A source that fails at once.
struct Failing;

impl Source for Failing {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async {
            Err(Failed {
                reason: b"disk gone".to_vec(),
            })
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_source_that_fails_ends_its_conversation_as_a_cancellation_or_a_violation() {
    for (text, expected) in [
        (
            FEED_FEEDER_CANCELS,
            End::Cancelled {
                by: Who::Peer,
                reason: b"disk gone".to_vec(),
            },
        ),
        (
            FEED,
            End::Violation {
                found_by: Who::Peer,
            },
        ),
    ] {
        let (ends, mut ended) = mpsc::unbounded_channel();
        let (asker, _feeder, _) = run(
            text,
            |bindings: &mut Bindings<()>, _| {
                bindings.on_end("feed", move |_, end| {
                    let _ = ends.send(end);
                    async {}
                });
            },
            |bindings: &mut Bindings<()>, compiled| {
                let items = compiled.state("feed", "items").expect("items");
                bindings.source("feed", &[items], |_, _| Failing);
            },
        )
        .await;
        asker.open("feed", start(1), ()).expect("open");
        assert_eq!(within(ended.recv()).await, Some(expected));
    }
}

#[tokio::test(start_paused = true)]
async fn a_source_that_does_not_answer_holds_back_its_own_conversation_only() {
    struct Silent;
    impl Source for Silent {
        fn next(&mut self, _state: usize) -> Answer<'_> {
            Box::pin(std::future::pending())
        }
    }
    let asked = Arc::new(AtomicUsize::new(0));
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<u8>, _| {
            bindings.on_end("feed", move |which, end| {
                let _ = ends.send((*which, end));
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            let asked = asked.clone();
            bindings.source(
                "feed",
                &[items],
                move |_, start: Message| -> Box<dyn Source> {
                    match start.values[0][0] {
                        0 => Box::new(Silent),
                        left => Box::new(Feeder {
                            left,
                            asked: asked.clone(),
                        }),
                    }
                },
            );
        },
    )
    .await;
    asker
        .open("feed", start(0), 0)
        .expect("open the silent one");
    asker.open("feed", start(2), 1).expect("open the other");
    let (which, end) = within(ended.recv()).await.expect("an end");
    assert_eq!(which, 1);
    assert!(matches!(end, End::Finished(_)));
}

#[tokio::test(start_paused = true)]
async fn ends_and_settling_start_what_is_bound_to_them() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let (asker, _feeder, observer) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let ends = events.clone();
            bindings.on_end("feed", move |_, end| {
                let _ = ends.send(format!("asker {end:?}"));
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            feeds(&made, &asked)(bindings, compiled);
            let settled = events.clone();
            bindings.on_settled("feed", move |_| {
                let _ = settled.send("feeder settled".to_owned());
                async {}
            });
        },
    )
    .await;
    // Finished, then settled once the asker has taken the end.
    asker.open("feed", start(1), ()).expect("open");
    assert!(
        within(seen.recv())
            .await
            .expect("an end")
            .starts_with("asker Finished")
    );
    assert_eq!(within(seen.recv()).await.as_deref(), Some("feeder settled"));

    // Cancelled by the asker: its stream ends without a reset, so it settles too.
    let id = asker.open("feed", start(100), ()).expect("open");
    asker.cancel(id, b"enough".to_vec()).expect("cancel");
    let mut got = vec![
        within(seen.recv()).await.expect("an event"),
        within(seen.recv()).await.expect("an event"),
    ];
    got.sort();
    assert_eq!(
        got,
        [
            "asker Cancelled { by: Me, reason: [101, 110, 111, 117, 103, 104] }",
            "feeder settled"
        ]
    );

    // Lost: it ends as lost, and does not settle.
    asker.open("feed", start(255), ()).expect("open");
    lose(&observer);
    assert_eq!(within(seen.recv()).await.as_deref(), Some("asker Lost"));
    idle().await;
    assert!(seen.try_recv().is_err(), "nothing settles");
}

/// What the asker keeps for a conversation: where its items go.
#[derive(Default)]
struct Destination(Option<mpsc::UnboundedSender<u8>>);

#[tokio::test(start_paused = true)]
async fn each_binding_of_a_conversation_reads_its_context() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<Destination>, _| {
            bindings.on("feed", "Item", |to: Arc<Destination>, m| {
                if let Some(to) = &to.0 {
                    let _ = to.send(m.values[0][0]);
                }
                async {}
            });
        },
        feeds(&made, &asked),
    )
    .await;
    let (first, mut first_items) = mpsc::unbounded_channel();
    let (second, mut second_items) = mpsc::unbounded_channel();
    asker
        .open("feed", start(2), Destination(Some(first)))
        .expect("open");
    asker
        .open("feed", start(1), Destination(Some(second)))
        .expect("open");
    assert_eq!(within(first_items.recv()).await, Some(1));
    assert_eq!(within(first_items.recv()).await, Some(0));
    assert_eq!(within(second_items.recv()).await, Some(0));
}

/// Binds the asker's `Item` to say when it starts, wait for its gate, which the test opens,
/// and say when it finishes.
fn gated(
    in_order: bool,
    events: mpsc::UnboundedSender<String>,
    gates: Arc<[Semaphore; 3]>,
) -> impl FnOnce(&mut Bindings<()>, &Compiled) {
    move |bindings, _| {
        if in_order {
            bindings.in_order("feed");
        }
        bindings.on("feed", "Item", move |_, m| {
            let (events, gates) = (events.clone(), gates.clone());
            async move {
                let left = m.values[0][0];
                let _ = events.send(format!("start {left}"));
                gates[usize::from(left)]
                    .acquire()
                    .await
                    .expect("open")
                    .forget();
                let _ = events.send(format!("finish {left}"));
            }
        });
    }
}

/// What has happened by the time the sides have nothing left to do.
async fn so_far(seen: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    idle().await;
    let mut got = Vec::new();
    while let Ok(event) = seen.try_recv() {
        got.push(event);
    }
    got
}

#[tokio::test(start_paused = true)]
async fn a_kind_taken_in_order_runs_each_entry_after_the_last_finished() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let gates = Arc::new([const { Semaphore::const_new(0) }; 3]);
    let (asker, _feeder, _) = run(
        FEED,
        gated(true, events, gates.clone()),
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(3), ()).expect("open");
    // The items arrive as 2, 1, 0. The first holds the rest back, even with their gates open.
    assert_eq!(so_far(&mut seen).await, ["start 2"]);
    gates[0].add_permits(1);
    gates[1].add_permits(1);
    assert_eq!(so_far(&mut seen).await, Vec::<String>::new());
    gates[2].add_permits(1);
    assert_eq!(
        so_far(&mut seen).await,
        ["finish 2", "start 1", "finish 1", "start 0", "finish 0"]
    );

    // The same bindings, taken as entries arrive: every item starts at once, and each finishes
    // when its gate opens.
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let gates = Arc::new([const { Semaphore::const_new(0) }; 3]);
    let (asker, _feeder, _) = run(
        FEED,
        gated(false, events, gates.clone()),
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(3), ()).expect("open");
    assert_eq!(so_far(&mut seen).await, ["start 2", "start 1", "start 0"]);
    gates[0].add_permits(1);
    assert_eq!(so_far(&mut seen).await, ["finish 0"]);
}

#[tokio::test(start_paused = true)]
async fn a_kind_taken_in_order_holds_the_peer_while_a_behavior_runs() {
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            bindings
                .in_order("feed")
                .on("feed", "Item", |_, _| std::future::pending::<()>())
                .on_end("feed", move |_, end| {
                    let _ = ends.send(end);
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    let id = asker.open("feed", start(10), ()).expect("open");
    // The first item's behavior never finishes, so the second is not taken. Taking the first
    // returned its credit, so the feeder is asked for one beyond its window of two, and no more.
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 3);

    // A conversation held back can still end.
    asker.cancel(id, b"stop".to_vec()).expect("cancel");
    assert_eq!(
        within(ended.recv()).await,
        Some(End::Cancelled {
            by: Who::Me,
            reason: b"stop".to_vec()
        })
    );
}

#[tokio::test(start_paused = true)]
async fn opening_when_room_waits_for_a_conversation_to_be_let_go() {
    const ONE_AT_A_TIME: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 4) items / feeder:Done
limit feed 1
";
    let (made, asked) = (Arc::default(), Arc::default());
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        ONE_AT_A_TIME,
        |bindings: &mut Bindings<()>, _| {
            bindings.on_end("feed", move |_, end| {
                let _ = ends.send(end);
                async {}
            });
        },
        feeds(&made, &asked),
    )
    .await;
    for _ in 0..5 {
        within(asker.open_when_room("feed", start(1), ()))
            .await
            .expect("room, in time");
        assert!(matches!(within(ended.recv()).await, Some(End::Finished(_))));
    }
}

/// A source that never answers, so its conversation stays open.
struct Silent;

impl Source for Silent {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test(start_paused = true)]
async fn waiting_for_room_in_a_full_kind_lets_the_clock_move() {
    const ONE_AT_A_TIME: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 4) items / feeder:Done
limit feed 1
";
    let (asker, _feeder, _) = run(
        ONE_AT_A_TIME,
        |_: &mut Bindings<()>, _| {},
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            bindings.source("feed", &[items], |_, _| Silent);
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("the first opens");
    // The kind stays full: the wait sleeps until something changes, rather than wake itself
    // on its own refused tries, so the paused clock reaches the timeout.
    let waited = timeout(
        Duration::from_secs(60),
        asker.open_when_room("feed", start(1), ()),
    )
    .await;
    assert!(waited.is_err(), "no room while the first is open");
}

#[tokio::test(start_paused = true)]
async fn in_a_kind_taken_in_order_a_source_waits_for_the_behaviors_before_it() {
    let asked = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Semaphore::new(0));
    let (asker, _feeder, _) = run(
        FEED,
        |_: &mut Bindings<()>, _| {},
        |bindings: &mut Bindings<()>, compiled| {
            let gate = gate.clone();
            bindings.in_order("feed").on("feed", "Start", move |_, _| {
                let gate = gate.clone();
                async move { gate.acquire().await.expect("open").forget() }
            });
            feeds(&Arc::default(), &asked)(bindings, compiled);
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("open");
    // `Start` leads to the feeder's sending state, and its behavior has not finished.
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    gate.add_permits(1);
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 2, "an item, then Done");
}

#[tokio::test(start_paused = true)]
async fn bindings_for_another_contract_are_refused() {
    // A side of a version of the feed in which the feeder cancels, and bindings generated from
    // the one in which the asker does: the same kinds and states, but another contract.
    let running = compile(FEED_FEEDER_CANCELS);
    let generated = compile(FEED);
    let asker = running.side("asker").expect("asker");
    let (a, _) = pair();
    let side = Contracted::start_with(a, running.contract().clone(), asker, &Settings::default())
        .await
        .expect("asker");
    let bindings = Bindings::<()>::new(generated.contract(), asker);
    assert_eq!(bindings.run(side).err(), Some(vec![Unbound::OtherContract]));
}

#[tokio::test(start_paused = true)]
async fn bindings_for_another_side_are_refused() {
    let compiled = compile(FEED);
    let asker = compiled.side("asker").expect("asker");
    let feeder = compiled.side("feeder").expect("feeder");
    let (a, _) = pair();
    let side = Contracted::start_with(a, compiled.contract().clone(), asker, &Settings::default())
        .await
        .expect("asker");
    let mut bindings = Bindings::<()>::new(compiled.contract(), feeder);
    let items = compiled.state("feed", "items").expect("items");
    bindings.source("feed", &[items], |_, _| Failing);
    assert_eq!(bindings.run(side).err(), Some(vec![Unbound::OtherSide]));
}

#[tokio::test(start_paused = true)]
async fn a_behavior_that_panics_before_its_future_stops_nothing_else() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<u8>, _| {
            bindings
                .on("feed", "Item", |which: Arc<u8>, _| {
                    assert!(*which != 0, "a behavior that fails before its future");
                    async {}
                })
                .on_end("feed", move |which, end| {
                    let _ = ends.send((*which, end));
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker
        .open("feed", start(1), 0)
        .expect("open the failing one");
    asker.open("feed", start(1), 1).expect("open the other");
    let mut got = [
        within(ended.recv()).await.expect("an end"),
        within(ended.recv()).await.expect("an end"),
    ];
    got.sort_by_key(|(which, _)| *which);
    assert!(got.iter().all(|(_, end)| matches!(end, End::Finished(_))));
}

#[tokio::test(start_paused = true)]
async fn a_binding_can_open_the_next_conversation() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (ends, mut ended) = mpsc::unbounded_channel();
    let opener: Arc<std::sync::OnceLock<Arc<Running<Memory, u8>>>> = Arc::default();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<u8>, _| {
            let opener = opener.clone();
            bindings.on_end("feed", move |round, _| {
                let _ = ends.send(*round);
                if *round < 3 {
                    let running = opener.get().expect("running").clone();
                    running
                        .open("feed", start(1), *round + 1)
                        .expect("the next");
                }
                async {}
            });
        },
        feeds(&made, &asked),
    )
    .await;
    let asker = Arc::new(asker);
    let _ = opener.set(asker.clone());
    asker.open("feed", start(1), 1).expect("open");
    for round in 1..=3 {
        assert_eq!(within(ended.recv()).await, Some(round));
    }
}

#[tokio::test(start_paused = true)]
async fn a_source_that_panics_while_made_ends_its_own_conversation() {
    let asked = Arc::new(AtomicUsize::new(0));
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED_FEEDER_CANCELS,
        |bindings: &mut Bindings<u8>, _| {
            bindings.on_end("feed", move |which, end| {
                let _ = ends.send((*which, end));
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            let asked = asked.clone();
            bindings.source("feed", &[items], move |_, start: Message| {
                assert!(start.values[0][0] != 0, "a source that cannot be made");
                Feeder {
                    left: start.values[0][0],
                    asked: asked.clone(),
                }
            });
        },
    )
    .await;
    asker
        .open("feed", start(0), 0)
        .expect("open the failing one");
    asker.open("feed", start(1), 1).expect("open the other");
    let mut got = [
        within(ended.recv()).await.expect("an end"),
        within(ended.recv()).await.expect("an end"),
    ];
    got.sort_by_key(|(which, _)| *which);
    assert!(matches!(got[0].1, End::Cancelled { by: Who::Peer, .. }));
    assert!(matches!(got[1].1, End::Finished(_)));
}

#[tokio::test(start_paused = true)]
async fn in_a_kind_taken_in_order_the_end_follows_the_message_before_it() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let (done, end, gate) = (events.clone(), events.clone(), gate.clone());
            bindings
                .in_order("feed")
                .on("feed", "Done", move |_, _| {
                    let (done, gate) = (done.clone(), gate.clone());
                    async move {
                        gate.acquire().await.expect("open").forget();
                        let _ = done.send("Done finished".to_owned());
                    }
                })
                .on_end("feed", move |_, _| {
                    let _ = end.send("end".to_owned());
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(0), ()).expect("open");
    assert_eq!(so_far(&mut seen).await, Vec::<String>::new());
    gate.add_permits(1);
    assert_eq!(so_far(&mut seen).await, ["Done finished", "end"]);
}

/// Binds the asker's `Item` to count the times it starts, which an awaited conversation never
/// does.
fn counts_items(started: &Arc<AtomicUsize>) -> impl FnOnce(&mut Bindings<()>, &Compiled) {
    let started = started.clone();
    move |bindings, _| {
        bindings.on("feed", "Item", move |_, _| {
            started.fetch_add(1, Ordering::SeqCst);
            async {}
        });
    }
}

#[tokio::test(start_paused = true)]
async fn an_action_awaits_the_conversation_it_opened_in_order_and_then_its_end() {
    let (made, asked, started) = (Arc::default(), Arc::default(), Arc::default());
    let (asker, _feeder, _) = run(FEED, counts_items(&started), feeds(&made, &asked)).await;
    let mut feed = asker.open_awaited("feed", start(3), ()).expect("open");
    for left in [2, 1, 0] {
        assert_eq!(
            within(feed.next()).await,
            Taken::Received(Message::new("Item", vec![vec![left]]))
        );
    }
    assert_eq!(
        within(feed.next()).await,
        Taken::Received(Message::new("Done", vec![]))
    );
    let end = Taken::End(End::Finished(Message::new("Done", vec![])));
    assert_eq!(within(feed.next()).await, end);
    assert_eq!(within(feed.next()).await, end, "the end, again");
    assert_eq!(started.load(Ordering::SeqCst), 0, "no behavior started");
}

#[tokio::test(start_paused = true)]
async fn an_entry_an_action_awaits_is_taken_when_it_asks_and_the_rest_when_it_is_dropped() {
    let (made, asked, started) = (
        Arc::default(),
        Arc::<AtomicUsize>::default(),
        Arc::default(),
    );
    let (asker, _feeder, _) = run(FEED, counts_items(&started), feeds(&made, &asked)).await;
    let mut feed = asker.open_awaited("feed", start(10), ()).expect("open");
    // Nothing is taken until the action asks, so the feeder is held to its window of two.
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    // Taking one returns its credit.
    assert!(matches!(within(feed.next()).await, Taken::Received(_)));
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 3);
    // Dropped, the rest are taken, and start nothing.
    drop(feed);
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 11, "ten items, then Done");
    assert_eq!(started.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_awaited_conversation_is_in_order_on_several_threads() {
    let (made, asked, started) = (Arc::default(), Arc::default(), Arc::default());
    let (asker, _feeder, _) = run(FEED, counts_items(&started), feeds(&made, &asked)).await;
    for _ in 0..20 {
        let mut feed = asker
            .open_awaited_when_room("feed", start(100), ())
            .await
            .expect("open");
        let mut got = Vec::new();
        loop {
            let next = timeout(Duration::from_secs(60), feed.next()).await;
            match next.expect("in time") {
                Taken::Received(m) if m.label == "Item" => got.push(m.values[0][0]),
                Taken::Received(_) => {}
                Taken::End(end) => {
                    assert!(matches!(end, End::Finished(_)), "{end:?}");
                    break;
                }
            }
        }
        assert_eq!(got, (0..100).rev().collect::<Vec<u8>>());
    }
}

/// A conversation of one message is over as soon as it arrives, and its stream can be done while
/// another thread is taking that message, its last entry: its behavior has it all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_that_ends_its_conversation_is_not_lost_on_several_threads() {
    let (told, mut heard) = mpsc::unbounded_channel();
    let hears = move |bindings: &mut Bindings<()>, _: &Compiled| {
        bindings.on("note", "Note", move |_, message| {
            let _ = told.send(message.values[0].clone());
            async {}
        });
    };
    let text = "\
kind note = asker:Note(number bytes 4)
kind reply = feeder:Reply
limit note 1
limit reply 1
";
    let (asker, _feeder, _) = run(text, |_: &mut Bindings<()>, _| {}, hears).await;
    for number in 0..NOTES {
        let note = Message::new("Note", vec![number.to_be_bytes().to_vec()]);
        asker.open_when_room("note", note, ()).await.expect("open");
        let came = timeout(Duration::from_secs(10), heard.recv()).await;
        assert_eq!(came.expect("heard"), Some(number.to_be_bytes().to_vec()));
    }
}

#[tokio::test(start_paused = true)]
async fn an_awaited_conversation_returns_credit_where_the_kinds_behaviors_would() {
    // The asker returns `Item`'s credit when its behavior finishes, so the kind's credit is the
    // application's; an awaited conversation has no behavior, and taking returns it.
    let returning = |bindings: &mut Bindings<()>, _: &Compiled| {
        bindings.on_returning_credit("feed", "Item", |_, _| async {});
    };
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let (asker, _feeder, _) = run(FEED, returning, feeds(&made, &asked)).await;
    let mut feed = asker.open_awaited("feed", start(5), ()).expect("open");
    let mut items = 0;
    loop {
        match within(feed.next()).await {
            Taken::Received(m) if m.label == "Item" => items += 1,
            Taken::Received(_) => {}
            Taken::End(end) => {
                assert!(matches!(end, End::Finished(_)), "{end:?}");
                break;
            }
        }
    }
    assert_eq!(items, 5);

    // Dropped unread, the rest are taken, and their credit returns too.
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let (asker, _feeder, _) = run(FEED, returning, feeds(&made, &asked)).await;
    drop(asker.open_awaited("feed", start(5), ()).expect("open"));
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 6, "five items, then Done");
}

#[tokio::test(start_paused = true)]
async fn an_awaited_conversation_held_unread_does_not_keep_the_side_from_finishing() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (asker, _feeder, observer) =
        run(FEED, |_: &mut Bindings<()>, _| {}, feeds(&made, &asked)).await;
    let mut feed = asker.open_awaited("feed", start(100), ()).expect("open");
    idle().await;
    lose(&observer);
    within(asker.finished()).await;
    // What the action had not read waits for it, in order, and then the end.
    assert!(matches!(within(feed.next()).await, Taken::Received(_)));
    while let Taken::Received(_) = within(feed.next()).await {}
    assert_eq!(within(feed.next()).await, Taken::End(End::Lost));
}

#[tokio::test(start_paused = true)]
async fn this_sides_own_messages_in_an_awaited_conversation_go_on_without_the_action() {
    const PUSH: &str = "\
kind push = asker:Start(count bytes 1) more
more = asker:More(x bytes 1) more / asker:Stop
limit push 1
";
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let compiled = compile(PUSH);
    let contract = compiled.contract().clone();
    let side = compiled.side("asker").expect("asker");
    let (a, b) = pair();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), side, &settings)
        .await
        .expect("asker");
    let b = Contracted::start_with(b, contract.clone(), side.other(), &settings)
        .await
        .expect("the other side");
    let mut bindings = Bindings::<()>::new(&contract, side);
    let more = compiled.state("push", "more").expect("more");
    bindings.source("push", &[more], move |_, _| Pushing {
        left: 3,
        asked: counted.clone(),
    });
    let asker = bindings.run(a).expect("complete");
    let _other = Bindings::<()>::new(&contract, side.other())
        .run(b)
        .expect("complete");
    let mut push = asker.open_awaited("push", start(3), ()).expect("open");
    // The action has not asked, and the asker's source is asked all the same.
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 4, "three, then Stop");
    assert!(matches!(
        within(push.next()).await,
        Taken::End(End::Finished(_))
    ));
}

/// Sends `More` until none are left, then `Stop`, counting how often it is asked.
struct Pushing {
    left: u8,
    asked: Arc<AtomicUsize>,
}

impl Source for Pushing {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async move {
            self.asked.fetch_add(1, Ordering::SeqCst);
            if self.left == 0 {
                return Ok(Message::new("Stop", vec![]));
            }
            self.left -= 1;
            Ok(Message::new("More", vec![vec![self.left]]))
        })
    }
}

#[tokio::test(start_paused = true)]
async fn in_a_kind_taken_in_order_settling_follows_the_end() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let (done, end, settled, gate) =
                (events.clone(), events.clone(), events.clone(), gate.clone());
            bindings
                .in_order("feed")
                .on("feed", "Done", move |_, _| {
                    let (done, gate) = (done.clone(), gate.clone());
                    async move {
                        gate.acquire().await.expect("open").forget();
                        let _ = done.send("Done finished".to_owned());
                    }
                })
                .on_end("feed", move |_, _| {
                    let _ = end.send("end".to_owned());
                    async {}
                })
                .on_settled("feed", move |_| {
                    let _ = settled.send("settled".to_owned());
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(0), ()).expect("open");
    assert_eq!(so_far(&mut seen).await, Vec::<String>::new());
    gate.add_permits(1);
    assert_eq!(so_far(&mut seen).await, ["Done finished", "end", "settled"]);
}

/// Fails with a reason of 17 bytes, whose last character straddles the 16th.
struct FailingAtLength(Arc<AtomicUsize>);

impl Source for FailingAtLength {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Err(Failed {
                reason: format!("{}\u{e9}", "a".repeat(15)).into_bytes(),
            })
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_reason_past_its_size_is_cut_at_a_character_and_the_source_is_not_asked_again() {
    let asked = Arc::new(AtomicUsize::new(0));
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED_FEEDER_CANCELS,
        |bindings: &mut Bindings<()>, _| {
            bindings.on_end("feed", move |_, end| {
                let _ = ends.send(end);
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            let asked = asked.clone();
            bindings.source("feed", &[items], move |_, _| FailingAtLength(asked.clone()));
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("open");
    assert_eq!(
        within(ended.recv()).await,
        Some(End::Cancelled {
            by: Who::Peer,
            reason: "a".repeat(15).into_bytes()
        })
    );
    idle().await;
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn settling_waits_for_the_ends_behaviors_to_finish() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (events, mut seen) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let (end, settled, gate) = (events.clone(), events.clone(), gate.clone());
            bindings
                .on_end("feed", move |_, _| {
                    let (end, gate) = (end.clone(), gate.clone());
                    async move {
                        gate.acquire().await.expect("open").forget();
                        let _ = end.send("end finished".to_owned());
                    }
                })
                .on_settled("feed", move |_| {
                    let _ = settled.send("settled".to_owned());
                    async {}
                });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(0), ()).expect("open");
    assert_eq!(so_far(&mut seen).await, Vec::<String>::new());
    gate.add_permits(1);
    assert_eq!(so_far(&mut seen).await, ["end finished", "settled"]);
}

/// A context that says when it is let go.
#[derive(Default)]
struct Watched(Option<mpsc::UnboundedSender<&'static str>>);

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(to) = &self.0 {
            let _ = to.send("let go");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_context_waiting_to_settle_is_let_go_once_the_session_is_lost() {
    let (made, asked) = (Arc::default(), Arc::default());
    let gate = Arc::new(Semaphore::new(0));
    let held = gate.clone();
    let (asker, _feeder, observer) = run(
        FEED,
        move |bindings: &mut Bindings<Watched>, _| {
            bindings
                .in_order("feed")
                .on("feed", "Item", move |_, _| {
                    let held = held.clone();
                    async move { held.acquire().await.expect("open").forget() }
                })
                .on_settled("feed", |_| async {});
        },
        feeds(&made, &asked),
    )
    .await;
    let (to, mut let_go) = mpsc::unbounded_channel();
    asker
        .open("feed", start(1), Watched(Some(to)))
        .expect("open");
    // The item's behavior holds the conversation's end back until the session is lost; then
    // the end is taken, and the conversation waits to settle, which it will not.
    idle().await;
    lose(&observer);
    within(asker.finished()).await;
    gate.add_permits(1);
    idle().await;
    assert_eq!(let_go.try_recv(), Ok("let go"));
}

#[tokio::test(start_paused = true)]
async fn a_conversation_whose_context_cannot_be_made_starts_no_behavior() {
    let (made, asked) = (Arc::default(), Arc::default());
    let started = Arc::new(AtomicUsize::new(0));
    let counted = started.clone();
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED_FEEDER_CANCELS,
        |bindings: &mut Bindings<()>, _| {
            bindings.on_end("feed", move |_, end| {
                let _ = ends.send(end);
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            feeds(&made, &asked)(bindings, compiled);
            let (on_start, on_end) = (counted.clone(), counted.clone());
            bindings
                .context("feed", |_| panic!("no context"))
                .on("feed", "Start", move |_, _| {
                    on_start.fetch_add(1, Ordering::SeqCst);
                    async {}
                })
                .on_end("feed", move |_, _| {
                    on_end.fetch_add(1, Ordering::SeqCst);
                    async {}
                });
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("open");
    assert!(matches!(
        within(ended.recv()).await,
        Some(End::Cancelled { by: Who::Peer, .. })
    ));
    idle().await;
    assert_eq!(started.load(Ordering::SeqCst), 0);
}

/// As `FEED`, with more credit, so that the feeder can run ahead of a slow asker.
const FEED_AHEAD: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 4) items / feeder:Done
limit feed 2
pace feed feeder 4
";

/// Binds the asker's `Item` through `window`: each run says which items it has, waits for its
/// gate, and counts how many runs are under way at once.
fn windowed(
    window: Window,
    runs: mpsc::UnboundedSender<Vec<u8>>,
    gate: Arc<Semaphore>,
    overlap: Arc<AtomicUsize>,
) -> impl FnOnce(&mut Bindings<()>, &Compiled) {
    move |bindings, _| {
        let under_way = Arc::new(AtomicUsize::new(0));
        bindings.window("feed", "Item", window, move |_, items| {
            let (runs, gate, overlap, under_way) = (
                runs.clone(),
                gate.clone(),
                overlap.clone(),
                under_way.clone(),
            );
            async move {
                let now = under_way.fetch_add(1, Ordering::SeqCst) + 1;
                overlap.fetch_max(now, Ordering::SeqCst);
                let _ = runs.send(items.iter().map(|m| m.values[0][0]).collect());
                gate.acquire().await.expect("open").forget();
                under_way.fetch_sub(1, Ordering::SeqCst);
            }
        });
    }
}

async fn runs_so_far(runs: &mut mpsc::UnboundedReceiver<Vec<u8>>) -> Vec<Vec<u8>> {
    idle().await;
    std::iter::from_fn(|| runs.try_recv().ok()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_window_on_the_newest_entry_runs_with_it_and_does_not_hold_the_sender_back() {
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let (to, mut runs) = mpsc::unbounded_channel();
    let (gate, overlap) = (Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
    let (asker, _feeder, _) = run(
        FEED_AHEAD,
        windowed(Window::newest(), to, gate.clone(), overlap.clone()),
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(20), ()).expect("open");
    // The first run has the first item and is held at its gate; the feeder is not held back.
    assert_eq!(runs_so_far(&mut runs).await, [vec![19]]);
    assert_eq!(asked.load(Ordering::SeqCst), 21, "twenty items, then Done");
    // The next run has the newest, the items between passed over.
    gate.add_permits(1);
    assert_eq!(runs_so_far(&mut runs).await, [vec![0]]);
    gate.add_permits(1);
    assert_eq!(runs_so_far(&mut runs).await, Vec::<Vec<u8>>::new());
    assert_eq!(overlap.load(Ordering::SeqCst), 1, "no two runs overlap");
}

#[tokio::test(start_paused = true)]
async fn a_window_on_every_entry_since_the_previous_run_leaves_none_out_and_gives_none_twice() {
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let (to, mut runs) = mpsc::unbounded_channel();
    let (gate, overlap) = (Arc::new(Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
    let (asker, _feeder, _) = run(
        FEED_AHEAD,
        windowed(
            Window::all_since_previous(),
            to,
            gate.clone(),
            overlap.clone(),
        ),
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(20), ()).expect("open");
    assert_eq!(runs_so_far(&mut runs).await, [vec![19]]);
    assert_eq!(asked.load(Ordering::SeqCst), 21);
    gate.add_permits(1);
    assert_eq!(
        runs_so_far(&mut runs).await,
        [(0..19).rev().collect::<Vec<u8>>()]
    );
    gate.add_permits(1);
    assert_eq!(runs_so_far(&mut runs).await, Vec::<Vec<u8>>::new());
    assert_eq!(overlap.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn bound_to_each_message_the_same_receiver_starts_a_run_for_each() {
    let (made, asked) = (Arc::default(), Arc::<AtomicUsize>::default());
    let started = Arc::new(AtomicUsize::new(0));
    let counted = started.clone();
    let (asker, _feeder, _) = run(
        FEED_AHEAD,
        move |bindings: &mut Bindings<()>, _| {
            bindings.on("feed", "Item", move |_, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                std::future::pending::<()>()
            });
        },
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(20), ()).expect("open");
    idle().await;
    assert_eq!(started.load(Ordering::SeqCst), 20);
}

#[tokio::test(start_paused = true)]
async fn a_window_every_n_entries_runs_with_each_batch_and_then_with_the_rest() {
    let (made, asked) = (Arc::default(), Arc::default());
    let (to, mut runs) = mpsc::unbounded_channel();
    let window = Window {
        selection: Selection::All,
        trigger: Trigger::Entries(3),
    };
    let (gate, overlap) = (Arc::new(Semaphore::new(100)), Arc::new(AtomicUsize::new(0)));
    let (asker, _feeder, _) = run(
        FEED_AHEAD,
        windowed(window, to, gate, overlap),
        feeds(&made, &asked),
    )
    .await;
    asker.open("feed", start(7), ()).expect("open");
    assert_eq!(
        runs_so_far(&mut runs).await,
        [vec![6, 5, 4], vec![3, 2, 1], vec![0]]
    );
}

#[tokio::test(start_paused = true)]
async fn a_window_that_would_never_run_is_refused() {
    let compiled = compile(FEED);
    let mut bindings =
        Bindings::<()>::new(compiled.contract(), compiled.side("asker").expect("asker"));
    bindings.window(
        "feed",
        "Item",
        Window {
            selection: Selection::Last(0),
            trigger: Trigger::PreviousRunFinished,
        },
        |_, _| async {},
    );
    let (a, _b) = pair();
    let side = Contracted::start_with(
        a,
        compiled.contract().clone(),
        compiled.side("asker").expect("asker"),
        &Settings::default(),
    )
    .await
    .expect("asker");
    assert!(matches!(
        bindings.run(side).err().as_deref(),
        Some([Unbound::EmptyWindow { .. }])
    ));
}

/// Answers with `Start`, a message no state of the feeder's allows.
struct Wrong;

impl Source for Wrong {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async { Ok(Message::new("Start", vec![vec![0]])) })
    }
}

/// Panics when asked.
struct Panicking;

impl Source for Panicking {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async { panic!("the source broke") })
    }
}

#[tokio::test(start_paused = true)]
async fn an_untyped_source_that_answers_with_a_message_its_state_does_not_allow_ends_it() {
    let (ends, mut ended) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            bindings.on_end("feed", move |_, end| {
                let _ = ends.send(end);
                async {}
            });
        },
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            bindings.source("feed", &[items], |_, _| Wrong);
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("open");
    assert_eq!(
        within(ended.recv()).await,
        Some(End::Violation {
            found_by: Who::Peer
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_source_that_panics_while_asked_ends_its_conversation_and_no_other() {
    for (text, expected) in [
        (
            FEED_FEEDER_CANCELS,
            End::Cancelled {
                by: Who::Peer,
                reason: Vec::new(),
            },
        ),
        (
            FEED,
            End::Violation {
                found_by: Who::Peer,
            },
        ),
    ] {
        let (ends, mut ended) = mpsc::unbounded_channel();
        let (asker, _feeder, _) = run(
            text,
            |bindings: &mut Bindings<()>, _| {
                bindings.on_end("feed", move |_, end| {
                    let _ = ends.send(end);
                    async {}
                });
            },
            |bindings: &mut Bindings<()>, compiled| {
                let items = compiled.state("feed", "items").expect("items");
                bindings.source("feed", &[items], |_, _| Panicking);
            },
        )
        .await;
        asker.open("feed", start(1), ()).expect("open");
        assert_eq!(within(ended.recv()).await, Some(expected));
    }
}

#[tokio::test(start_paused = true)]
async fn a_conversation_that_ends_as_a_violation_does_not_settle() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (asker, _feeder, _) = run(
        FEED,
        |bindings: &mut Bindings<()>, _| {
            let (end, settled) = (events.clone(), events.clone());
            bindings
                .on_end("feed", move |_, end_| {
                    let _ = end.send(format!("{end_:?}"));
                    async {}
                })
                .on_settled("feed", move |_| {
                    let _ = settled.send("settled".to_owned());
                    async {}
                });
        },
        |bindings: &mut Bindings<()>, compiled| {
            let items = compiled.state("feed", "items").expect("items");
            bindings.source("feed", &[items], |_, _| Failing);
        },
    )
    .await;
    asker.open("feed", start(1), ()).expect("open");
    assert_eq!(
        so_far(&mut seen).await,
        ["Violation { found_by: Peer }"],
        "its stream is reset, so it does not settle"
    );
}

/// Sends the most an item holds whenever it is asked, without end.
struct Endless(Arc<AtomicUsize>);

impl Source for Endless {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async move {
            let asked = self.0.fetch_add(1, Ordering::SeqCst);
            assert!(asked < 10_000, "it is asked without end");
            Ok(Message::new("Item", vec![vec![0; 16384]]))
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_source_nothing_paces_is_asked_for_one_message_past_what_its_stream_holds() {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let text = "\
kind feed = asker:Start items
items = feeder:Item(x bytes 16384) items / feeder:Done
limit feed 1
";
    // The asker is not bound, and takes nothing that it is sent.
    let compiled = compile(text);
    let contract = compiled.contract().clone();
    let (asker_side, feeder_side) = (
        compiled.side("asker").expect("asker"),
        compiled.side("feeder").expect("feeder"),
    );
    let mut feeder = Bindings::<()>::new(&contract, feeder_side);
    let items = compiled.state("feed", "items").expect("items");
    feeder.source("feed", &[items], move |_, _| Endless(counted.clone()));
    let (a, b) = pair();
    let settings = Settings::default();
    let asker = Contracted::start_with(a, contract.clone(), asker_side, &settings)
        .await
        .expect("asker");
    let feeding = Contracted::start_with(b, contract, feeder_side, &settings)
        .await
        .expect("feeder");
    let _feeding = feeder.run(feeding).expect("complete");
    asker.open("feed", "Start", vec![]).expect("open");
    idle().await;
    // The stream holds 64 of them, and the asker's adapter reads a little ahead.
    let asked = asked.load(Ordering::SeqCst);
    assert!((60..70).contains(&asked), "asked {asked} times");
}

/// A context that counts itself gone as it is dropped.
#[derive(Default)]
struct Counted(Option<Arc<AtomicUsize>>);

impl Drop for Counted {
    fn drop(&mut self) {
        if let Some(gone) = &self.0 {
            gone.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// The session is lost while the runner makes another conversation's context.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_context_that_waits_to_settle_is_let_go_where_the_session_is_lost_in_a_step() {
    let text = "\
kind ask = asker:Ask answering
answering = answerer:Answer
limit ask 1
kind tell = answerer:Tell
limit tell 1
";
    let compiled = compile(text);
    let contract = compiled.contract().clone();
    let sides = ["asker", "answerer"].map(|side| compiled.side(side).expect("side"));
    let gone = Arc::new(AtomicUsize::new(0));
    let (entered, enter) = std::sync::mpsc::channel();
    let (lost, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(wait);
    let mut asker = Bindings::<Counted>::new(&contract, sides[0]);
    asker.on_settled("ask", |_| async {});
    asker.context("tell", move |_| {
        entered.send(()).expect("the test goes on");
        // So that the tasks this thread would run next go on.
        let _ = tokio::task::block_in_place(|| wait.lock().expect("one at a time").recv());
        Counted(None)
    });
    let (a, b) = pair();
    let observer = a.handle();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), sides[0], &settings)
        .await
        .expect("asker");
    // The answerer takes no journal, so the conversation doesn't settle.
    let answerer = Contracted::start_with(b, contract, sides[1], &settings)
        .await
        .expect("answerer");
    let asker = asker.run(a).expect("complete");
    let context = Counted(Some(gone.clone()));
    let id = asker
        .open("ask", Message::new("Ask", vec![]), context)
        .expect("open");
    let theirs = contracts::ConversationId {
        opener: Who::Peer,
        number: id.number,
    };
    let limit = Duration::from_secs(60);
    timeout(
        limit,
        answerer.until(|engine| engine.awaits_me(theirs).is_some()),
    )
    .await
    .expect("asked");
    answerer.send(theirs, "Answer", vec![]).expect("answer");
    answerer.open("tell", "Tell", vec![]).expect("tell");
    let enter = tokio::task::spawn_blocking(move || enter.recv());
    timeout(limit, enter)
        .await
        .expect("in time")
        .expect("ran")
        .expect("the runner is in a step");
    assert_eq!(gone.load(Ordering::SeqCst), 0);
    lose(&observer);
    while !asker.side().is_finished() {
        tokio::task::yield_now().await;
    }
    lost.send(()).expect("the runner waits");
    timeout(limit, asker.finished()).await.expect("finishes");
    assert_eq!(gone.load(Ordering::SeqCst), 1);
}

/// Sends the only message there is to send.
struct LastOnly;

impl Source for LastOnly {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async { Ok(Message::new("Last", vec![])) })
    }
}

/// The peer can't keep to a conversation that has ended here, and resets its stream.
#[tokio::test(start_paused = true)]
async fn a_context_that_waits_to_settle_is_let_go_where_the_peer_resets_the_stream() {
    let compiled = compile("kind tell = asker:Start telling\ntelling = asker:Last\nlimit tell 1\n");
    let contract = compiled.contract().clone();
    let sides = ["asker", "hearer"].map(|side| compiled.side(side));
    let asker = sides[0].expect("side");
    let (a, b) = pair();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), asker, &settings).await;
    let b = Contracted::start_with(b, contract.clone(), asker.other(), &settings).await;
    let (a, hearer) = (a.expect("start"), b.expect("start"));
    let mut bindings = Bindings::<Watched>::new(&contract, asker);
    bindings.on_settled("tell", |_| async {});
    bindings.source("tell", &[1], |_, _| LastOnly);
    let asker = bindings.run(a).expect("complete");
    let (to, mut let_go) = mpsc::unbounded_channel();
    let start = Message::new("Start", vec![]);
    let id = asker.open("tell", start, Watched(Some(to))).expect("open");
    idle().await;
    // The hearer has not taken the first message, so the last one waits unread.
    assert!(let_go.try_recv().is_err());
    let theirs = contracts::ConversationId {
        opener: Who::Peer,
        number: id.number,
    };
    hearer.abandon(theirs).expect("open there");
    idle().await;
    assert_eq!(let_go.try_recv(), Ok("let go"));
}
