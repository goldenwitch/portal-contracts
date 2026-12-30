// SPDX-License-Identifier: BUSL-1.1
//! Two sides of a contract, each run by the adapter over one session in memory.

use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::{ConversationId, Entry, Position, Who};
use contracts_portal::Contracted;
use contracts_portal::memory::{Memory, lose, pair};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv bytes 4096) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 8) / rescue:Failed(reason bytes 256)
kind note = rescue:Note(text bytes 4096)
cancel run_command desk 64
limit run_command 1
limit note 4
";

async fn sides() -> (Contracted<Memory>, Contracted<Memory>, Memory) {
    let compiled = contracts::check::notation::compile(CONTRACT).expect("contract");
    let (desk_side, rescue_side) = (
        compiled.side("desk").expect("desk"),
        compiled.side("rescue").expect("rescue"),
    );
    let contract = compiled.into_contract();
    let (a, b) = pair();
    let observer = a.handle();
    let settings = Settings::default();
    let desk = Contracted::start_with(a, contract.clone(), desk_side, &settings)
        .await
        .expect("desk");
    let rescue = Contracted::start_with(b, contract, rescue_side, &settings)
        .await
        .expect("rescue");
    (desk, rescue, observer)
}

fn peer(id: ConversationId) -> ConversationId {
    ConversationId {
        opener: Who::Peer,
        number: id.number,
    }
}

/// Takes entries from a conversation's journal, waiting for them, until it has ended and its
/// journal is empty.
async fn until_ended(side: &Contracted<Memory>, id: ConversationId) -> Vec<Entry> {
    let mut entries = Vec::new();
    loop {
        let mut changes = side.subscribe();
        while let Some(entry) = side.journal(id) {
            entries.push(entry);
        }
        if !side.is_open(id) && !side.journaled().contains(&id) {
            return entries;
        }
        let _ = changes.changed().await;
    }
}

async fn within<T>(future: impl std::future::Future<Output = T>) -> T {
    // The clock is paused and nothing under test reads it, so this fires only when every task
    // waits and `future` cannot finish.
    tokio::time::timeout(Duration::from_secs(3600), future)
        .await
        .expect("happens before every task waits")
}

#[tokio::test(start_paused = true)]
async fn a_conversation_runs_over_its_own_stream_and_the_session_closes() {
    within(async {
        let (desk, rescue, observer) = sides().await;
        let id = desk
            .open("run_command", "Run", vec![b"ls".to_vec()])
            .expect("open");
        rescue
            .until(|engine| !engine.awaiting_me().is_empty())
            .await;
        let theirs = peer(id);
        assert_eq!(
            rescue.journal(theirs).map(|e| e.message.is_some()),
            Some(true)
        );
        let big = vec![b'x'; 40_000];
        rescue
            .send(theirs, "Stdout", vec![big.clone()])
            .expect("Stdout");
        rescue
            .send(theirs, "Exited", vec![b"0".to_vec()])
            .expect("Exited");

        let entries = until_ended(&desk, id).await;
        let labels: Vec<&str> = entries
            .iter()
            .filter_map(|e| e.message.as_ref().map(|m| m.label.as_str()))
            .collect();
        assert_eq!(labels, ["Run", "Stdout", "Exited"]);
        assert_eq!(entries[1].message.as_ref().expect("Stdout").values, [big]);
        while rescue.journal(theirs).is_some() {}

        desk.close();
        rescue.close();
        desk.until(contracts::Engine::is_finished).await;
        rescue.until(contracts::Engine::is_finished).await;
        observer_ended(&observer).await;
        assert!(desk.violations().is_empty() && rescue.violations().is_empty());
    })
    .await;
}

async fn observer_ended(observer: &Memory) {
    use contracts_portal::Session;
    observer.ended().await;
    assert_eq!(observer.open_streams(), 0, "every stream is done");
}

#[tokio::test(start_paused = true)]
async fn the_limit_holds_across_sides_as_streams_finish() {
    within(async {
        let (desk, rescue, _observer) = sides().await;
        for round in 0..5u8 {
            // The opener can open the next once the last one's stream is done.
            let id = loop {
                let mut changes = desk.subscribe();
                match desk.open("run_command", "Run", vec![vec![round]]) {
                    Ok(id) => break id,
                    Err(contracts::Refusal::AtLimit(_)) => {
                        let _ = changes.changed().await;
                    }
                    Err(other) => panic!("{other}"),
                }
            };
            // The limit is one: a second is refused while this one counts.
            assert_eq!(
                desk.open("run_command", "Run", vec![vec![round]]),
                Err(contracts::Refusal::AtLimit("run_command".into()))
            );
            // Open as soon as the opening's start arrives; the rescue's move once it is whole.
            rescue
                .until(|engine| engine.awaiting_me().iter().any(|(c, _)| *c == peer(id)))
                .await;
            while rescue.journal(peer(id)).is_some() {}
            rescue
                .send(peer(id), "Exited", vec![b"0".to_vec()])
                .expect("Exited");
            while rescue.journal(peer(id)).is_some() {}
            let entries = until_ended(&desk, id).await;
            assert_eq!(entries.len(), 2, "round {round}");
        }
        assert!(desk.violations().is_empty() && rescue.violations().is_empty());
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn cancelling_reaches_the_peer() {
    within(async {
        let (desk, rescue, _observer) = sides().await;
        let id = desk
            .open("run_command", "Run", vec![b"yes".to_vec()])
            .expect("open");
        rescue.until(|engine| engine.is_open(peer(id))).await;
        desk.cancel(id, b"enough".to_vec()).expect("cancel");
        let entries = until_ended(&rescue, peer(id)).await;
        assert_eq!(
            entries.last().map(|e| &e.to),
            Some(&Position::Cancelled {
                by: Who::Peer,
                reason: b"enough".to_vec()
            })
        );
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn losing_the_session_ends_open_conversations_as_lost() {
    within(async {
        let (desk, rescue, observer) = sides().await;
        let id = desk
            .open("run_command", "Run", vec![b"sleep".to_vec()])
            .expect("open");
        rescue.until(|engine| engine.is_open(peer(id))).await;
        lose(&observer);
        let entries = until_ended(&desk, id).await;
        assert_eq!(entries.last().map(|e| &e.to), Some(&Position::Lost));
        rescue.until(|engine| !engine.is_open(peer(id))).await;
    })
    .await;
}

#[tokio::test]
async fn a_contract_whose_precedence_does_not_fit_is_not_run() {
    let contract = contracts::check::notation::compile(
        "kind ping = a:Ping\nkind bulk = a:Blob(b bytes 65536)\nlimit ping 20\nlimit bulk 1\nprecede ping bulk\n",
    )
    .expect("contract")
    .into_contract();
    let (a, _b) = pair();
    // Twenty pings' room is more than the whole window: bulk could never write.
    let settings = Settings {
        stream_window_bytes: 1 << 20,
        session_window_bytes: 16 << 20,
        ..Settings::default()
    };
    match Contracted::start_with(a, contract, contracts::Side::Zero, &settings).await {
        Err(contracts_portal::StartError::Unfit(unfit)) => {
            assert_eq!(
                unfit,
                [contracts::check::Unfit::Precedence {
                    kind: "bulk".into(),
                    reserve: 20 << 20
                }]
            );
        }
        Err(other) => panic!("refused for another reason: {other}"),
        Ok(_) => panic!("started"),
    }
}

#[tokio::test]
async fn a_contract_whose_limits_need_more_streams_than_the_community_allows_is_not_run() {
    let contract = contracts::check::notation::compile(
        "kind note = a:Note\nkind run = b:Run\nlimit note 64\nlimit run 64\n",
    )
    .expect("contract")
    .into_contract();
    let (a, _b) = pair();
    // Each side may open 64 conversations, each on a stream of its own, beside its control stream:
    // 65 streams, one past the community's 64. The 65th opening would wait for a stream, and hold
    // back every opening after it.
    let settings = Settings::default();
    let Err(error) = Contracted::start_with(a, contract, contracts::Side::Zero, &settings).await
    else {
        panic!("started");
    };
    let message = error.to_string();
    assert!(
        message.contains("65") && message.contains("64"),
        "the report gives the numbers: {message}"
    );
    match error {
        contracts_portal::StartError::Unfit(unfit) => assert_eq!(
            unfit,
            [contracts::check::Unfit::Streams {
                streams: 65,
                stream_limit: 64
            }]
        ),
        other => panic!("refused for another reason: {other}"),
    }
}

#[tokio::test(start_paused = true)]
async fn conversations_open_at_once_keep_their_numbers_on_both_sides() {
    within(async {
        let (desk, rescue, _observer) = sides().await;
        // Three conversations of one side, open at once, each on a stream of its own: each
        // reaches the peer under its own number, with its own message.
        let ids: Vec<ConversationId> = (0..3u8)
            .map(|n| rescue.open("note", "Note", vec![vec![n]]).expect("open"))
            .collect();
        for (n, id) in (0..3u8).zip(ids) {
            desk.until(|engine| engine.journaled().contains(&peer(id)))
                .await;
            let entry = desk.journal(peer(id)).expect("the note");
            assert_eq!(
                entry.message.map(|sent| sent.values),
                Some(vec![vec![n]]),
                "conversation {id:?}"
            );
        }
    })
    .await;
}
