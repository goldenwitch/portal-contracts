// SPDX-License-Identifier: BUSL-1.1
//! Two members of a group, each running a side of a contract over a real portal: a community
//! deployed on loopback, with its own Dropspots, and Portal used as any application uses it.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use contracts::check::Session as Settings;
use contracts::{ConversationId, Engine, Entry, Position, Who};
use contracts_portal::Contracted;
use portal::core::extensions::Extensions;
use portal::manifest::{
    Community, Dropspot as Listed, Host, Lifecycle, Manifest, ManifestSettings, Quorum, Session,
    Version,
};
use portal::{End, Find, GROUP_SECRET_BYTES, Member, Portal, PortalKey};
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
precede note run_command
";

const DROPSPOTS: usize = 2;

fn dropspot_ip(index: usize) -> Ipv4Addr {
    Ipv4Addr::new(127, 0, 0, 2 + index as u8)
}

fn settings(port: u16) -> ManifestSettings {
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
        session: Session {
            stream_limit: 16,
            stream_total: 1 << 20,
            stream_window_bytes: 1 << 20,
            session_window_bytes: 1 << 24,
        },
        extensions: Extensions::none(),
    }
}

/// Serves the community's Dropspots, all on one port free at each of their addresses, and
/// mints its manifest.
fn deploy() -> (Manifest, Vec<Dropspot>) {
    let served = DropspotSettings::of(&settings(0).community);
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
            let manifest = Manifest::new(settings(port)).expect("manifest");
            return (manifest, dropspots);
        }
    }
    panic!("no port was free at every Dropspot address");
}

/// Two portals of one group, each finding the other by both roles.
fn portals(manifest: &Manifest) -> (Portal, Portal) {
    let mut secret = [7u8; GROUP_SECRET_BYTES];
    let key =
        PortalKey::from_secret(manifest.clone(), "contracts".to_owned(), &mut secret).expect("key");
    let file = key.to_file();
    let find = || Find::pitch(&[SocketAddr::from((Ipv4Addr::LOCALHOST, 0))]).and(Find::catch());
    let connect = || {
        Member::from_key(PortalKey::from_file(&file).expect("key file"))
            .connect(find())
            .expect("connect")
    };
    (connect(), connect())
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

/// How long the test may take before it counts as hung. Real portals run on the wall clock, so
/// the limit is a guard against a hang, not a measure of speed: it is set far past what the test
/// takes, a few seconds, so that a loaded machine does not fail it.
const HUNG: Duration = Duration::from_secs(600);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_members_hold_a_contract_over_real_portals() {
    tokio::time::timeout(HUNG, async {
        let (manifest, _dropspots) = deploy();
        let (a, b) = portals(&manifest);
        let compiled = contracts::check::notation::compile(CONTRACT).expect("contract");
        let (desk_side, rescue_side) = (
            compiled.side("desk").expect("desk"),
            compiled.side("rescue").expect("rescue"),
        );
        let contract = compiled.into_contract();
        let end = contract.kind("run_command").expect("run_command").end();
        let community = manifest.settings().session;
        let settings = Settings {
            stream_limit: community.stream_limit,
            stream_total: community.stream_total,
            stream_window_bytes: community.stream_window_bytes,
            session_window_bytes: community.session_window_bytes,
        };
        assert_eq!(contract.fits(&settings), Ok(()));
        let (desk, rescue) = tokio::join!(
            Contracted::start(a, contract.clone(), desk_side, &settings),
            Contracted::start(b, contract, rescue_side, &settings)
        );
        let (desk, rescue) = (desk.expect("desk"), rescue.expect("rescue"));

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
            let ended = side.session().state().settled().await;
            assert_eq!(ended.ended(), Some(End::Delivered), "{ended:?}");
            assert!(side.violations().is_empty());
        }
    })
    .await
    .expect("in time");
}
