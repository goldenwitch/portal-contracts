// SPDX-License-Identifier: BUSL-1.1
//! Two sides over a session in memory, each with many conversations at once that do random things:
//! they are answered, cancelled and abandoned, openings are given up as they wait, and the session
//! is closed early or lost. Every task waits until it is told of a change, so one that isn't told
//! shows as a session that doesn't end.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::{ConversationId, Refusal, Who};
use contracts_portal::memory::{Memory, lose, pair};
use contracts_portal::{Contracted, Session};
use tokio::runtime::{Builder, Handle};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

const CONTRACT: &str = "\
kind chat = a:Ask(body bytes 60000) working
working = b:Part(body bytes 60000) working / b:Done / b:Turn asked
asked = a:Go working / a:Stop
pace chat b 2
cancel chat a 8
cancel chat b 8
limit chat 3
kind up = b:Up(body bytes 60000) more
more = b:More(body bytes 60000) more / b:End
pace up b 1
limit up 2
kind note = a:Note
limit note 1
kind memo = b:Memo
limit memo 2
";

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, most: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % most
    }

    fn one_in(&mut self, of: u64) -> bool {
        self.below(of) == 0
    }

    fn short(&mut self, most: u64) -> Duration {
        Duration::from_micros(self.below(most))
    }

    /// Lets other tasks go first, some of the time.
    async fn pause(&mut self) {
        match self.below(6) {
            0 => tokio::task::yield_now().await,
            1 => sleep(self.short(300)).await,
            _ => {}
        }
    }

    fn body(&mut self) -> Vec<Vec<u8>> {
        let most = if self.one_in(4) { 60_000 } else { 20 };
        vec![vec![7; self.below(most) as usize]]
    }
}

type Side = Arc<Contracted<Memory>>;

/// Goes on with a conversation, whichever side this is, until the engine holds it no more.
async fn converse(side: Side, id: ConversationId, mut random: Random) {
    let mut changes = side.subscribe();
    let mut said = 0;
    loop {
        changes.borrow_and_update();
        let Some(kind) = side.kind_of(id) else { return };
        while side.journal(id).is_some() {
            random.pause().await;
        }
        if side.is_finished() {
            return;
        }
        if side.is_open(id) && random.one_in(60) {
            let _ = side.abandon(id);
        }
        if side.is_open(id) && random.one_in(40) {
            let _ = side.cancel(id, b"enough".to_vec());
        }
        if let Some(state) = side.awaits_me(id)
            && !side.has_unwritten(id)
        {
            random.pause().await;
            said += 1;
            let last = said > 12 || random.one_in(8);
            // The states have the numbers of their lines.
            let (label, values) = match (kind.as_str(), state) {
                ("chat", 1) if last => ("Done", vec![]),
                ("chat", 1) if random.one_in(3) => ("Turn", vec![]),
                ("chat", 1) => ("Part", random.body()),
                ("chat", _) if last => ("Stop", vec![]),
                ("chat", _) => ("Go", vec![]),
                _ if last => ("End", vec![]),
                _ => ("More", random.body()),
            };
            match side.send(id, label, values) {
                Ok(()) | Err(Refusal::Ended(_) | Refusal::SessionOver) => continue,
                Err(refusal) => panic!("{kind} {label}: {refusal}"),
            }
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

/// Goes on with the conversations that the peer opens.
async fn answer(side: Side, seed: u64) {
    let mut changes = side.subscribe();
    let mut taken = BTreeSet::new();
    let mut conversations = JoinSet::new();
    loop {
        changes.borrow_and_update();
        for id in side.journaled() {
            if id.opener == Who::Peer && taken.insert(id) {
                let random = Random::new(seed + 1_000 * id.number);
                conversations.spawn(converse(side.clone(), id, random));
            }
        }
        if side.is_finished() || changes.changed().await.is_err() {
            break;
        }
    }
    while let Some(ended) = conversations.join_next().await {
        ended.expect("a conversation");
    }
}

/// Opens a conversation once there is room, unless it is given up before, and goes on with it.
async fn ask(side: Side, kind: &'static str, label: &'static str, mut random: Random) {
    random.pause().await;
    let values = match kind {
        "chat" | "up" => random.body(),
        _ => vec![],
    };
    let open = side.when_room(kind, || match side.open(kind, label, values.clone()) {
        Err(Refusal::AtLimit(_)) => None,
        opened => Some(opened),
    });
    let patience = match random.one_in(5) {
        true => random.short(500),
        false => Duration::from_secs(60),
    };
    match timeout(patience, open).await {
        Ok(Ok(id)) => converse(side.clone(), id, random).await,
        Err(_) | Ok(Err(Refusal::SessionOver | Refusal::Closed)) => {}
        Ok(Err(refusal)) => panic!("{kind}: {refusal}"),
    }
}

async fn session(seed: u64) {
    let compiled = contracts::check::notation::compile(CONTRACT).expect("contract");
    let sides = ["a", "b"].map(|side| compiled.side(side).expect("side"));
    let contract = compiled.into_contract();
    let (a, b) = pair();
    let session = a.handle();
    let settings = Settings::default();
    let a = Contracted::start_with(a, contract.clone(), sides[0], &settings).await;
    let b = Contracted::start_with(b, contract, sides[1], &settings).await;
    let (a, b) = (Arc::new(a.expect("start")), Arc::new(b.expect("start")));

    let mut random = Random::new(seed);
    let mut tasks = JoinSet::new();
    tasks.spawn(answer(a.clone(), seed));
    tasks.spawn(answer(b.clone(), seed));
    let mut opening = JoinSet::new();
    for (side, kind, label, count) in [
        (&a, "chat", "Ask", 12),
        (&a, "note", "Note", 6),
        (&b, "up", "Up", 8),
        (&b, "memo", "Memo", 6),
    ] {
        for _ in 0..count {
            let random = Random::new(random.below(u64::MAX));
            opening.spawn(ask(side.clone(), kind, label, random));
        }
    }
    let lost = random.one_in(4);
    if lost {
        sleep(random.short(8_000)).await;
        lose(&session);
    } else if random.one_in(4) {
        sleep(random.short(5_000)).await;
        a.close();
        b.close();
    }
    while let Some(ended) = opening.join_next().await {
        ended.expect("an opening");
    }
    a.close();
    b.close();
    while let Some(ended) = tasks.join_next().await {
        ended.expect("a side");
    }
    session.ended().await;
    assert!(a.violations().is_empty() && b.violations().is_empty());
    assert!(lost || session.open_streams() == 0);
    while Handle::current().metrics().num_alive_tasks() > 0 {
        sleep(Duration::from_millis(1)).await;
    }
}

#[test]
fn whatever_happens_the_session_ends_and_leaves_no_task() {
    for seed in 0..200 {
        let runtime = Builder::new_multi_thread()
            .worker_threads(1 + (seed % 4) as usize)
            .enable_all()
            .build()
            .expect("a runtime");
        let ended =
            runtime.block_on(async { timeout(Duration::from_secs(30), session(seed)).await });
        assert!(ended.is_ok(), "seed {seed} doesn't end");
    }
}
