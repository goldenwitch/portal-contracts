// SPDX-License-Identifier: BUSL-1.1
//! The runner's model, `model/Runner.tla`, checked against the runner itself: for many seeds, a
//! conversation runs with behaviors that finish in an order the seed chooses, and the session is
//! cancelled or lost at a point it chooses, and what happened is held to the model's properties.
//!
//! Each run is on one thread with the clock paused; the seed, not time, orders what happens.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::check::notation;
use contracts_behaviors::{Answer, Bindings, End, Message, Running, Source, Taken, Window};
use contracts_portal::Contracted;
use contracts_portal::memory::{Memory, lose, pair};
use tokio::sync::Semaphore;

const FEED: &str = "\
kind feed = asker:Start(count bytes 1) items
items = feeder:Item(x bytes 1) items / feeder:Done
limit feed 1
pace feed feeder 2
cancel feed asker 16
";

/// A small generator of choices, so that a seed names one run.
struct Choices(u64);

impl Choices {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
    fn chance(&mut self) -> bool {
        self.below(2) == 1
    }
}

/// How the run's asker is bound.
#[derive(Clone, Copy, Debug)]
struct Setting {
    awaited: bool,
    in_order: bool,
    returns_credit: bool,
    settles: bool,
    window: bool,
}

/// What happened, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Started(u8),
    Finished(u8),
    Ran(Vec<u8>),
    End(&'static str),
    EndFinished,
    DoneStarted,
    DoneFinished,
    /// The test cancelled the conversation, or lost the session: from here, what the journal
    /// holds is taken at once.
    Cut,
    Settled,
    LetGo,
}

type Log = Arc<Mutex<Vec<Event>>>;

fn log(to: &Log, event: Event) {
    to.lock().expect("unpoisoned").push(event);
}

/// The asker's context, which says when it is let go.
#[derive(Default)]
struct Context(Option<Log>);

impl Drop for Context {
    fn drop(&mut self) {
        if let Some(to) = &self.0 {
            log(to, Event::LetGo);
        }
    }
}

/// Sends `left` items, counting down, then `Done`.
struct Feeder(u8);

impl Source for Feeder {
    fn next(&mut self, _state: usize) -> Answer<'_> {
        Box::pin(async move {
            if self.0 == 0 {
                return Ok(Message::new("Done", vec![]));
            }
            self.0 -= 1;
            Ok(Message::new("Item", vec![vec![self.0]]))
        })
    }
}

async fn idle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

/// One run: the asker opens a feed of `count` items, its behaviors finish as the seed opens
/// their gates, and the asker cancels or the session is lost where the seed says.
async fn run(seed: u64, setting: Setting) {
    let mut choices = Choices(seed);
    let count = u8::try_from(choices.below(5)).expect("small");
    let events: Log = Arc::default();
    let gates: Arc<Vec<Semaphore>> = Arc::new((0..8).map(|_| Semaphore::new(0)).collect());

    let compiled = notation::compile(FEED).expect("contract");
    let contract = compiled.contract().clone();
    let (asker_side, feeder_side) = (
        compiled.side("asker").expect("asker"),
        compiled.side("feeder").expect("feeder"),
    );
    let mut asker = Bindings::<Context>::new(&contract, asker_side);
    if setting.in_order {
        asker.in_order("feed");
    }
    let (started, gated) = (events.clone(), gates.clone());
    let behavior = move |_: Arc<Context>, m: Message| {
        let (to, gates) = (started.clone(), gated.clone());
        let x = m.values[0][0];
        async move {
            log(&to, Event::Started(x));
            gates[usize::from(x)]
                .acquire()
                .await
                .expect("open")
                .forget();
            log(&to, Event::Finished(x));
        }
    };
    if setting.returns_credit {
        asker.on_returning_credit("feed", "Item", behavior);
    } else {
        asker.on("feed", "Item", behavior);
    }
    // A window's run waits for a permit the seed gives, so that entries arrive while it runs.
    let window_gate = Arc::new(Semaphore::new(0));
    if setting.window {
        let (ran, gate) = (events.clone(), window_gate.clone());
        asker.window(
            "feed",
            "Item",
            Window::all_since_previous(),
            move |_, items| {
                log(
                    &ran,
                    Event::Ran(items.iter().map(|m| m.values[0][0]).collect()),
                );
                let gate = gate.clone();
                async move { gate.acquire().await.expect("open").forget() }
            },
        );
    }
    // `Done`'s behavior waits for gate 5, so that the end must wait for it in a kind taken in
    // order.
    let (done, done_gate) = (events.clone(), gates.clone());
    asker.on("feed", "Done", move |_, _| {
        let (to, gates) = (done.clone(), done_gate.clone());
        async move {
            log(&to, Event::DoneStarted);
            gates[5].acquire().await.expect("open").forget();
            log(&to, Event::DoneFinished);
        }
    });
    // The end's behavior waits for its own gate, the last, so that settling must wait for it.
    let (ended, end_gate) = (events.clone(), gates.clone());
    asker.on_end("feed", move |_, end| {
        let how = match end {
            End::Finished(_) => "finished",
            End::Cancelled { .. } => "cancelled",
            End::Violation { .. } => "violation",
            End::Lost => "lost",
        };
        let (to, gates) = (ended.clone(), end_gate.clone());
        async move {
            log(&to, Event::End(how));
            gates[7].acquire().await.expect("open").forget();
            log(&to, Event::EndFinished);
        }
    });
    if setting.settles {
        let settled = events.clone();
        asker.on_settled("feed", move |_| {
            log(&settled, Event::Settled);
            async {}
        });
    }
    let mut feeder = Bindings::<()>::new(&contract, feeder_side);
    let items = compiled.state("feed", "items").expect("items");
    let feeding = Arc::new(AtomicUsize::new(0));
    let fed = feeding.clone();
    feeder.source("feed", &[items], move |_, start: Message| {
        fed.fetch_add(1, Ordering::SeqCst);
        Feeder(start.values[0][0])
    });

    let (a, b) = pair();
    let observer = a.handle();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), asker_side, &settings)
        .await
        .expect("asker");
    let b = Contracted::start_with(b, contract, feeder_side, &settings)
        .await
        .expect("feeder");
    let asker: Running<Memory, Context> = asker.run(a).expect("complete");
    let _feeder = feeder.run(b).expect("complete");

    let start = Message::new("Start", vec![vec![count]]);
    let context = Context(Some(events.clone()));
    let (id, mut awaiting) = if setting.awaited {
        let awaiting = asker.open_awaited("feed", start, context).expect("open");
        (awaiting.id(), Some(awaiting))
    } else {
        (asker.open("feed", start, context).expect("open"), None)
    };

    // The seed opens gates one at a time, reads from the awaited conversation, and at most once
    // cancels or loses the session.
    let mut received = Vec::new();
    // An action that awaits the conversation may read nothing until the end, holding the peer
    // to its credit.
    let reads = choices.chance();
    let mut opened = [false; 8];
    // In half the runs, one cut, early, at a step the seed chooses; in the others, none.
    let cut_at = if choices.chance() {
        choices.below(30)
    } else {
        u64::MAX
    };
    let cut_loses = choices.chance();
    for step in 0..40 {
        idle().await;
        if step == cut_at {
            log(&events, Event::Cut);
            if cut_loses {
                lose(&observer);
            } else {
                let _ = asker.cancel(id, b"enough".to_vec());
            }
        }
        match choices.below(4) {
            0 => window_gate.add_permits(1),
            _ => {
                let closed: Vec<usize> = (0..8).filter(|&g| !opened[g]).collect();
                if !closed.is_empty() {
                    let pick = usize::try_from(choices.below(closed.len() as u64)).expect("small");
                    opened[closed[pick]] = true;
                    gates[closed[pick]].add_permits(1);
                }
            }
        }
        let got_end = matches!(received.last(), Some(Taken::End(_)));
        if let Some(awaiting) = awaiting.as_mut()
            && reads
            && !got_end
            && choices.chance()
            && let Ok(taken) = tokio::time::timeout(Duration::from_secs(1), awaiting.next()).await
        {
            received.push(taken);
        }
    }
    // Then everything is let go. An action that awaits the conversation reads the rest before
    // the session is lost, or holds it unread through the loss, as the seed says.
    for gate in gates.iter() {
        gate.add_permits(1);
    }
    window_gate.add_permits(100);
    let unread = choices.chance();
    if unread {
        log(&events, Event::Cut);
        lose(&observer);
        tokio::time::timeout(Duration::from_secs(3600), asker.finished())
            .await
            .unwrap_or_else(|_| {
                panic!("seed {seed} {setting:?}: an unread action holds the runner")
            });
    }
    if let Some(mut awaiting) = awaiting.take()
        && !matches!(received.last(), Some(Taken::End(_)))
    {
        loop {
            match tokio::time::timeout(Duration::from_secs(3600), awaiting.next()).await {
                Ok(Taken::End(end)) => {
                    received.push(Taken::End(end));
                    break;
                }
                Ok(taken) => received.push(taken),
                Err(_) => panic!("seed {seed} {setting:?}: the action waits for good"),
            }
        }
    }
    log(&events, Event::Cut);
    lose(&observer);
    tokio::time::timeout(Duration::from_secs(3600), asker.finished())
        .await
        .unwrap_or_else(|_| panic!("seed {seed} {setting:?}: the runner never finishes"));
    idle().await;

    let events = events.lock().expect("unpoisoned").clone();
    check(seed, setting, count, &events, &received);
}

/// The model's properties, on what happened.
fn check(seed: u64, setting: Setting, count: u8, events: &[Event], received: &[Taken]) {
    let at = |event: &Event| events.iter().position(|e| e == event);
    let context = format!("seed {seed} {setting:?}: {events:?} {received:?}");
    // The context is let go, once.
    assert_eq!(
        events.iter().filter(|e| **e == Event::LetGo).count(),
        1,
        "{context}"
    );
    if setting.awaited {
        // ActionInOrder: the peer's items in order, then the end, then nothing.
        let mut items = Vec::new();
        for (i, taken) in received.iter().enumerate() {
            match taken {
                Taken::Received(m) if m.label == "Item" => items.push(m.values[0][0]),
                Taken::Received(_) => {}
                Taken::End(_) => assert_eq!(i, received.len() - 1, "{context}"),
            }
        }
        let expected: Vec<u8> = (0..count).rev().take(items.len()).collect();
        assert_eq!(items, expected, "{context}");
        assert!(
            !events.iter().any(|e| matches!(e, Event::Started(_))),
            "no behavior starts: {context}"
        );
        return;
    }
    // No item's behavior starts twice, and they start in the journal's order.
    let starts: Vec<u8> = events
        .iter()
        .filter_map(|e| match e {
            Event::Started(x) => Some(*x),
            _ => None,
        })
        .collect();
    let in_journal: Vec<u8> = (0..count).rev().take(starts.len()).collect();
    assert_eq!(starts, in_journal, "{context}");
    let end = events.iter().find_map(|e| match e {
        Event::End(how) => Some(*how),
        _ => None,
    });
    let end_at = at(&Event::End(end.unwrap_or("none")));
    if setting.in_order {
        // OneAtATime: until the session is over or the conversation cancelled, each item starts
        // once the one before it has finished.
        let ended_without_message = at(&Event::Cut);
        for pair in starts.windows(2) {
            let next = at(&Event::Started(pair[1])).expect("started");
            let before = at(&Event::Finished(pair[0]));
            if ended_without_message.is_none_or(|e| next < e) {
                assert!(before.is_some_and(|b| b < next), "{context}");
            }
        }
        // EndAfterItsMessage: a finished end follows the last item's finish, since the end's
        // entry waits behind it, unless the session was over first, when the rest is taken at
        // once.
        if end == Some("finished")
            && ended_without_message.is_none_or(|cut| end_at.is_some_and(|e| e < cut))
            && let Some(last) = starts.last()
        {
            let finished = at(&Event::Finished(*last)).expect("finished");
            assert!(finished < end_at.expect("an end"), "{context}");
        }
    }
    // EndAfterItsMessage, for the message that led to the end: in a kind taken in order, the
    // end's behaviors start once `Done`'s have finished.
    if setting.in_order && end == Some("finished") {
        assert!(
            at(&Event::DoneFinished).is_some_and(|d| end_at.is_some_and(|e| d < e)),
            "{context}"
        );
    }
    // SettledAfterEnd: settling's behaviors start once the end's have finished.
    if let Some(settled) = at(&Event::Settled) {
        assert!(
            at(&Event::EndFinished).is_some_and(|e| e < settled),
            "{context}"
        );
    }
    // A window that selects all since its previous run gives a run every item taken before it
    // started that an earlier run did not have. An item is taken before its behavior starts.
    if setting.window {
        let mut had: Vec<u8> = Vec::new();
        for (p, event) in events.iter().enumerate() {
            if let Event::Ran(items) = event {
                for (q, before) in events[..p].iter().enumerate() {
                    if let Event::Started(x) = before
                        && !had.contains(x)
                        && !events[..q].contains(&Event::Cut)
                    {
                        assert!(items.contains(x), "{context}");
                    }
                }
                had.extend(items);
            }
        }
    }
    // WindowLeavesNoneOut: the window's runs have every item taken, in order, none twice.
    if setting.window {
        let ran: Vec<u8> = events
            .iter()
            .flat_map(|e| match e {
                Event::Ran(items) => items.clone(),
                _ => Vec::new(),
            })
            .collect();
        let expected: Vec<u8> = (0..count).rev().take(ran.len()).collect();
        assert_eq!(ran, expected, "{context}");
        if end == Some("finished") {
            assert_eq!(ran.len(), usize::from(count), "{context}");
        }
    }
}

fn settings() -> Vec<Setting> {
    let mut all = Vec::new();
    for bits in 0..32u8 {
        let setting = Setting {
            awaited: bits & 1 != 0,
            in_order: bits & 2 != 0,
            returns_credit: bits & 4 != 0,
            settles: bits & 8 != 0,
            window: bits & 16 != 0,
        };
        // An awaited conversation starts no behavior, so the settings of its behaviors change
        // nothing for it; whether they return credit does, since it leaves the credit to the
        // application.
        if setting.awaited && bits & !(1 | 4) != 0 {
            continue;
        }
        all.push(setting);
    }
    all
}

#[tokio::test(start_paused = true)]
async fn the_runner_holds_to_its_model_on_many_interleavings() {
    for setting in settings() {
        for seed in 0..120 {
            run(seed, setting).await;
        }
    }
}
