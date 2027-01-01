// SPDX-License-Identifier: BUSL-1.1
//! The Portal adapter: runs a side of a contract over a session that carries streams, as
//! Portal's does. The contract is the one the community's manifest carries: the application
//! chooses the side it holds and starts a [`Contracted`] from its [`portal::Portal`], which reads
//! the contract from the community's extensions under [`EXTENSION`] and its settings from the
//! same manifest. The adapter refuses a contract that does not fit the
//! community, waits until the session has started, puts each conversation on a stream of its own, runs
//! this side's control stream, reads each stream as the conversation's journal is taken, and
//! ends the conversations still open as lost once the session ends.
//!
//! The adapter reaches Portal through [`Session`] and [`Stream`], which Portal provides and a
//! test can provide in memory; [`Contracted::start_with`] starts a side over any of them.
#![forbid(unsafe_code)]

pub mod memory;
mod portal_session;

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use contracts::check::{self, Session as Settings, Unbounded, Unfit};
use contracts::wire::{Decoder, encode, longest_frame};
use contracts::{
    Contract, ConversationId, Engine, Entry, FRAGMENT, Granting, Out, Refusal, SessionViolation,
    Side, Stream as Named, Who,
};
use portal::manifest::{self, Manifest};
use portal::{Extension, Extensions, NotStarted, Portal};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::{Notify, mpsc, watch};

/// The code a stream is reset with when its conversation ends as a violation, as the
/// specification gives it (`spec/conversations.md`).
pub const VIOLATION: u64 = 1;

/// The name of the community extension that carries the community's contract, in its encoding:
/// the extension layer's own name, as Portal advises (`spec/conversations.md`).
pub const EXTENSION: &str = "contracts";

/// The community's extensions that carry `contract`, for minting its manifest: the `extensions`
/// of its `ManifestSettings`. A community that carries more builds its set with [`EXTENSION`]
/// and `Extension::new(contract.bytes().to_vec())` among them.
#[must_use]
pub fn extensions(contract: &Contract) -> Extensions {
    let carried = Extension::new(contract.bytes().to_vec());
    Extensions::new([(EXTENSION.to_owned(), carried)].into())
        .expect("one extension under a valid name is a valid set")
}

/// `session` with the least `stream_limit` and `session_window_bytes` that `contract` fits, for
/// minting its community's manifest: the `session` of its `ManifestSettings`.
#[must_use]
pub fn session(contract: &Contract, session: manifest::Session) -> manifest::Session {
    let least = contract.session(&checked(session));
    manifest::Session {
        stream_limit: least.stream_limit,
        session_window_bytes: least.session_window_bytes,
        ..session
    }
}

/// A community's `[session]` settings, as the checker takes them.
#[must_use]
pub fn settings(manifest: &Manifest) -> Settings {
    checked(manifest.settings().session)
}

fn checked(session: manifest::Session) -> Settings {
    Settings {
        stream_limit: session.stream_limit,
        stream_total: session.stream_total,
        stream_window_bytes: session.stream_window_bytes,
        session_window_bytes: session.session_window_bytes,
    }
}

/// The most bytes the adapter reads from a stream at once.
const READ: usize = 16 * 1024;

/// A session that carries ordered, reliable streams, each opened by either side.
pub trait Session: Send + Sync + 'static {
    /// One of its streams.
    type Stream: Stream;

    /// Opens a stream. Streams a side opens are numbered from 1, in the order they open.
    fn open_stream(&self) -> impl Future<Output = io::Result<Self::Stream>> + Send;

    /// The next stream the peer opened, or none once no more can come.
    fn accept_stream(&self) -> impl Future<Output = Option<Self::Stream>> + Send;

    /// Closes the session: this side opens no more streams.
    fn close(&self);

    /// Resolves once the session has started: a link with its peer carries it, so what this
    /// side writes reaches the peer. If it ends first, how it ended.
    fn started(&self) -> impl Future<Output = Result<(), NotStarted>> + Send + 'static;

    /// Resolves once the session has ended.
    fn ended(&self) -> impl Future<Output = ()> + Send + 'static;
}

/// A stream of a [`Session`]: an ordered, reliable byte stream each way.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static {
    /// Its number among the streams its opener opened, counted from 1.
    fn number(&self) -> u64;

    /// Ends the stream at once, both ways, telling the peer `code`.
    fn reset(&self, code: u64);

    /// The code the peer reset the stream with, if it did.
    fn reset_by_peer(&self) -> Option<u64>;

    /// Resolves once the stream is done for this side, or the session has ended.
    fn done(&self) -> impl Future<Output = ()> + Send + 'static;

    /// Ends this side's half and lets the stream go, discarding what of the peer's half still
    /// arrives; resolves as `done` does, with how the stream ended.
    fn close(self) -> impl Future<Output = Ended> + Send + 'static;
}

/// How a stream this side let go ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Each side ended its half, and each read what the other wrote.
    Finished,
    /// A side reset it.
    Reset,
    /// The session ended first.
    Unfinished,
}

/// Why a side could not start.
#[derive(Debug)]
pub enum StartError {
    /// The contract does not fit the community's settings: each side that may hold more
    /// unacknowledged than `session_window_bytes`, and the streams its limits hold open if they
    /// are past `stream_limit`. Run, a conversation could wait for room that others had taken, or
    /// an opening for a stream.
    Unfit(Vec<Unfit>),
    /// The contract's bound on what the library holds does not fit in 64 bits under the
    /// community's settings.
    Unbounded(Unbounded),
    /// The control stream could not be opened.
    Io(io::Error),
    /// The portal's community carries no contract: its manifest's extensions have none under
    /// [`EXTENSION`].
    NoContract,
    /// The portal's community carries bytes under [`EXTENSION`] that are not a contract's one
    /// encoding.
    UnreadableContract(check::Error),
    /// The session ended before it started, and how.
    NotStarted(NotStarted),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unbounded(unbounded) => unbounded.fmt(f),
            Self::Unfit(unfit) => {
                let reasons: Vec<String> = unfit.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "the contract does not fit the community: {}",
                    reasons.join("; ")
                )
            }
            Self::Io(error) => write!(f, "the control stream could not be opened: {error}"),
            Self::NoContract => write!(
                f,
                "the portal's community carries no contract: mint its manifest with one, under \
                 the extension `{EXTENSION}`"
            ),
            Self::UnreadableContract(error) => write!(
                f,
                "the portal's community carries no contract the library can read under \
                 `{EXTENSION}`: {error}"
            ),
            Self::NotStarted(not) => not.fmt(f),
        }
    }
}

impl std::error::Error for StartError {}

/// What a stream's writer does.
enum Command {
    Write(Vec<u8>),
    Finish,
    Reset,
}

type Writers = HashMap<ConversationId, mpsc::UnboundedSender<Command>>;

/// What the adapter's tasks share, under one lock.
struct State {
    engine: Engine,
    /// The bytes read from each stream that the engine has not yet been given as frames.
    decoders: HashMap<Named, Decoder>,
    /// The writer of each conversation's stream. `None` once this side has closed the session or it
    /// has ended: no stream is taken after that.
    writers: Option<Writers>,
    /// The application dropped its side, so no one takes entries or makes a move.
    left: bool,
    /// How many of this side's conversations were given to [`opener`], in the order of their
    /// numbers.
    opened: u64,
    readers: HashMap<ConversationId, Reads>,
    /// The conversations that something happened to since [`Contracted::take_changed`] was last
    /// called, once [`Contracted::follow`] was.
    followed: Option<BTreeSet<ConversationId>>,
    /// The violations of the session this side found.
    violations: Vec<SessionViolation>,
    longest: u64,
    /// Lets the peer's control stream go, once it has been taken.
    let_go_peer_control: Option<Box<dyn FnOnce() + Send>>,
}

impl State {
    /// The peer reset a conversation's stream: the engine is told, and its writer has nothing more
    /// to do.
    fn peer_reset(&mut self, id: ConversationId) {
        if let Err(problem) = self.engine.peer_reset(id) {
            self.violations.push(problem);
        }
        self.take_writer(id);
    }

    /// The peer reset a stream before it said all that it had to.
    fn was_reset(&mut self, stream: Named) {
        match stream {
            Named::Conversation(id) => self.peer_reset(id),
            Named::Control => {
                if let Err(problem) = self.engine.control_ended() {
                    self.violations.push(problem);
                }
            }
        }
    }

    fn take_writer(&mut self, id: ConversationId) -> Option<mpsc::UnboundedSender<Command>> {
        self.writers.as_mut()?.remove(&id)
    }

    /// Ends what the application left, as it would by going away: each conversation is cancelled
    /// where the contract lets this side do so, and abandoned otherwise, and what had ended is
    /// still written. Whether nothing is left.
    fn leave(&mut self) -> bool {
        for id in self.engine.held_ids() {
            if self.engine.is_open(id) && self.engine.cancel(id, Vec::new()).is_err() {
                let _ = self.engine.abandon(id);
            }
            while self.engine.journal(id).is_some() {}
        }
        while self.engine.settled().is_some() {}
        self.engine.held_ids().is_empty()
    }
}

/// How a conversation's reader is told of changes.
struct Reads {
    told: Arc<Notify>,
    /// It waits until the engine wants more of the stream, and doesn't read it meanwhile.
    waits: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Tells [`drive`] that the engine may have something to carry out.
    due: Notify,
    /// Tells whoever watches the side as a whole.
    changed: watch::Sender<u64>,
    /// For each kind, what an opening that waits for room in it waits on.
    rooms: HashMap<String, Notify>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The engine was given something: tells each task what concerns it of what changed.
    fn tell(&self, state: MutexGuard<'_, State>) {
        self.tell_of(state, true);
    }

    /// Tells [`drive`], which may have something to carry out, the reader of each conversation that
    /// something happened to, where it has use for it, and the openings that wait for room in a
    /// kind that a conversation stopped counting in. Every such opening is told, since one that is
    /// told alone may have no use for the room. Those that watch the side as a whole are told if
    /// something happened to a conversation, or to the `session`.
    fn tell_of(&self, mut state: MutexGuard<'_, State>, session: bool) {
        let changed = state.engine.take_changed();
        for id in &changed {
            if let Some(reader) = state.readers.get(id)
                && (reader.waits || !state.engine.holds(*id))
            {
                reader.told.notify_one();
            }
        }
        let watched = session || !changed.is_empty();
        if let Some(followed) = &mut state.followed {
            followed.extend(changed);
        }
        let (freed, over) = (state.engine.take_freed(), !state.engine.takes_openings());
        drop(state);
        for kind in freed {
            self.rooms[&kind].notify_waiters();
        }
        if over {
            for room in self.rooms.values() {
                room.notify_waiters();
            }
        }
        self.due.notify_one();
        if watched {
            self.changed.send_modify(|n| *n = n.wrapping_add(1));
        }
    }

    /// Gives the engine the frames a stream's decoder holds, as the engine wants them, or all
    /// of them when `all`. Returns whether it gave any, and whether the stream's bytes stopped
    /// reading as frames.
    fn feed(state: &mut State, stream: Named, all: bool, first: &mut bool) -> (bool, bool) {
        let mut fed = false;
        loop {
            let Some(decoder) = state.decoders.get_mut(&stream) else {
                return (fed, false);
            };
            let engine = &state.engine;
            let next = match stream {
                Named::Control => decoder.next_frame(),
                Named::Conversation(_) if all || *first => decoder.next_frame(),
                Named::Conversation(id) => {
                    decoder.next_frame_if(|frame| engine.wants_frame(id, frame))
                }
            };
            match next {
                Ok(Some(frame)) => {
                    *first = false;
                    fed = true;
                    if let Err(problem) = state.engine.receive(stream, frame) {
                        state.violations.push(problem);
                    }
                }
                Ok(None) => return (fed, false),
                Err(_) => {
                    state.decoders.remove(&stream);
                    if let Err(problem) = state.engine.unreadable(stream) {
                        state.violations.push(problem);
                    }
                    return (true, true);
                }
            }
        }
    }
}

/// A stream shared by its reader and its writer.
struct Shareable<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Shareable<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Shareable<T> {
    fn lock(&self) -> MutexGuard<'_, Option<T>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Shareable<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.lock().as_mut() {
            Some(stream) => Pin::new(stream).poll_read(cx, buf),
            None => Poll::Ready(Err(io::ErrorKind::NotConnected.into())),
        }
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Shareable<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.lock().as_mut() {
            Some(stream) => Pin::new(stream).poll_write(cx, buf),
            None => Poll::Ready(Err(io::ErrorKind::NotConnected.into())),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.lock().as_mut() {
            Some(stream) => Pin::new(stream).poll_flush(cx),
            None => Poll::Ready(Ok(())),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.lock().as_mut() {
            Some(stream) => Pin::new(stream).poll_shutdown(cx),
            None => Poll::Ready(Ok(())),
        }
    }
}

/// One side of a contract, running over a session.
pub struct Contracted<S: Session> {
    shared: Arc<Shared>,
    session: Arc<S>,
}

impl Contracted<Portal> {
    /// Starts side `side` of the contract `portal`'s community carries, under its
    /// `[session]` settings, once the session has started: once a link with its peer carries it.
    /// It returns then, so what the side sends reaches the peer. A portal looks for its first
    /// peer until it is closed; an application that will not wait forever drops this future when
    /// its own deadline passes, which lets the portal go. Keep `portal.state()` before handing
    /// the portal on, to watch the session meanwhile.
    ///
    /// # Errors
    ///
    /// Refuses a portal whose community carries no contract, or none the library can read; refuses
    /// a contract that does not fit the community, or whose bound does not fit in 64
    /// bits under its settings; and fails when the session ends before it starts, or the control
    /// stream cannot be opened.
    pub async fn start(portal: Portal, side: Side) -> Result<Self, StartError> {
        let carried = portal
            .manifest()
            .extensions()
            .get(EXTENSION)
            .ok_or(StartError::NoContract)?;
        let contract = check::read(carried.value()).map_err(StartError::UnreadableContract)?;
        let settings = settings(portal.manifest());
        Self::start_with(portal, contract, side, &settings).await
    }
}

impl<S: Session> Contracted<S> {
    /// Starts side `side` of `contract` over `session`, whose community's `[session]` settings
    /// are `settings`, once the session has started, as [`Contracted::start`] does from a portal:
    /// for a session in memory, or a contract and settings the caller chooses. It opens this
    /// side's control stream first, so that it is this side's stream 1, and runs on the current
    /// Tokio runtime.
    ///
    /// # Errors
    ///
    /// Refuses a contract that does not fit `settings`, or whose bound does
    /// not fit in 64 bits under them, and fails when the session ends before it starts, or the control
    /// stream cannot be opened.
    pub async fn start_with(
        session: S,
        contract: Contract,
        side: Side,
        settings: &Settings,
    ) -> Result<Self, StartError> {
        contract.fits(settings).map_err(StartError::Unfit)?;
        contract
            .bound(side, settings)
            .map_err(StartError::Unbounded)?;
        session.started().await.map_err(StartError::NotStarted)?;
        let longest = longest_frame(&contract);
        let rooms = contract
            .kinds()
            .iter()
            .map(|kind| (kind.name().to_owned(), Notify::new()))
            .collect();
        let mut engine = Engine::new(contract, side);
        engine.set_session(settings);
        let session = Arc::new(session);
        let control = session.open_stream().await.map_err(StartError::Io)?;
        let (changed, _) = watch::channel(0);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                engine,
                decoders: HashMap::new(),
                writers: Some(HashMap::new()),
                left: false,
                opened: 0,
                readers: HashMap::new(),
                followed: None,
                violations: Vec::new(),
                longest,
                let_go_peer_control: None,
            }),
            due: Notify::new(),
            changed,
            rooms,
        });
        let (control_tx, control_rx) = mpsc::unbounded_channel();
        tokio::spawn(write(
            shared.clone(),
            None,
            Shareable(Arc::new(Mutex::new(Some(control)))),
            control_rx,
        ));
        let (open_tx, open_rx) = mpsc::unbounded_channel();
        tokio::spawn(opener(shared.clone(), session.clone(), open_rx));
        tokio::spawn(accept(shared.clone(), session.clone()));
        tokio::spawn(drive(shared.clone(), session.clone(), control_tx, open_tx));
        Ok(Self { shared, session })
    }

    /// Does something with the engine, and tells of what changed. What is refused, or finds nothing,
    /// changes nothing and tells no one: a task that waits for changes, and tries again on each,
    /// would otherwise wake itself without end.
    fn with<R>(&self, f: impl FnOnce(&mut Engine) -> R) -> R {
        let mut state = self.shared.lock();
        let result = f(&mut state.engine);
        if state.engine.has_changed() || state.engine.has_due() {
            self.shared.tell_of(state, false);
        }
        result
    }

    /// Opens a conversation of `kind` by sending its first message, as [`Engine::open`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::open`].
    pub fn open(
        &self,
        kind: &str,
        label: &str,
        values: Vec<Vec<u8>>,
    ) -> Result<ConversationId, Refusal> {
        self.with(|engine| engine.open(kind, label, values))
    }

    /// Sends a message in a conversation, as [`Engine::send`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::send`].
    pub fn send(
        &self,
        id: ConversationId,
        label: &str,
        values: Vec<Vec<u8>>,
    ) -> Result<(), Refusal> {
        self.with(|engine| engine.send(id, label, values))
    }

    /// Cancels a conversation, as [`Engine::cancel`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::cancel`].
    pub fn cancel(&self, id: ConversationId, reason: Vec<u8>) -> Result<(), Refusal> {
        self.with(|engine| engine.cancel(id, reason))
    }

    /// Grants the peer credit, as [`Engine::grant`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::grant`].
    pub fn grant(&self, id: ConversationId, count: u64) -> Result<u64, Refusal> {
        self.with(|engine| engine.grant(id, count))
    }

    /// Says who grants credit in a kind, as [`Engine::set_granting`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::set_granting`].
    pub fn set_granting(&self, kind: &str, granting: Granting) -> Result<(), Refusal> {
        self.with(|engine| engine.set_granting(kind, granting))
    }

    /// Lets the application learn when conversations of a kind settle, as
    /// [`Engine::learn_settled`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::learn_settled`].
    pub fn learn_settled(&self, kind: &str) -> Result<(), Refusal> {
        self.with(|engine| engine.learn_settled(kind))
    }

    /// The next conversation to have settled, as [`Engine::settled`] gives it.
    pub fn settled(&self) -> Option<ConversationId> {
        self.with(Engine::settled)
    }

    /// Abandons a conversation this side cannot keep to, as [`Engine::abandon`] does.
    ///
    /// # Errors
    ///
    /// As [`Engine::abandon`].
    pub fn abandon(&self, id: ConversationId) -> Result<(), Refusal> {
        self.with(|engine| engine.abandon(id))
    }

    /// The kind of a conversation the engine holds.
    #[must_use]
    pub fn kind_of(&self, id: ConversationId) -> Option<String> {
        self.shared.lock().engine.kind_of(id).map(str::to_owned)
    }

    /// Whether this side has frames of a conversation it has not yet written, as
    /// [`Engine::has_unwritten`] says.
    #[must_use]
    pub fn has_unwritten(&self, id: ConversationId) -> bool {
        self.shared.lock().engine.has_unwritten(id)
    }

    /// The side of the contract this side holds.
    #[must_use]
    pub fn side(&self) -> Side {
        self.shared.lock().engine.side()
    }

    /// The contract this side runs.
    #[must_use]
    pub fn contract(&self) -> Contract {
        self.shared.lock().engine.contract().clone()
    }

    /// Closes this side: it opens no more conversations, and lets those open end. The session
    /// is closed once both sides have closed and every conversation is done.
    pub fn close(&self) {
        let mut state = self.shared.lock();
        state.engine.close();
        self.shared.tell(state);
    }

    /// The session this side runs over, for what the adapter does not do with it, such as
    /// watching its state or abandoning it.
    #[must_use]
    pub fn session(&self) -> &S {
        &self.session
    }

    /// The next entry in a conversation's journal; taking it lets the adapter read on.
    pub fn journal(&self, id: ConversationId) -> Option<Entry> {
        self.with(|engine| engine.journal(id))
    }

    /// Whether a conversation's journal ends with an end the library records, with no message:
    /// cancelled, a violation, or lost.
    #[must_use]
    pub fn ends_without_message(&self, id: ConversationId) -> bool {
        self.shared
            .lock()
            .engine
            .peek_last(id)
            .is_some_and(|entry| entry.message.is_none())
    }

    /// Whether a conversation's next journal entry is a message of the peer's.
    #[must_use]
    pub fn next_is_peers(&self, id: ConversationId) -> bool {
        self.shared
            .lock()
            .engine
            .peek_next(id)
            .and_then(|entry| entry.message.as_ref())
            .is_some_and(|message| message.by == Who::Peer)
    }

    /// The conversations whose journals have entries waiting.
    #[must_use]
    pub fn journaled(&self) -> Vec<ConversationId> {
        self.shared.lock().engine.journaled()
    }

    /// The state a conversation is in, where it is this side's move and the peer's credit allows a
    /// message, as [`Engine::awaits_me`] says.
    #[must_use]
    pub fn awaits_me(&self, id: ConversationId) -> Option<usize> {
        self.shared.lock().engine.awaits_me(id)
    }

    /// Whether a conversation is open.
    #[must_use]
    pub fn is_open(&self, id: ConversationId) -> bool {
        self.shared.lock().engine.is_open(id)
    }

    /// Whether the session has finished, as [`Engine::is_finished`] says.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.shared.lock().engine.is_finished()
    }

    /// The violations of the session this side found.
    #[must_use]
    pub fn violations(&self) -> Vec<SessionViolation> {
        self.shared.lock().violations.clone()
    }

    /// A receiver that sees each change to this side: a message or an end arriving, a grant,
    /// or a move of the application's.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.shared.changed.subscribe()
    }

    /// Keeps, from now, which conversations something happens to, for
    /// [`Contracted::take_changed`]: at first every one there is. It is for one follower, which
    /// goes on taking them.
    pub fn follow(&self) {
        let mut state = self.shared.lock();
        let held = state.engine.held_ids();
        state.followed.get_or_insert_default().extend(held);
    }

    /// The conversations that something happened to since the last call, once
    /// [`Contracted::follow`] was called. One that does its work for only these does no more the
    /// more conversations are open. A change is there before [`Contracted::subscribe`] tells of
    /// it.
    #[must_use]
    pub fn take_changed(&self) -> BTreeSet<ConversationId> {
        let mut state = self.shared.lock();
        state
            .followed
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Does `open` until it gives something, trying again as conversations of `kind` stop
    /// counting against its limit, or this side takes no more openings. `open` gives `None` only
    /// where the kind is at its limit.
    pub async fn when_room<T>(&self, kind: &str, mut open: impl FnMut() -> Option<T>) -> T {
        // The contract has no such kind: nothing makes room in it.
        let none = Notify::new();
        let room = self.shared.rooms.get(kind).unwrap_or(&none);
        loop {
            // It waits from before it tries, so that room made meanwhile is not missed.
            let freed = room.notified();
            if let Some(opened) = open() {
                return opened;
            }
            freed.await;
        }
    }

    /// Waits until `reached` holds of the engine, checking it after each change.
    pub async fn until(&self, mut reached: impl FnMut(&Engine) -> bool) {
        let mut changes = self.subscribe();
        loop {
            if reached(&self.shared.lock().engine) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}

impl<S: Session> Drop for Contracted<S> {
    /// Closes this side, whose conversations no one can go on with: those that have ended are
    /// written to their end, and those still open are cancelled, or abandoned where the contract
    /// doesn't let this side cancel. The session is closed once their streams are done, without
    /// waiting for the peer to close.
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.left = true;
        state.engine.close();
        self.shared.tell(state);
    }
}

/// Carries out what the engine has to do on the streams, until the session ends.
async fn drive<S: Session>(
    shared: Arc<Shared>,
    session: Arc<S>,
    control: mpsc::UnboundedSender<Command>,
    open: Opener,
) {
    let ended = session.ended();
    tokio::pin!(ended);
    loop {
        let outs = {
            let mut state = shared.lock();
            // Each conversation's writer takes a little at a time, so what waits for a stream's
            // window waits in the engine. Small frames go together, up to about the size of a
            // large one.
            let mut outs = Vec::new();
            let left = state.left && state.leave();
            while let Some(out) = state.engine.transmit() {
                outs.push(match out {
                    Out::Frame(stream, frame) => {
                        let mut bytes = Vec::new();
                        encode(&frame, &mut bytes);
                        while let Named::Conversation(id) = stream
                            && bytes.len() < FRAGMENT
                            && let Some(frame) = state.engine.transmit_with_it(id)
                        {
                            encode(&frame, &mut bytes);
                        }
                        Todo::Write(stream, bytes)
                    }
                    Out::Finish(id) => Todo::Let(id, Command::Finish),
                    Out::Reset(id) => Todo::Let(id, Command::Reset),
                    Out::CloseSession => Todo::CloseSession,
                });
            }
            if left && state.writers.is_some() {
                outs.push(Todo::CloseSession);
            }
            // Taking the output can change more than the output: a conversation let go, even one
            // with nothing to write, can admit an opening that waited, or settle.
            if state.engine.has_changed() {
                shared.tell_of(state, false);
            }
            outs
        };
        for out in outs {
            dispatch(&shared, &session, &control, &open, out);
        }
        tokio::select! {
            () = shared.due.notified() => {}
            () = &mut ended => break,
        }
    }
    // At the end, the engine is given the frames already read, past what the reading rule would
    // give it, and nothing more is read from Portal: what was read is at most a frame for each
    // stream, so the bound holds to the end of the session.
    let mut state = shared.lock();
    let streams: Vec<Named> = state.decoders.keys().copied().collect();
    for stream in streams {
        Shared::feed(&mut state, stream, true, &mut false);
    }
    state.engine.lose();
    state.writers = None;
    shared.tell(state);
}

/// Streams of this side's conversations, to be opened in the order they are sent.
type Opener = mpsc::UnboundedSender<(ConversationId, mpsc::UnboundedReceiver<Command>)>;

/// The writer of a conversation's stream; for a conversation of this side's whose stream is not
/// open yet, its stream is opened, after those of the conversations before it.
fn writer_of(
    state: &mut State,
    open: &Opener,
    id: ConversationId,
) -> Option<mpsc::UnboundedSender<Command>> {
    let writers = state.writers.as_mut()?;
    if let Some(writer) = writers.get(&id) {
        return Some(writer.clone());
    }
    // One whose stream was opened has no writer once the peer has reset it.
    if id.opener != Who::Me || id.number < state.opened {
        return None;
    }
    state.opened = id.number + 1;
    let (tx, rx) = mpsc::unbounded_channel();
    writers.insert(id, tx.clone());
    let _ = open.send((id, rx));
    Some(tx)
}

/// What is to be done on the session's streams.
enum Todo {
    Write(Named, Vec<u8>),
    /// Finish or reset a conversation's stream.
    Let(ConversationId, Command),
    CloseSession,
}

fn dispatch<S: Session>(
    shared: &Arc<Shared>,
    session: &Arc<S>,
    control: &mpsc::UnboundedSender<Command>,
    open: &Opener,
    todo: Todo,
) {
    match todo {
        Todo::Write(stream, bytes) => {
            let mut state = shared.lock();
            let writer = match stream {
                Named::Control => control.clone(),
                Named::Conversation(id) => match writer_of(&mut state, open, id) {
                    Some(writer) => writer,
                    None => {
                        state.engine.written(id);
                        shared.tell_of(state, false);
                        return;
                    }
                },
            };
            let _ = writer.send(Command::Write(bytes));
        }
        Todo::Let(id, command) => {
            let mut state = shared.lock();
            // A reset can be the first thing on a stream of this side's: it is opened, then reset.
            if matches!(command, Command::Reset) {
                let _ = writer_of(&mut state, open, id);
            }
            if let Some(writer) = state.take_writer(id) {
                let _ = writer.send(command);
            }
        }
        Todo::CloseSession => {
            // Each side's control stream is done once both let it go, which the session needs
            // before it can end with every stream done.
            let _ = control.send(Command::Finish);
            let (let_go, writers) = {
                let mut state = shared.lock();
                (state.let_go_peer_control.take(), state.writers.take())
            };
            if let Some(let_go) = let_go {
                let_go();
            }
            // After a violation of the session, streams can be left that hold no conversation.
            for writer in writers.into_iter().flat_map(HashMap::into_values) {
                let _ = writer.send(Command::Reset);
            }
            session.close();
        }
    }
}

/// Opens the streams of this side's conversations one at a time, in the order the engine sent
/// them, so that a conversation's number is its stream's on both sides; then reads and writes
/// each.
async fn opener<S: Session>(
    shared: Arc<Shared>,
    session: Arc<S>,
    mut streams: mpsc::UnboundedReceiver<(ConversationId, mpsc::UnboundedReceiver<Command>)>,
) {
    while let Some((id, commands)) = streams.recv().await {
        let Ok(stream) = session.open_stream().await else {
            // The session refuses streams: it is closed or has ended, which ends the conversation.
            return;
        };
        let stream = Shareable(Arc::new(Mutex::new(Some(stream))));
        tokio::spawn(read(
            shared.clone(),
            Named::Conversation(id),
            stream.clone(),
            false,
        ));
        tokio::spawn(write(shared.clone(), Some(id), stream, commands));
    }
}

/// Takes the streams the peer opens: its control stream first, then its conversations'.
async fn accept<S: Session>(shared: Arc<Shared>, session: Arc<S>) {
    while let Some(stream) = session.accept_stream().await {
        let number = stream.number();
        let mut state = shared.lock();
        let Some(writers) = &mut state.writers else {
            // It came too late to be taken.
            stream.reset(VIOLATION);
            continue;
        };
        let stream = Shareable(Arc::new(Mutex::new(Some(stream))));
        if number == 1 {
            let held = stream.clone();
            state.let_go_peer_control = Some(Box::new(move || {
                if let Some(stream) = held.lock().take() {
                    tokio::spawn(stream.close());
                }
            }));
            drop(state);
            tokio::spawn(read(shared.clone(), Named::Control, stream, false));
            continue;
        }
        // The peer's conversations take its streams after its control stream.
        let Some(number) = number.checked_sub(2) else {
            continue;
        };
        let id = ConversationId {
            opener: Who::Peer,
            number,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        writers.insert(id, tx);
        drop(state);
        tokio::spawn(read(
            shared.clone(),
            Named::Conversation(id),
            stream.clone(),
            true,
        ));
        tokio::spawn(write(shared.clone(), Some(id), stream, rx));
    }
}

/// Writes what the engine sends on a stream, then ends or resets it, and tells the engine how the
/// stream ended.
async fn write<T: Stream>(
    shared: Arc<Shared>,
    id: Option<ConversationId>,
    mut stream: Shareable<T>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    let mut waiting = VecDeque::new();
    loop {
        let command = match waiting.pop_front() {
            Some(command) => command,
            None => match commands.recv().await {
                Some(command) => command,
                // The peer reset the stream, or the session has ended.
                None => return,
            },
        };
        let reset = match command {
            Command::Write(bytes) => {
                match write_or_reset(&mut stream, &bytes, &mut commands, &mut waiting).await {
                    Written::All => {
                        if let Some(id) = id {
                            let mut state = shared.lock();
                            state.engine.written(id);
                            shared.tell_of(state, false);
                        }
                        continue;
                    }
                    // The peer reset it, or the session has ended: letting it go says which.
                    Written::Failed => false,
                    Written::Reset => true,
                }
            }
            Command::Finish => false,
            Command::Reset => true,
        };
        let taken = stream.lock().take();
        let Some(taken) = taken else { return };
        let ended = if reset {
            taken.reset(VIOLATION);
            let done = taken.done();
            drop(taken);
            done.await;
            Ended::Finished
        } else {
            taken.close().await
        };
        let Some(id) = id else { return };
        let mut state = shared.lock();
        match ended {
            Ended::Finished => state.engine.done(id),
            // A reset that came after this side let the stream go is still a reset: the peer did
            // not read all this side wrote.
            Ended::Reset => state.peer_reset(id),
            Ended::Unfinished => {}
        }
        state.engine.written(id);
        shared.tell(state);
        return;
    }
}

/// How writing came out.
enum Written {
    All,
    Failed,
    /// The stream is to be reset, which does not wait for the peer to make room for what is written.
    Reset,
}

/// Writes these bytes, unless the stream is to be reset first. Other commands that come
/// meanwhile are put in `waiting`.
async fn write_or_reset<T: Stream>(
    stream: &mut Shareable<T>,
    bytes: &[u8],
    commands: &mut mpsc::UnboundedReceiver<Command>,
    waiting: &mut VecDeque<Command>,
) -> Written {
    let write = stream.write_all(bytes);
    tokio::pin!(write);
    let mut more = true;
    loop {
        tokio::select! {
            written = &mut write => {
                return if written.is_ok() { Written::All } else { Written::Failed };
            }
            command = commands.recv(), if more => match command {
                Some(Command::Reset) => return Written::Reset,
                Some(command) => waiting.push_back(command),
                None => more = false,
            },
        }
    }
}

/// Reads a stream's frames into the engine, as the engine wants them. The first frame of a
/// stream of the peer's is read without asking the engine, since it opens the conversation. It
/// holds no more of the stream's bytes than the contract's longest frame, and stops, letting
/// what it holds go, once the engine no longer holds anything for the stream.
async fn read<T: Stream>(
    shared: Arc<Shared>,
    named: Named,
    mut stream: Shareable<T>,
    mut first: bool,
) {
    let changed = Arc::new(Notify::new());
    let mut buffer = vec![0u8; READ];
    // A peer's reset ends the conversation at once, so it is watched for while the stream is not
    // being read, too.
    let mut ending = {
        let held = stream.lock();
        held.as_ref().map(|s| Box::pin(s.done()))
    };
    {
        let mut state = shared.lock();
        let longest = state.longest;
        state.decoders.insert(named, Decoder::new(longest));
        if let Named::Conversation(id) = named {
            let told = changed.clone();
            state.readers.insert(id, Reads { told, waits: false });
        }
    }
    let _reader = Reader(&shared, named);
    loop {
        let (want_more, room) = {
            let mut state = shared.lock();
            let (fed, broken) = Shared::feed(&mut state, named, false, &mut first);
            if broken {
                shared.tell(state);
                return;
            }
            if let Named::Conversation(id) = named
                && !first
                && !state.engine.holds(id)
            {
                state.decoders.remove(&named);
                // Its first frame can have ended the session.
                if fed {
                    shared.tell(state);
                }
                return;
            }
            // Past what the engine wants, a conversation it has taken is read ahead as far as one
            // whole frame, within the longest frame, so that a credit behind a message it has
            // yet to take is seen.
            let wants = match named {
                Named::Control => true,
                Named::Conversation(id) => {
                    first
                        || state.engine.wants(id)
                        || (state.engine.kind_of(id).is_some()
                            && state
                                .decoders
                                .get(&named)
                                .is_some_and(|decoder| !decoder.has_whole_frame()))
                }
            };
            let longest = usize::try_from(state.longest).unwrap_or(usize::MAX);
            let Some(decoder) = state.decoders.get(&named) else {
                return;
            };
            let room = longest.saturating_sub(decoder.buffered()).min(READ);
            let want_more = wants && room > 0;
            // It is told of what the engine comes to want from here on.
            if let Named::Conversation(id) = named
                && let Some(reader) = state.readers.get_mut(&id)
            {
                reader.waits = !want_more;
            }
            if fed {
                shared.tell(state);
            }
            (want_more, room)
        };
        if !want_more {
            let ended = async {
                match ending.as_mut() {
                    Some(ended) => ended.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                // One change is kept for the next wait, so none made after the engine is looked at is
                // missed.
                () = changed.notified() => {}
                () = ended => {
                    ending = None;
                    let reset = stream.lock().as_ref().and_then(Stream::reset_by_peer);
                    if reset.is_some() {
                        let mut state = shared.lock();
                        state.was_reset(named);
                        state.decoders.remove(&named);
                        shared.tell(state);
                        return;
                    }
                }
            }
            continue;
        }
        tokio::select! {
            read = stream.read(&mut buffer[..room]) => match read {
                Ok(0) => {
                    let mut state = shared.lock();
                    // Every whole frame the engine wanted has been given it; bytes left over are
                    // a frame the stream ended part-way through, which is unreadable.
                    let cut = state
                        .decoders
                        .get(&named)
                        .is_some_and(|decoder| decoder.buffered() > 0);
                    let ended = match named {
                        _ if cut => state.engine.unreadable(named),
                        Named::Conversation(id) => state.engine.peer_ended(id),
                        Named::Control => state.engine.control_ended(),
                    };
                    if let Err(problem) = ended {
                        state.violations.push(problem);
                    }
                    state.decoders.remove(&named);
                    shared.tell(state);
                    return;
                }
                Ok(n) => {
                    if let Some(decoder) = shared.lock().decoders.get_mut(&named) {
                        decoder.push(&buffer[..n]);
                    }
                }
                Err(_) => {
                    let (reset, let_go) = {
                        let held = stream.lock();
                        (held.as_ref().and_then(Stream::reset_by_peer), held.is_none())
                    };
                    let mut state = shared.lock();
                    if reset.is_some() {
                        state.was_reset(named);
                    }
                    // A stream reset, or let go here, has nothing more to give. Otherwise the
                    // session has ended, and its frames already read are taken as it ends.
                    if reset.is_some() || let_go {
                        state.decoders.remove(&named);
                    }
                    shared.tell(state);
                    return;
                }
            },
            () = changed.notified() => {}
        }
    }
}

/// A reader's place among those told of changes, for as long as it reads.
struct Reader<'a>(&'a Shared, Named);

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Named::Conversation(id) = self.1 {
            self.0.lock().readers.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::memory::pair;

    /// However a conversation ends, and whoever ends it.
    #[tokio::test(start_paused = true)]
    async fn what_is_kept_for_a_conversation_goes_with_it() {
        let text = "kind ask = a:Ask answer\nanswer = b:Answer\nlimit ask 1\n";
        let compiled = contracts::check::notation::compile(text).expect("contract");
        let sides = ["a", "b"].map(|side| compiled.side(side).expect("side"));
        let contract = compiled.into_contract();
        let (a, b) = pair();
        let settings = Settings::default();
        let a = Contracted::start_with(a, contract.clone(), sides[0], &settings).await;
        let b = Contracted::start_with(b, contract, sides[1], &settings).await;
        let (a, b) = (a.expect("start"), b.expect("start"));
        let idle = || tokio::time::sleep(Duration::from_secs(1));
        for way in 0..3 {
            let id = a.open("ask", "Ask", vec![]).expect("open");
            let theirs = ConversationId {
                opener: Who::Peer,
                number: id.number,
            };
            idle().await;
            match way {
                0 => b.send(theirs, "Answer", vec![]).expect("its move"),
                1 => b.abandon(theirs).expect("open"),
                _ => a.abandon(id).expect("open"),
            }
            idle().await;
            while a.journal(id).is_some() || b.journal(theirs).is_some() {}
            idle().await;
            for side in [&a, &b] {
                let state = side.shared.lock();
                assert_eq!(state.engine.held_ids(), []);
                assert_eq!(state.writers.as_ref().map(HashMap::len), Some(0));
                assert_eq!(state.readers.len(), 0);
                // The control stream's.
                assert_eq!(state.decoders.len(), 1);
            }
        }
    }
}
