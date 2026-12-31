// SPDX-License-Identifier: BUSL-1.1
//! Two members of a group, each running a side of a contract over a real portal: a community
//! deployed on loopback, with its own Dropspots, and Portal used as any application uses it.

use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use contracts::{Contract, ConversationId, Engine, Entry, Position, Who};
use contracts_portal::{Contracted, EXTENSION, StartError};
use portal::manifest::{
    Community, Dropspot as Listed, Host, Lifecycle, Manifest, ManifestSettings, Quorum, Session,
    Version,
};
use portal::{
    End, Extension, Extensions, GROUP_SECRET_BYTES, NotStarted, Portal, PortalKey, Surface,
};
use portal_dropspot::{Dropspot, Settings as DropspotSettings};

const CONTRACT: &str = "\
kind run_command = desk:Run(argv bytes 64) running
running = output running / outcome
output  = rescue:Stdout(bytes bytes 65536) / rescue:Stderr(bytes bytes 65536)
outcome = rescue:Exited(code bytes 4) / rescue:Failed(reason bytes 64)
kind note = rescue:Note(text bytes 64)
cancel run_command desk 64
limit run_command 2
limit note 4
pace run_command rescue 4
";

const DROPSPOTS: usize = 2;

fn dropspot_ip(index: usize) -> Ipv4Addr {
    Ipv4Addr::new(127, 0, 0, 2 + index as u8)
}

fn session() -> Session {
    Session {
        stream_limit: 16,
        stream_total: 1 << 20,
        stream_window_bytes: 1 << 20,
        session_window_bytes: 1 << 24,
    }
}

fn settings(port: u16, extensions: Extensions, session: Session) -> ManifestSettings {
    ManifestSettings {
        name: "urn:portal:test:contracts".to_owned(),
        version: Version {
            major: 1,
            minor: 0,
            patch: 0,
        },
        dropspots: (0..DROPSPOTS)
            .map(|index| Listed {
                host: Host::Ipv4(dropspot_ip(index)),
            })
            .collect(),
        community: Community {
            slots_per_dropspot: 8,
            slot_size_bytes: 4096,
            dropspots_written_per_round: DROPSPOTS as u64,
            dropspots_read_per_poll: DROPSPOTS as u64,
            journal_entries: 32,
            opened_journal_entries: 256,
            window_rounds: 3,
            round_period_ms: 100,
            knock_lifetime_ms: 120_000,
            dial_address_limit: 4,
            request_deadline_ms: 2_000,
            well_known_port: port,
            write_path: "/dropspot/write".to_owned(),
            read_path: "/dropspot/read".to_owned(),
            quorum: Quorum {
                numerator: 1,
                denominator: 2,
            },
            round_quorum: Quorum {
                numerator: 2,
                denominator: 3,
            },
        },
        lifecycle: Lifecycle::from_ordered([600, 10, 10, 10, 4]),
        session,
        extensions,
    }
}

/// Serves the community's Dropspots, all on one port free at each of their addresses, and
/// mints its manifest with `extensions`.
fn deploy(extensions: Extensions) -> (Manifest, Vec<Dropspot>) {
    deploy_in(extensions, session())
}

/// As [`deploy`], with these `[session]` settings.
fn deploy_in(extensions: Extensions, session: Session) -> (Manifest, Vec<Dropspot>) {
    let served = DropspotSettings::of(&settings(0, Extensions::none(), session).community);
    for _ in 0..20 {
        let first = Dropspot::serve(SocketAddr::from((dropspot_ip(0), 0)), served.clone())
            .expect("a loopback address binds");
        let port = first.local_addr().expect("bound").port();
        let mut dropspots = vec![first];
        for index in 1..DROPSPOTS {
            match Dropspot::serve(SocketAddr::from((dropspot_ip(index), port)), served.clone()) {
                Ok(next) => dropspots.push(next),
                Err(_) => break,
            }
        }
        if dropspots.len() == DROPSPOTS {
            let manifest = Manifest::new(settings(port, extensions, session)).expect("manifest");
            return (manifest, dropspots);
        }
    }
    panic!("no port was free at every Dropspot address");
}

/// The contract both members hold.
fn contract() -> contracts::check::notation::Compiled {
    contracts::check::notation::compile(CONTRACT).expect("contract")
}

/// A group's `portal.key`, in the community of `manifest`.
fn key_file(manifest: &Manifest) -> Vec<u8> {
    let mut secret = [7u8; GROUP_SECRET_BYTES];
    let key =
        PortalKey::from_secret(manifest.clone(), "contracts".to_owned(), &mut secret).expect("key");
    key.to_file().to_vec()
}

/// A community minted with `contract`, and its Dropspots.
fn deploy_with(contract: &Contract) -> (Manifest, Vec<Dropspot>) {
    deploy(contracts_portal::extensions(contract))
}

/// A portal of the group whose key file is `file`, reached on loopback.
fn portal(file: &[u8]) -> Portal {
    let key = PortalKey::from_file(file).expect("key file");
    Portal::open(
        key,
        Surface::listen(&[SocketAddr::from((Ipv4Addr::LOCALHOST, 0))]),
    )
    .expect("open")
}

/// Two portals of a group of the community of `manifest`.
fn portals(manifest: &Manifest) -> (Portal, Portal) {
    let file = key_file(manifest);
    (portal(&file), portal(&file))
}

/// Whether `future` is still waiting, polled once.
async fn pending(future: impl Future) -> bool {
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|context| {
        std::task::Poll::Ready(future.as_mut().poll(context).is_pending())
    })
    .await
}

fn peer(id: ConversationId) -> ConversationId {
    ConversationId {
        opener: Who::Peer,
        number: id.number,
    }
}

/// Takes a conversation's journal, waiting for entries, until it has ended and the journal is
/// empty.
async fn until_ended(side: &Contracted<Portal>, id: ConversationId) -> Vec<Entry> {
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

/// Whether it is this side's move in a conversation, which holds once its last message is
/// whole.
fn mine(id: ConversationId) -> impl Fn(&Engine) -> bool {
    move |engine: &Engine| engine.awaiting_me().iter().any(|(c, _)| *c == id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_members_hold_a_contract_over_real_portals() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let compiled = contract();
        let (desk_side, rescue_side) = (
            compiled.side("desk").expect("desk"),
            compiled.side("rescue").expect("rescue"),
        );
        let contract = compiled.into_contract();
        let end = contract.kind("run_command").expect("run_command").end();
        let (manifest, _dropspots) = deploy_with(&contract);
        let (a, b) = portals(&manifest);
        // Each side reads the contract its community carries, and starts once the session has.
        let (desk, rescue) = tokio::join!(
            Contracted::start(a, desk_side),
            Contracted::start(b, rescue_side)
        );
        let (desk, rescue) = (desk.expect("desk"), rescue.expect("rescue"));
        assert_eq!(desk.contract(), contract);
        assert!(desk.session().state().now().progress.established > 0);

        // A command whose output is paced, and larger than one part of a message.
        let id = desk
            .open("run_command", "Run", vec![b"yes".to_vec()])
            .expect("open");
        let theirs = peer(id);
        rescue.until(mine(theirs)).await;
        while rescue.journal(theirs).is_some() {}
        let line = vec![b'y'; 40_000];
        let sending = async {
            for _ in 0..12 {
                rescue.until(mine(theirs)).await;
                rescue
                    .send(theirs, "Stdout", vec![line.clone()])
                    .expect("within credit");
                while rescue.journal(theirs).is_some() {}
            }
            // A note from the rescue, on a stream of its own, while the command runs.
            let note = rescue
                .open("note", "Note", vec![b"still here".to_vec()])
                .expect("note");
            desk.until(|engine| engine.kind_of(peer(note)).is_some())
                .await;
            let notes = until_ended(&desk, peer(note)).await;
            assert_eq!(
                notes[0].message.as_ref().map(|m| m.values.clone()),
                Some(vec![b"still here".to_vec()])
            );
            while rescue.journal(note).is_some() {}
            rescue.until(mine(theirs)).await;
            rescue
                .send(theirs, "Exited", vec![b"0".to_vec()])
                .expect("Exited");
            while rescue.journal(theirs).is_some() {}
        };
        // The desk takes the output as it arrives, which grants the rescue more.
        let (entries, ()) = tokio::join!(until_ended(&desk, id), sending);
        let output: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.message.as_ref().is_some_and(|m| m.label == "Stdout"))
            .collect();
        assert_eq!(output.len(), 12);
        assert!(
            output
                .iter()
                .all(|e| e.message.as_ref().expect("Stdout").values == [line.clone()])
        );
        assert_eq!(entries.last().map(|e| &e.to), Some(&Position::State(end)));

        // A cancelled command.
        let cancelled = desk
            .open("run_command", "Run", vec![b"sleep".to_vec()])
            .expect("open");
        rescue.until(mine(peer(cancelled))).await;
        desk.cancel(cancelled, b"enough".to_vec()).expect("cancel");
        let entries = until_ended(&rescue, peer(cancelled)).await;
        assert_eq!(
            entries.last().map(|e| &e.to),
            Some(&Position::Cancelled {
                by: Who::Peer,
                reason: b"enough".to_vec()
            })
        );
        while desk.journal(cancelled).is_some() {}

        // Both close, and the session ends with everything delivered.
        desk.close();
        rescue.close();
        desk.until(Engine::is_finished).await;
        rescue.until(Engine::is_finished).await;
        for side in [&desk, &rescue] {
            let ended = side.session().state().ended().await;
            assert_eq!(ended, End::Delivered);
            assert!(side.violations().is_empty());
        }
    })
    .await
    .expect("in time");
}

/// A side starts only once the session has: alone, it waits, however long its portal looks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_waits_for_its_session_to_start() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let compiled = contract();
        let desk_side = compiled.side("desk").expect("desk");
        let rescue_side = compiled.side("rescue").expect("rescue");
        let (manifest, _dropspots) = deploy_with(compiled.contract());
        let file = key_file(&manifest);
        let alone = portal(&file);
        let mut looking = alone.state();
        let starting = Contracted::start(alone, desk_side);
        let mut starting = std::pin::pin!(starting);
        // It looks: it reads the Dropspots, and they store what it publishes. No one answers.
        let looked = async {
            looking
                .until(|state| state.catch.reads > 0 && state.writes.stored > 0)
                .await
                .expect("it looked");
        };
        tokio::select! {
            biased;
            started = &mut starting => panic!("started alone: {:?}", started.map(|_| ())),
            () = looked => {}
        }
        assert!(pending(&mut starting).await);
        // Once its peer comes, both start.
        let (desk, rescue) = tokio::join!(starting, Contracted::start(portal(&file), rescue_side));
        assert!(desk.is_ok() && rescue.is_ok());
    })
    .await
    .expect("in time");
}

/// A session that ends before it starts says so, and how.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_on_a_portal_closed_before_any_peer_does_not_start() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let compiled = contract();
        let (manifest, _dropspots) = deploy_with(compiled.contract());
        let file = key_file(&manifest);
        let closed = portal(&file);
        closed.close();
        let started = Contracted::start(closed, compiled.side("desk").expect("desk")).await;
        assert!(
            matches!(
                started,
                Err(StartError::NotStarted(NotStarted(End::Delivered)))
            ),
            "{:?}",
            started.map(|_| ())
        );
    })
    .await
    .expect("in time");
}

/// A community minted without a contract, or with bytes that are none, starts no side: it is
/// refused before the portal waits for any peer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_needs_the_contract_its_community_carries() {
    let side = contract().side("desk").expect("desk");
    let (bare, _bare_dropspots) = deploy(Extensions::none());
    let none = portal(&key_file(&bare));
    let refused = Contracted::start(none, side).await;
    assert!(
        matches!(refused, Err(StartError::NoContract)),
        "{:?}",
        refused.map(|_| ())
    );
    let junk = Extensions::new(
        [(
            EXTENSION.to_owned(),
            Extension::new(b"no contract".to_vec()),
        )]
        .into(),
    )
    .expect("extensions");
    let (junked, _junked_dropspots) = deploy(junk);
    let unreadable = portal(&key_file(&junked));
    let refused = Contracted::start(unreadable, side).await;
    assert!(
        matches!(refused, Err(StartError::UnreadableContract(_))),
        "{:?}",
        refused.map(|_| ())
    );
}

/// *A contract includes another*: a library's bindings and an application's run over one real
/// session, whose community carries the application's contract.
#[tokio::test(flavor = "multi_thread")]
async fn an_included_library_runs_beside_an_application_over_portals() {
    use contracts_screen_tests::{Viewer, shown, viewer};
    use contracts_typed_tests::rescue::{self, Press, Pressed, input};

    let (seen, _news) = tokio::sync::mpsc::unbounded_channel();
    let (manifest, _dropspots) = deploy_with(&rescue::contract());
    let (one, other) = portals(&manifest);
    let (desk, machine) = tokio::join!(
        Contracted::start(one, rescue::desk::SIDE),
        Contracted::start(other, rescue::machine::SIDE)
    );
    let desk = rescue::desk::Bindings {
        input: input::Desk::<()>::new(),
        remote: viewer(&seen),
    }
    .run(desk.expect("the desk's side"))
    .expect("the desk's bindings");
    let _machine = rescue::machine::Bindings {
        input: input::Machine::new(input::MachineSources {
            context: |_| (),
            pressing: |_, press: Press| {
                let at = press.line.len() as u64;
                contracts_behaviors::typed::stock::once(async move { Pressed { at }.into() })
            },
        }),
        remote: shown(&seen),
    }
    .run(machine.expect("the machine's side"))
    .expect("the machine's bindings");

    let line = "ls -l".to_owned();
    let mut typed = desk.input.open_awaited(Press { line }, ()).expect("opened");
    let viewer = Viewer::new(desk.remote.clone());
    let (seen, pressed, answered) = tokio::join!(viewer.see(40), viewer.press(3), typed.next());
    assert_eq!(seen.expect("opened").0, (0..40).collect::<Vec<u64>>());
    assert_eq!(pressed, Ok(()));
    let answer = input::Received::Pressed(Pressed { at: 5 });
    assert_eq!(answered, contracts_behaviors::typed::Next::Received(answer));
}

/// A session with the least settings the contract fits, in which nothing that one side was sent in
/// its transfers is ever read. Each message the contract allows the other side is still sent and
/// answered, and nothing waits for the session's window.
#[tokio::test]
async fn nothing_waits_behind_transfers_that_are_never_read() {
    const COPIES: usize = 12;
    let contract = contracts::check::notation::compile(
        "\
kind copy = machine:Copy sending
sending = desk:Data(data bytes 8192) sending / desk:Sent
kind stop = desk:Stop(number u64) stopping
stopping = machine:Stopped
kind look = desk:Look(name text 64) looking
looking = machine:Seen
limit copy 12
limit stop 2
limit look 2
pace copy desk 64
",
    )
    .expect("contract");
    let (desk, machine) = (
        contract.side("desk").expect("desk"),
        contract.side("machine").expect("machine"),
    );
    let contract = contract.into_contract();
    let window = 1 << 16;
    let session = contracts_portal::session(
        &contract,
        Session {
            stream_window_bytes: window,
            ..session()
        },
    );
    let (manifest, _dropspots) = deploy_in(contracts_portal::extensions(&contract), session);
    let (a, b) = portals(&manifest);
    tokio::time::timeout(Duration::from_secs(60), async {
        let (desk, machine) =
            tokio::try_join!(Contracted::start(a, desk), Contracted::start(b, machine))
                .expect("start");
        for _ in 0..COPIES {
            machine.open("copy", "Copy", vec![]).expect("copy");
        }
        // The desk sends all that credit allows it, which is more than a stream's window.
        desk.until(|engine| engine.awaiting_me().len() == COPIES)
            .await;
        for number in 0..COPIES as u64 {
            let id = ConversationId {
                opener: Who::Peer,
                number,
            };
            for _ in 0..64 {
                desk.send(id, "Data", vec![vec![0; 8192]])
                    .expect("in credit");
            }
        }
        // Every transfer fills its stream's window, less what the machine's adapter read ahead.
        let mut state = desk.session().state();
        let full = COPIES as u64 * window * 9 / 10;
        state
            .until(|now| now.progress.written - now.progress.acked >= full)
            .await
            .expect("filled");

        for _ in 0..4 {
            let look = desk
                .open("look", "Look", vec![b"name".to_vec()])
                .expect("look");
            let stop = desk.open("stop", "Stop", vec![vec![0; 8]]).expect("stop");
            for (id, answer) in [(peer(look), "Seen"), (peer(stop), "Stopped")] {
                machine.until(mine(id)).await;
                machine.send(id, answer, vec![]).expect("answer");
                until_ended(&machine, id).await;
            }
            until_ended(&desk, look).await;
            until_ended(&desk, stop).await;
            // Each counts until its stream is done.
            desk.until(|engine| engine.kind_of(stop).is_none() && engine.kind_of(look).is_none())
                .await;
        }
        assert!(desk.violations().is_empty() && machine.violations().is_empty());
    })
    .await
    .expect("in time");
}

/// The peer abandons a conversation that this side has sent all of, while some of that still
/// waits for the stream's window.
#[tokio::test]
async fn a_conversation_abandoned_before_all_of_it_is_written_is_let_go() {
    // Much of it still waits in the engine.
    abandoned_after(&[65536; 40]).await;
    // Only its end waits, and the stream's writer has it. The machine reads one message, and a part
    // of the next, so 1 MiB is filled within the last frames.
    let mut sizes = [65536; 18];
    sizes[16..].copy_from_slice(&[64_536, 24_000]);
    abandoned_after(&sizes).await;
}

/// It sends a message of each of these many bytes.
async fn abandoned_after(sizes: &[usize]) {
    let compiled = contracts::check::notation::compile(
        "\
kind copy = machine:Copy sending
sending = desk:Data(data bytes 65536) sending / desk:Sent
limit copy 1
pace copy desk 64
",
    )
    .expect("contract");
    let sides = ["desk", "machine"].map(|name| compiled.side(name).expect("a side"));
    let contract = compiled.into_contract();
    let (manifest, _dropspots) = deploy_with(&contract);
    let (a, b) = portals(&manifest);
    tokio::time::timeout(Duration::from_secs(60), async {
        let (desk, machine) = tokio::try_join!(
            Contracted::start(a, sides[0]),
            Contracted::start(b, sides[1])
        )
        .expect("start");
        let first = machine.open("copy", "Copy", vec![]).expect("copy");
        let id = peer(first);
        desk.until(mine(id)).await;
        // More than the stream's window of 1 MiB, and the end.
        for &size in sizes {
            desk.send(id, "Data", vec![vec![0; size]]).expect("Data");
        }
        desk.send(id, "Sent", vec![]).expect("Sent");
        while desk.journal(id).is_some() {}
        let mut state = desk.session().state();
        state
            .until(|now| now.progress.written - now.progress.acked >= 1 << 20)
            .await
            .expect("filled");
        // The stream's reader leaves once all is with the writer, and then only the writer can tell.
        // Were it slower than this, the test would pass all the same.
        tokio::time::sleep(Duration::from_millis(100)).await;

        machine.abandon(first).expect("abandon");
        while machine.journal(first).is_some() {}
        desk.until(|engine| engine.kind_of(id).is_none()).await;

        // Its kind has room for the next, and the session ends.
        machine
            .until(|engine| engine.kind_of(first).is_none())
            .await;
        let next = machine.open("copy", "Copy", vec![]).expect("the next");
        desk.until(mine(peer(next))).await;
        machine.abandon(next).expect("abandon");
        until_ended(&desk, peer(next)).await;
        while machine.journal(next).is_some() {}
        for side in [&desk, &machine] {
            side.close();
        }
        for side in [&desk, &machine] {
            side.session().state().ended().await;
        }
    })
    .await
    .expect("in time");
}
