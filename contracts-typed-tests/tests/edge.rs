// SPDX-License-Identifier: BUSL-1.1
//! Bindings generated from `edge.contract` run: a source for an initial state that its own loop
//! returns to is made from the opening, and one returned to from elsewhere too.

use std::sync::atomic::{AtomicUsize, Ordering};

use contracts_behaviors::testing::{idle, sides, within};
use contracts_behaviors::typed::{End, Given, Next, stock};
use contracts_typed_tests::edge::{
    self, A, Ask, Begin, Go, One, Sizes, Two, back, c, many, ring, running, sizes,
};
use tokio::sync::mpsc;

type Seen = mpsc::UnboundedSender<String>;

/// Side `a`: it opens each kind, loops once where it can, and finishes.
fn a() -> edge::a::Bindings<(), (), (), (), (), ()> {
    edge::a::Bindings {
        back: back::A::new(back::ASources {
            context: Given::new(),
            // Entered by the loop or by `Yes`: loop once more, then ask.
            back: |_, led| {
                let answers = match led {
                    back::BackFrom::Yes => vec![back::Back::Again],
                    back::BackFrom::Again => vec![],
                };
                stock::list(answers, back::Back::Ask)
            },
        }),
        c: c::A::new(c::ASources {
            context: Given::new(),
            p0: |_, _| stock::once(async { c::P0::Fin }),
        }),
        many: many::A::new(),
        ring: ring::A::new(ring::ASources {
            // Made from the opening `A`, which loops: finish.
            context: Given::new(),
            ring: |_, _| stock::once(async { ring::Ring::B }),
        }),
        running: running::A::new(),
        sizes: sizes::A::new(),
    }
}

/// Side `b`: it answers, says what it receives, and says yes to the first ask of a conversation
/// and no to the next.
fn b(seen: &Seen) -> edge::b::Bindings<AtomicUsize, (), String, (), (), ()> {
    let (asks, agains, ones, rings, size) = (
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
    );
    edge::b::Bindings {
        back: back::B::new(back::BSources {
            context: |_| AtomicUsize::new(0),
            asked: |asked, _| {
                stock::once(async move {
                    if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                        back::Asked::Yes
                    } else {
                        back::Asked::No
                    }
                })
            },
        })
        .on_ask(move |_, _| {
            let _ = asks.send("Ask".to_owned());
            async {}
        })
        .on_again(move |_, _| {
            let _ = agains.send("Again".to_owned());
            async {}
        }),
        c: c::B::new(c::BSources {
            context: |_| (),
            x: |_, _| stock::once(async { c::X::Rep }),
        }),
        many: many::B::new(many::BSources {
            context: |opening| match opening {
                many::Many::One => "one".to_owned(),
                many::Many::Two => "two".to_owned(),
            },
            then: |_, _| stock::once(async { many::Then::Done_It }),
        })
        .on_one(move |which, _| {
            let _ = ones.send(format!("opened with {which}"));
            async {}
        }),
        ring: ring::B::new().on_a(move |_, _| {
            let _ = rings.send("A".to_owned());
            async {}
        }),
        running: running::B::new(running::BSources {
            context: |_| (),
            following: |_, _| stock::once(async { running::Following::Over }),
        }),
        sizes: sizes::B::new().on_sizes(move |_, sizes| {
            let _ = size.send(format!("{} {} {}", sizes.large[64], sizes.flag, sizes.n));
            async {}
        }),
    }
}

type ARunning = edge::a::Running<contracts_portal::memory::Memory, (), (), (), (), (), ()>;

async fn run(seen: &Seen) -> (ARunning, edge::b::Running<contracts_portal::memory::Memory>) {
    let (zero, one, _) = sides(&edge::contract()).await.expect("sides");
    let (a_side, b_side) = if edge::a::SIDE == zero.side() {
        (zero, one)
    } else {
        (one, zero)
    };
    (
        a().run(a_side).expect("a's bindings"),
        b(seen).run(b_side).expect("b's bindings"),
    )
}

async fn so_far(seen: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    idle().await;
    std::iter::from_fn(|| seen.try_recv().ok()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_source_for_an_initial_state_its_loop_enters_is_made_from_the_opening() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (a, _b) = run(&events).await;
    let mut ring = a.ring.open_awaited(A, ()).expect("open");
    assert_eq!(within(ring.next()).await, Next::End(End::Finished));
    assert_eq!(so_far(&mut seen).await, ["A"]);
}

#[tokio::test(start_paused = true)]
async fn a_source_for_an_initial_state_returned_to_is_made_from_whichever_message_led_in() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (a, _b) = run(&events).await;
    let mut back = a.back.open_awaited(Ask, ()).expect("open");
    assert_eq!(
        within(back.next()).await,
        Next::Received(back::Received::Yes)
    );
    assert_eq!(
        within(back.next()).await,
        Next::Received(back::Received::No)
    );
    assert_eq!(within(back.next()).await, Next::End(End::Finished));
    assert_eq!(so_far(&mut seen).await, ["Ask", "Again", "Ask"]);
}

#[tokio::test(start_paused = true)]
async fn the_rest_of_the_edge_runs() {
    let (events, mut seen) = mpsc::unbounded_channel();
    let (a, _b) = run(&events).await;
    let mut running = a.running.open_awaited(Begin, ()).expect("open");
    assert_eq!(
        within(running.next()).await,
        Next::Received(running::Received::Over)
    );
    let mut c = a.c.open_awaited(Go, ()).expect("open");
    assert_eq!(within(c.next()).await, Next::Received(c::Received::Rep));
    assert_eq!(within(c.next()).await, Next::End(End::Finished));

    a.many.open(One, ()).expect("open");
    a.many.open_when_room(Two, ()).await.expect("open");
    let mut large = Box::new([0; 65]);
    large[64] = 9;
    a.sizes
        .open(
            Sizes {
                small: [1; 64],
                large,
                flag: true,
                n: u64::MAX,
            },
            (),
        )
        .expect("open");
    assert_eq!(
        so_far(&mut seen).await,
        ["opened with one", &format!("9 true {}", u64::MAX)]
    );
}
