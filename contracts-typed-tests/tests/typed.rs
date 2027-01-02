// SPDX-License-Identifier: BUSL-1.1
//! *Typed*, *Reading one's own conversation*, and *Stock sources* of `design/behaviors.md`: bindings
//! generated from `talk.contract`, run against it over a session in memory.

use std::sync::Arc;

use contracts_behaviors::testing::{idle, sides, within};
use contracts_behaviors::typed::{End, Given, Next, stock};
use contracts_behaviors::{Failed, Who};
use contracts_typed_tests::talk::{
    self, Ask, Done, Hello, Item, No, Reply, Say, Start, check, feed, talk as chat,
};
use tokio::sync::mpsc;

/// What a side's behaviors saw, in order.
type Seen = mpsc::UnboundedSender<String>;

/// The asker: it awaits the feeds it opens, answers checks from the digest the check opened
/// with, and replies to what the feeder says by shouting it back.
/// Its generic parameters are each kind's context, in the contract's order of kinds: `check`,
/// `feed`, `talk`.
fn asker(seen: &Seen) -> talk::asker::Bindings<[u8; 32], (), ()> {
    let (said, ended) = (seen.clone(), seen.clone());
    talk::asker::Bindings {
        feed: feed::Asker::new(),
        check: check::Asker::new(check::AskerSources {
            context: |ask| ask.digest,
            answering: |digest, ask| {
                stock::once(async move {
                    if ask.digest == *digest && ask.blob[0] == 7 {
                        check::Answering::Yes
                    } else {
                        check::Answering::No(No {
                            reason: "not that blob".to_owned(),
                        })
                    }
                })
            },
        }),
        talk: chat::Asker::new(chat::AskerSources {
            // The asker opens talks, and gives a talk's context when it opens it: the marker
            // names its type, and the sources need none written.
            context: Given::new(),
            replying: |_, say| {
                stock::once(async move {
                    chat::Replying::Reply(Reply {
                        word: say.word.to_uppercase(),
                    })
                })
            },
        })
        .on_say(move |_, say| {
            let _ = said.send(format!("asker heard {}", say.word));
            async {}
        })
        .on_end(move |_, end| {
            let _ = ended.send(format!("talk {end}"));
            async {}
        }),
    }
}

/// The feeder: it feeds what each start asks for, with the start's note as the context, asks
/// for checks, and says a word, then bye once it hears a reply.
fn feeder(seen: &Seen) -> talk::feeder::Bindings<mpsc::UnboundedSender<String>, String, ()> {
    let (replies, starts) = (seen.clone(), seen.clone());
    talk::feeder::Bindings {
        feed: feed::Feeder::new(feed::FeederSources {
            context: |start| start.note.clone(),
            items: |_, start| {
                if start.note == "fail" {
                    return Box::new(stock::try_once(async {
                        Err(Failed::new("no items today"))
                    }))
                        as Box<dyn contracts_behaviors::typed::Source<feed::Items>>;
                }
                let items = (0..start.count)
                    .rev()
                    .map(|x| Item { x, last: x == 0 }.into());
                Box::new(stock::list(items, Done.into()))
            },
        })
        .on_start(move |note, start| {
            let _ = starts.send(format!("feeding {} for {note}", start.count));
            async {}
        }),
        check: check::Feeder::new(check::FeederSources {
            context: Given::new(),
            thanking: |_, _| stock::once(async { check::Thanking::Thanks }),
        })
        .on_yes(|answers: Arc<mpsc::UnboundedSender<String>>, _| {
            let _ = answers.send("yes".to_owned());
            async {}
        })
        .on_no(|answers, no| {
            let _ = answers.send(format!("no: {}", no.reason));
            async {}
        })
        .on_end(|answers, end| {
            let _ = answers.send(format!("check {end}"));
            async {}
        }),
        talk: chat::Feeder::new(chat::FeederSources {
            context: |_| (),
            talking: |_, led| {
                stock::once(async move {
                    match led {
                        chat::TalkingFrom::Hello => chat::Talking::Say(Say {
                            word: "hi".to_owned(),
                        }),
                        chat::TalkingFrom::Reply(_) => chat::Talking::Bye,
                    }
                })
            },
        })
        .on_reply(move |_, reply| {
            let _ = replies.send(format!("feeder heard {}", reply.word));
            async {}
        }),
    }
}

/// Runs both sides over one session.
async fn run(
    seen: &Seen,
) -> (
    // The asker keeps no context, so `Running`'s context parameters take their default, `()`.
    talk::asker::Running<contracts_portal::memory::Memory>,
    talk::feeder::Running<contracts_portal::memory::Memory, mpsc::UnboundedSender<String>>,
) {
    let (zero, one, _) = sides(&talk::contract()).await.expect("sides");
    let (asker_side, feeder_side) = if talk::asker::SIDE == zero.side() {
        (zero, one)
    } else {
        (one, zero)
    };
    (
        asker(seen).run(asker_side).expect("the asker's bindings"),
        feeder(seen)
            .run(feeder_side)
            .expect("the feeder's bindings"),
    )
}

async fn so_far(seen: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    idle().await;
    let mut got = Vec::new();
    while let Ok(event) = seen.try_recv() {
        got.push(event);
    }
    got
}

#[tokio::test(start_paused = true)]
async fn an_action_awaits_typed_messages_in_order_and_then_the_end() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (asker, _feeder) = run(&events).await;
    let mut items = asker
        .feed
        .open_awaited(
            Start {
                count: 3,
                note: "breakfast".to_owned(),
            },
            (),
        )
        .expect("open");
    let mut got = Vec::new();
    let end = loop {
        match within(items.next()).await {
            Next::Received(feed::Received::Item(item)) => got.push((item.x, item.last)),
            Next::Received(feed::Received::Done) => got.push((u64::MAX, true)),
            Next::End(end) => break end,
        }
    };
    assert_eq!(got, [(2, false), (1, false), (0, true), (u64::MAX, true)]);
    assert_eq!(end, End::Finished);
    assert_eq!(within(items.next()).await, Next::End(End::Finished));
    assert_eq!(so_far(&mut seen).await, ["feeding 3 for breakfast"]);
}

#[tokio::test(start_paused = true)]
async fn the_side_that_takes_a_conversation_derives_its_context_and_answers_from_it() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (_asker, feeder) = run(&events).await;
    let (answers, mut answered) = mpsc::unbounded_channel();
    let digest = [9; 32];
    let mut blob = Box::new([0; 100]);
    blob[0] = 7;
    feeder
        .check
        .open(
            Ask {
                digest,
                blob: blob.clone(),
            },
            answers.clone(),
        )
        .expect("open");
    assert_eq!(within(answered.recv()).await.as_deref(), Some("yes"));
    assert_eq!(
        within(answered.recv()).await.as_deref(),
        Some("check finished")
    );

    blob[0] = 8;
    feeder
        .check
        .open_when_room(Ask { digest, blob }, answers)
        .await
        .expect("open");
    assert_eq!(
        within(answered.recv()).await.as_deref(),
        Some("no: not that blob")
    );
    assert_eq!(
        within(answered.recv()).await.as_deref(),
        Some("check finished")
    );
    assert_eq!(so_far(&mut seen).await, Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn a_source_is_made_from_whichever_message_led_into_its_state() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (asker, _feeder) = run(&events).await;
    asker.talk.open(Hello, ()).expect("open");
    assert_eq!(
        so_far(&mut seen).await,
        ["asker heard hi", "feeder heard HI", "talk finished"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_source_that_fails_or_supplies_a_value_that_does_not_match_ends_its_conversation() {
    // The feeder may cancel a feed, so its failure reaches the asker as a cancellation.
    let (events, _seen) = mpsc::unbounded_channel();
    let (running, _feeder) = run(&events).await;
    let mut items = running
        .feed
        .open_awaited(
            Start {
                count: 1,
                note: "fail".to_owned(),
            },
            (),
        )
        .expect("open");
    assert_eq!(
        within(items.next()).await,
        Next::End(End::Cancelled {
            by: Who::Peer,
            reason: "no items today".to_owned()
        })
    );

    // A word longer than `text 8` is a message the asker's source cannot supply. Neither side
    // may cancel a talk, so it ends as a violation the asker found.
    let (events, mut seen) = mpsc::unbounded_channel();
    let (zero, one, _) = sides(&talk::contract()).await.expect("sides");
    let (asker_side, feeder_side) = if talk::asker::SIDE == zero.side() {
        (zero, one)
    } else {
        (one, zero)
    };
    let mut bindings = asker(&events);
    let ended = events.clone();
    bindings.talk = chat::Asker::new(chat::AskerSources {
        context: Given::new(),
        replying: |_, _| {
            stock::once(async {
                chat::Replying::Reply(Reply {
                    word: "far too long".to_owned(),
                })
            })
        },
    })
    .on_end(move |_, end| {
        let _ = ended.send(format!("talk {end}"));
        async {}
    });
    let running = bindings.run(asker_side).expect("bindings");
    let _feeder = feeder(&events).run(feeder_side).expect("bindings");
    running.talk.open(Hello, ()).expect("open");
    assert_eq!(
        so_far(&mut seen).await,
        ["talk a violation this side found"]
    );
}

#[tokio::test(start_paused = true)]
async fn bindings_for_the_other_side_are_refused() {
    let (events, _seen) = mpsc::unbounded_channel();
    let (zero, one, _) = sides(&talk::contract()).await.expect("sides");
    let feeder_side = if talk::feeder::SIDE == zero.side() {
        zero
    } else {
        one
    };
    assert!(asker(&events).run(feeder_side).is_err());
}

#[tokio::test(start_paused = true)]
async fn a_typed_window_runs_with_the_messages_it_selects() {
    let (events, _seen) = mpsc::unbounded_channel();
    let (runs, mut ran) = mpsc::unbounded_channel();
    let (zero, one, _) = sides(&talk::contract()).await.expect("sides");
    let (asker_side, feeder_side) = if talk::asker::SIDE == zero.side() {
        (zero, one)
    } else {
        (one, zero)
    };
    let mut bindings = asker(&events);
    bindings.feed = feed::Asker::new().window_item(
        contracts_behaviors::Window::all_since_previous(),
        move |_, items: Vec<Item>| {
            let _ = runs.send(items.iter().map(|item| item.x).collect::<Vec<u64>>());
            async {}
        },
    );
    let asker = bindings.run(asker_side).expect("bindings");
    let _feeder = feeder(&events).run(feeder_side).expect("bindings");
    asker
        .feed
        .open(
            Start {
                count: 5,
                note: "lunch".to_owned(),
            },
            (),
        )
        .expect("open");
    idle().await;
    let got: Vec<u64> = std::iter::from_fn(|| ran.try_recv().ok())
        .flatten()
        .collect();
    assert_eq!(got, [4, 3, 2, 1, 0], "none twice, none left out, in order");
}

#[tokio::test(start_paused = true)]
#[should_panic(expected = "happens before every task waits")]
async fn a_test_whose_sides_deadlock_fails_at_the_helper_that_awaits() {
    let (events, _seen) = mpsc::unbounded_channel();
    let (asker, _feeder) = run(&events).await;
    // After the feed, the test awaits what no task will give: every task comes to wait, and the
    // helper fails then, without a time compared.
    let mut feed = asker
        .feed
        .open_awaited(
            Start {
                count: 0,
                note: "deadlock".to_owned(),
            },
            (),
        )
        .expect("open");
    while let Next::Received(_) = within(feed.next()).await {}
    let (_never, waits) = tokio::sync::oneshot::channel::<()>();
    let _ = within(waits).await;
}

#[tokio::test(start_paused = true)]
async fn the_helper_that_waits_for_idleness_returns_once_no_task_can_go_on() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (_asker, _feeder) = run(&events).await;
    idle().await;
    assert!(seen.try_recv().is_err(), "nothing happens");
}

#[test]
fn the_bindings_carry_the_contract_s_version() {
    assert_eq!(contracts_typed_tests::talk::VERSION, Some("1.0.0"));
    assert_eq!(
        contracts_typed_tests::talk::contract().version(),
        contracts_typed_tests::talk::VERSION
    );
    assert_eq!(contracts_typed_tests::edge::VERSION, None);
}
