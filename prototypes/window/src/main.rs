// SPDX-License-Identifier: BUSL-1.1
//! How long a short message and a picture wait while long transfers fill a session, for each way
//! of ordering them, over real portals on a slow link in memory and simulated time. See README.md.

use std::{
    collections::HashMap,
    future::Future,
    io,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};

use contracts::check::{Session as Settings, notation};
use contracts::{ConversationId, Who};
use contracts_portal::{Contracted, Ended, Session, Stream};
use portal::manifest::{
    Community, Dropspot as Listed, Host, Lifecycle, Manifest, ManifestSettings, Quorum,
    Session as Table, Version,
};
use portal::testing::{Network, SEND_WINDOW, Shape};
use portal::{GROUP_SECRET_BYTES, NotStarted, Portal, PortalKey, PortalStream, Surface};
use portal_dropspot::{Dropspot, Settings as DropspotSettings};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, sleep, timeout};

const APP: &str = include_str!("../app.contract");
const MIB: u64 = 1 << 20;
const COPIES: usize = 16;
/// A picture is this many tiles, of 32 KiB each.
const TILES: usize = 10;

/// A portal whose streams each take the priority of their conversation's kind.
struct Ranked(Portal, fn(&str) -> i32);

struct RankedStream {
    stream: PortalStream,
    rank: fn(&str) -> i32,
    /// The stream's first bytes, until they name its kind.
    first: Option<Vec<u8>>,
}

impl RankedStream {
    fn see(&mut self, bytes: &[u8]) {
        let Some(first) = &mut self.first else { return };
        first.extend_from_slice(bytes);
        // An `Opening`: its length, tag 1, and its kind's length and name, each below 128.
        if first.len() > 3 && first.len() > 3 + usize::from(first[2]) {
            if first[1] == 1 {
                let kind = String::from_utf8_lossy(&first[3..3 + usize::from(first[2])]);
                self.stream.set_priority((self.rank)(&kind));
            }
            self.first = None;
        }
    }
}

impl AsyncRead for RankedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.stream).poll_read(cx, buf);
        self.see(&buf.filled()[before..]);
        polled
    }
}

impl AsyncWrite for RankedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.first.is_some() {
            self.see(bytes);
        }
        Pin::new(&mut self.stream).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

impl Stream for RankedStream {
    fn number(&self) -> u64 {
        self.stream.number()
    }
    fn reset(&self, code: u64) {
        self.stream.reset(code);
    }
    fn reset_by_peer(&self) -> Option<u64> {
        self.stream.reset_by_peer()
    }
    fn done(&self) -> impl Future<Output = ()> + Send + 'static {
        Stream::done(&self.stream)
    }
    fn close(self) -> impl Future<Output = Ended> + Send + 'static {
        Stream::close(self.stream)
    }
}

impl Session for Ranked {
    type Stream = RankedStream;
    async fn open_stream(&self) -> io::Result<RankedStream> {
        let stream = self.0.open_stream().await?;
        Ok(RankedStream {
            stream,
            rank: self.1,
            first: Some(Vec::new()),
        })
    }
    async fn accept_stream(&self) -> Option<RankedStream> {
        let stream = self.0.accept_stream().await?;
        Some(RankedStream {
            stream,
            rank: self.1,
            first: Some(Vec::new()),
        })
    }
    fn close(&self) {
        Session::close(&self.0);
    }
    fn unacked(&self) -> u64 {
        Session::unacked(&self.0)
    }
    fn started(&self) -> impl Future<Output = Result<(), NotStarted>> + Send + 'static {
        Session::started(&self.0)
    }
    fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        Session::ended(&self.0)
    }
}

#[derive(Clone, Copy)]
struct Way {
    name: &'static str,
    /// Lines added to the contract.
    lines: &'static str,
    /// `session_window_bytes`, or none for the contract's own room.
    window: Option<u64>,
    /// `stream_window_bytes` as the reserve counts it: a smaller one makes a smaller reserve.
    counted: u64,
    rank: fn(&str) -> i32,
}

const PRECEDE: &str = "precede stop copy\nprecede stop look\n";

fn level(_: &str) -> i32 {
    0
}
/// `stop` first, then the picture, then the rest.
fn ranks(kind: &str) -> i32 {
    match kind {
        "stop" => 2,
        "view" => 1,
        _ => 0,
    }
}
/// What is marked as background after the rest.
fn background(kind: &str) -> i32 {
    -i32::from(kind == "copy")
}

const WAYS: [Way; 7] = [
    Way {
        name: "nothing, 16 MiB",
        lines: "",
        window: Some(16 * MIB),
        counted: MIB,
        rank: level,
    },
    Way {
        name: "`precede` today, 32 MiB",
        lines: PRECEDE,
        window: Some(32 * MIB),
        counted: MIB,
        rank: level,
    },
    Way {
        name: "`precede` today, without the line for `look`, 32 MiB",
        lines: "precede stop copy\n",
        window: Some(32 * MIB),
        counted: MIB,
        rank: level,
    },
    Way {
        name: "`precede`, smaller reserve, 16 MiB",
        lines: PRECEDE,
        window: Some(16 * MIB),
        counted: 4096,
        rank: level,
    },
    Way {
        name: "transport priorities, 16 MiB",
        lines: "",
        window: Some(16 * MIB),
        counted: MIB,
        rank: ranks,
    },
    Way {
        name: "room for everything",
        lines: "",
        window: None,
        counted: MIB,
        rank: level,
    },
    Way {
        name: "room, copies in the background",
        lines: "",
        window: None,
        counted: MIB,
        rank: background,
    },
];

/// Quinn's `send_window` as Portal leaves it, and one that holds a whole session's window.
const QUINN: [(&str, Option<u64>); 2] = [
    ("Portal as it is", None),
    ("QUIC's send window raised", Some(64 * MIB)),
];
/// How many times each way is measured, each with other losses.
const RUNS: u64 = 10;

#[derive(Clone, Copy, PartialEq)]
enum Load {
    /// The machine takes every copy as it arrives.
    Read,
    /// As `Read`, and the desk opens a `look` just before each `stop`.
    Look,
    /// The machine takes none of the copies.
    Stalled,
    /// As `Stalled`, and the desk opens a `look` just before each `stop`.
    StalledLook,
}

async fn connect(way: &Way, network: &Network) -> [Contracted<Ranked>; 2] {
    let compiled = notation::compile(&format!("{APP}{}", way.lines)).expect("contract");
    let (desk, machine) = (
        compiled.side("desk").expect("desk"),
        compiled.side("machine").expect("machine"),
    );
    let contract = compiled.into_contract();
    let base = Settings {
        stream_limit: 64,
        stream_window_bytes: MIB,
        ..Settings::default()
    };
    let window = way.window.unwrap_or_else(|| {
        contract
            .room(desk, &base)
            .max(contract.room(machine, &base))
    });
    let session = Table {
        stream_limit: 64,
        stream_total: 1 << 20,
        stream_window_bytes: MIB,
        session_window_bytes: window,
    };
    let port = 4433;
    let community = Community {
        slots_per_dropspot: 8,
        slot_size_bytes: 4096,
        dropspots_written_per_round: 1,
        dropspots_read_per_poll: 1,
        journal_entries: 32,
        opened_journal_entries: 256,
        window_rounds: 3,
        round_period_ms: 100,
        knock_lifetime_ms: 120_000,
        dial_address_limit: 4,
        request_deadline_ms: 2_000,
        well_known_port: port,
        write_path: "/w".into(),
        read_path: "/r".into(),
        quorum: Quorum {
            numerator: 1,
            denominator: 2,
        },
        round_quorum: Quorum {
            numerator: 2,
            denominator: 3,
        },
    };
    let spot = Ipv4Addr::new(127, 0, 0, 2);
    let served = Dropspot::serve_on(
        network,
        SocketAddr::from((spot, port)),
        DropspotSettings::of(&community),
    );
    std::mem::forget(served.expect("dropspot"));
    let manifest = Manifest::new(ManifestSettings {
        name: "urn:portal:test:window".into(),
        version: Version {
            major: 1,
            minor: 0,
            patch: 0,
        },
        dropspots: vec![Listed {
            host: Host::Ipv4(spot),
        }],
        community,
        lifecycle: Lifecycle::from_ordered([600, 60, 60, 60, 4]),
        session,
        extensions: contracts_portal::extensions(&contract),
    })
    .expect("manifest");
    let open = || {
        let mut secret = [7u8; GROUP_SECRET_BYTES];
        let key =
            PortalKey::from_secret(manifest.clone(), "window".into(), &mut secret).expect("key");
        let listen = Surface::listen(&[SocketAddr::from((Ipv4Addr::LOCALHOST, 0))]);
        network.member(key).open(listen).expect("portal")
    };
    let settings = Settings {
        stream_window_bytes: way.counted,
        session_window_bytes: window,
        ..base
    };
    let start =
        |side| Contracted::start_with(Ranked(open(), way.rank), contract.clone(), side, &settings);
    let (a, b) = tokio::join!(start(desk), start(machine));
    [a.expect("desk"), b.expect("machine")]
}

/// Sends the desk's copies and pictures whenever the contract lets it.
async fn desk(side: Arc<Contracted<Ranked>>, taken: Arc<Mutex<HashMap<ConversationId, Instant>>>) {
    let mut changes = side.subscribe();
    let mut tiles: HashMap<ConversationId, usize> = HashMap::new();
    loop {
        changes.borrow_and_update();
        for id in side.journaled() {
            while let Some(entry) = side.journal(id) {
                if entry.message.as_ref().is_some_and(|m| m.label == "Stopped") {
                    taken.lock().expect("lock").insert(id, Instant::now());
                }
            }
        }
        for (id, _) in side.awaiting_me() {
            match side.kind_of(id).as_deref() {
                Some("copy") => side.send(id, "Data", vec![vec![0; 8192]]).expect("Data"),
                Some("view") => {
                    let drawn = tiles.entry(id).or_default();
                    if *drawn == TILES {
                        *drawn = 0;
                        side.send(id, "Drawn", vec![]).expect("Drawn");
                    } else {
                        *drawn += 1;
                        side.send(id, "Tile", vec![vec![0; 32768]]).expect("Tile");
                    }
                }
                _ => {}
            }
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

#[derive(Default)]
struct Seen {
    /// The bytes of copies the machine took.
    copied: u64,
    /// How long each picture took, from when it was asked for.
    pictures: Vec<Duration>,
}

/// Answers the desk, and takes the copies unless they are stalled.
async fn machine(side: Arc<Contracted<Ranked>>, stalled: bool, seen: Arc<Mutex<Seen>>) {
    let mut changes = side.subscribe();
    let mut asked = Instant::now();
    loop {
        changes.borrow_and_update();
        for id in side.journaled() {
            let kind = side.kind_of(id);
            if stalled && kind.as_deref() == Some("copy") && id.opener == Who::Me {
                // Its own `Copy` is taken, and nothing of the desk's.
                if side.next_is_peers(id) {
                    continue;
                }
                side.journal(id);
                continue;
            }
            while let Some(entry) = side.journal(id) {
                let Some(message) = entry.message else {
                    continue;
                };
                match message.label.as_str() {
                    "Stop" => side.send(id, "Stopped", vec![]).expect("Stopped"),
                    "Look" => side.send(id, "Seen", vec![]).expect("Seen"),
                    "Data" => seen.lock().expect("lock").copied += 8192,
                    "Drawn" => {
                        seen.lock().expect("lock").pictures.push(asked.elapsed());
                        asked = Instant::now();
                        side.send(id, "Next", vec![]).expect("Next");
                    }
                    _ => {}
                }
            }
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

fn milliseconds(mut times: Vec<Option<Duration>>) -> String {
    times.sort_by_key(|t| t.unwrap_or(Duration::MAX));
    let show =
        |t: Option<Duration>| t.map_or("never".into(), |t| format!("{:.0}", t.as_secs_f64() * 1e3));
    if times.is_empty() {
        return "none | none | none".into();
    }
    format!(
        "{} | {} | {}",
        show(times[times.len() / 2]),
        show(times[times.len() * 95 / 100]),
        show(times[times.len() - 1])
    )
}

#[derive(Default)]
struct Measured {
    stops: Vec<Option<Duration>>,
    pictures: Vec<Option<Duration>>,
    rate: f64,
}

async fn measure(way: Way, load: Load, shape: Shape, copies: usize) -> Measured {
    let stalled = matches!(load, Load::Stalled | Load::StalledLook);
    let look = matches!(load, Load::Look | Load::StalledLook);
    let network = Network::new();
    let [a, b] = connect(&way, &network).await.map(Arc::new);
    network.shape(shape);
    let answered = Arc::new(Mutex::new(HashMap::new()));
    let seen = Arc::new(Mutex::new(Seen::default()));
    tokio::spawn(desk(a.clone(), answered.clone()));
    tokio::spawn(machine(b.clone(), stalled, seen.clone()));
    b.open("view", "Show", vec![]).expect("view");
    for _ in 0..copies {
        b.open("copy", "Copy", vec![b"name".to_vec()])
            .expect("copy");
    }
    // Long enough for the transfers to fill what they can.
    let warm = Duration::from_secs(if stalled { 30 } else { 10 });
    sleep(warm).await;
    let (copied, drawn) = {
        let seen = seen.lock().expect("lock");
        (seen.copied, seen.pictures.len())
    };
    let started = Instant::now();
    let mut waits = Vec::new();
    for _ in 0..40 {
        if look {
            // At its limit where the ones before still wait, which is refused.
            let _ = a.open("look", "Look", vec![b"name".to_vec()]);
        }
        let sent = Instant::now();
        let id = a.open("stop", "Stop", vec![vec![0; 8]]);
        let wait = match id {
            Ok(id) => timeout(Duration::from_secs(10), async {
                loop {
                    if let Some(at) = answered.lock().expect("lock").get(&id) {
                        return *at - sent;
                    }
                    sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .ok(),
            Err(_) => None,
        };
        waits.push(wait);
        if wait.is_none() {
            break;
        }
        sleep(Duration::from_millis(170)).await;
    }
    // The copies and the pictures go on for a while longer, to be counted.
    sleep(Duration::from_secs(5)).await;
    let seen = seen.lock().expect("lock");
    let rate = (seen.copied - copied) as f64 / started.elapsed().as_secs_f64() / 1e6;
    let pictures = seen.pictures[drawn..].iter().map(|t| Some(*t)).collect();
    Measured {
        stops: waits,
        pictures,
        rate,
    }
}

fn table(link: &str, what: &str, shape: Shape, load: Load, ways: &[(Way, usize)]) {
    println!("\n{link}; {what}\n");
    println!(
        "| | Way | `stop`, median ms | 95% within | longest | picture, median ms | 95% within | longest | copies, MB/s |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (quinn, window) in QUINN {
        *SEND_WINDOW.lock().expect("lock") = window;
        for (way, copies) in ways {
            let mut all = Measured::default();
            for run in 0..RUNS {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .start_paused(true)
                    .build()
                    .expect("runtime");
                let shape = Shape {
                    seed: run + 1,
                    ..shape
                };
                let one = runtime.block_on(measure(*way, load, shape, *copies));
                all.stops.extend(one.stops);
                all.pictures.extend(one.pictures);
                all.rate += one.rate / RUNS as f64;
            }
            let of = if ways.len() == WAYS.len() {
                String::new()
            } else {
                format!(", {copies} copies")
            };
            println!(
                "| {quinn} | {}{of} | {} | {} | {:.2} |",
                way.name,
                milliseconds(all.stops),
                milliseconds(all.pictures),
                all.rate
            );
        }
    }
}

fn main() {
    let slow = Shape {
        bytes_per_second: 2_500_000,
        queue_bytes: 250_000,
        latency: Duration::from_millis(20),
        lost_per_mille: 0,
        seed: 1,
    };
    let lossy = Shape {
        bytes_per_second: 12_500_000,
        queue_bytes: 250_000,
        latency: Duration::from_millis(40),
        lost_per_mille: 20,
        seed: 1,
    };
    let only: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().expect("a number"))
        .collect();
    let links = [
        ("20 Mbit/s, 20 ms each way", slow),
        ("100 Mbit/s, 40 ms each way, 2% lost", lossy),
    ];
    let loads = [
        ("every copy is read", Load::Read),
        (
            "every copy is read, and a `look` opens before each `stop`",
            Load::Look,
        ),
        ("no copy is read", Load::Stalled),
        (
            "no copy is read, and a `look` opens before each `stop`",
            Load::StalledLook,
        ),
    ];
    let mut at = 0;
    let mut wanted = || {
        at += 1;
        only.is_empty() || only.contains(&(at - 1))
    };
    for (link, shape) in links {
        for (what, load) in loads {
            if wanted() {
                table(link, what, shape, load, &WAYS.map(|way| (way, COPIES)));
            }
        }
        if wanted() {
            table(
                link,
                "by how many copies run",
                shape,
                Load::Read,
                &[(WAYS[5], 1), (WAYS[5], 4), (WAYS[6], 1), (WAYS[6], 4)],
            );
        }
    }
}
