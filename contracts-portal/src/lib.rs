// SPDX-License-Identifier: BUSL-1.1
//! The Portal adapter: runs a side of a contract over a session that carries streams, as
//! Portal's does. The contract is the one the community's manifest carries: the application
//! chooses the side it holds and starts a [`Contracted`] from its [`portal::Portal`], which reads
//! the contract from the community's extensions under [`EXTENSION`] and its settings from the
//! same manifest. The adapter refuses a contract whose precedence or limits do not fit the
//! community, waits until the session has started, puts each conversation on a stream of its own, runs
//! this side's control stream, reads each stream as the conversation's journal is taken, and
//! ends the conversations still open as lost once the session ends.
//!
//! The adapter reaches Portal through [`Session`] and [`Stream`], which Portal provides and a
//! test can provide in memory; [`Contracted::start_with`] starts a side over any of them.
#![forbid(unsafe_code)]

pub mod memory;
mod portal_session;

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use contracts::check::{self, Session as Settings, Unbounded, Unfit};
use contracts::wire::{Decoder, encode, longest_frame};
use contracts::{
    Contract, ConversationId, Engine, Entry, Granting, Out, Refusal, SessionViolation, Side,
    Stream as Named, Who,
};
use portal::manifest::Manifest;
use portal::{Extension, Extensions, NotStarted, Portal};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::{mpsc, watch};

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

/// A community's `[session]` settings, as the checker takes them.
#[must_use]
pub fn settings(manifest: &Manifest) -> Settings {
    let session = manifest.settings().session;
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

    /// The bytes this side holds unacknowledged across its streams.
    fn unacked(&self) -> u64;

    /// Resolves once the peer has acknowledged bytes of this side's since it was called, so that
    /// what [`Session::unacked`] says may have fallen, or once the session has ended. The adapter
    /// waits on it while precedence holds a frame back for room.
    fn acked(&self) -> impl Future<Output = ()> + Send + 'static;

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
    /// The contract does not fit the community's settings: each kind whose room for the kinds
    /// above it leaves no stream's window, and the room, and the streams its limits hold open
    /// if they are past `stream_limit`. Run, those kinds would wait for room that cannot be
    /// left, or an opening would wait for a stream, and hold back every opening after it.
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

/// What the adapter's tasks share, under one lock.
struct State {
    engine: Engine,
    /// The bytes read from each stream that the engine has not yet been given as frames.
    decoders: HashMap<Named, Decoder>,
    /// The writer of each conversation's stream.
    writers: HashMap<ConversationId, mpsc::UnboundedSender<Command>>,
    /// The bytes handed to writers and not yet written to the session.
    queued: u64,
    /// The violations of the session this side found.
    violations: Vec<SessionViolation>,
    longest: u64,
    /// Lets the peer's control stream go, once it has been taken.
    let_go_peer_control: Option<Box<dyn FnOnce() + Send>>,
}

struct Shared {
    state: Mutex<State>,
    changed: watch::Sender<u64>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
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
    /// a contract whose precedence does not fit the community, or whose bound does not fit in 64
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
    /// Refuses a contract whose precedence or limits do not fit `settings`, or whose bound does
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
        let mut engine = Engine::new(contract, side);
        engine.set_session(settings);
        let session = Arc::new(session);
        let control = session.open_stream().await.map_err(StartError::Io)?;
        let (changed, _) = watch::channel(0);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                engine,
                decoders: HashMap::new(),
                writers: HashMap::new(),
                queued: 0,
                violations: Vec::new(),
                longest,
                let_go_peer_control: None,
            }),
            changed,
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

    /// Does something with the engine, and lets the adapter's tasks act on what changed.
    fn with<R>(&self, f: impl FnOnce(&mut Engine) -> R) -> R {
        let result = f(&mut self.shared.lock().engine);
        self.shared.bump();
        result
    }

    /// As [`Contracted::with`], telling the adapter's tasks only when something was taken: a
    /// task that takes until nothing is left, and wakes on each change, would otherwise wake
    /// itself without end.
    fn with_if_some<R>(&self, f: impl FnOnce(&mut Engine) -> Option<R>) -> Option<R> {
        let result = f(&mut self.shared.lock().engine);
        if result.is_some() {
            self.shared.bump();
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
        // A refused open changes nothing, so it tells no task: one that waits for room, and
        // tries again on each change, would otherwise wake itself without end.
        let opened = self.shared.lock().engine.open(kind, label, values);
        if opened.is_ok() {
            self.shared.bump();
        }
        opened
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
        self.with_if_some(Engine::settled)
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
        self.with(Engine::close);
    }

    /// The session this side runs over, for what the adapter does not do with it, such as
    /// watching its state or abandoning it.
    #[must_use]
    pub fn session(&self) -> &S {
        &self.session
    }

    /// The next entry in a conversation's journal; taking it lets the adapter read on.
    pub fn journal(&self, id: ConversationId) -> Option<Entry> {
        self.with_if_some(|engine| engine.journal(id))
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

    /// The open conversations where it is this side's move, each with the number of its state.
    #[must_use]
    pub fn awaiting_me(&self) -> Vec<(ConversationId, usize)> {
        self.shared.lock().engine.awaiting_me()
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
    /// Closes the session, as dropping a portal does: the adapter's tasks hold it, so it would
    /// otherwise stay open. Conversations open carry on until their streams are done or
    /// the session ends.
    fn drop(&mut self) {
        self.session.close();
    }
}

/// Carries out what the engine has to do on the streams, until the session ends.
async fn drive<S: Session>(
    shared: Arc<Shared>,
    session: Arc<S>,
    control: mpsc::UnboundedSender<Command>,
    open: Opener,
) {
    let mut changes = shared.changed.subscribe();
    let ended = session.ended();
    tokio::pin!(ended);
    loop {
        // An acknowledgement after this is seen by the wait below, so none that comes after the
        // count of unacknowledged bytes is read is missed.
        let acked = session.acked();
        let (outs, news, held): (Vec<Out>, bool, bool) = {
            let mut state = shared.lock();
            let unacked = session.unacked().saturating_add(state.queued);
            state.engine.set_unacked(unacked);
            let outs = std::iter::from_fn(|| state.engine.transmit()).collect();
            (
                outs,
                state.engine.take_news(),
                state.engine.waits_for_room(),
            )
        };
        // Taking the output can change more than the output: a conversation let go, even one
        // with nothing to write, can admit an opening that waited, or settle. The other tasks are
        // told.
        let worked = !outs.is_empty() || news;
        for out in outs {
            dispatch(&shared, &session, &control, &open, out);
        }
        if worked {
            shared.bump();
        }
        // A frame precedence holds back is written once the peer's acknowledgements leave room,
        // which nothing on this side changes.
        tokio::select! {
            biased;
            () = &mut ended => break,
            changed = changes.changed() => if changed.is_err() { return },
            () = acked, if held => {}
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
    state.writers.clear();
    drop(state);
    shared.bump();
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
    if let Some(writer) = state.writers.get(&id) {
        return Some(writer.clone());
    }
    if id.opener != Who::Me {
        return None;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    state.writers.insert(id, tx.clone());
    let _ = open.send((id, rx));
    Some(tx)
}

fn dispatch<S: Session>(
    shared: &Arc<Shared>,
    session: &Arc<S>,
    control: &mpsc::UnboundedSender<Command>,
    open: &Opener,
    out: Out,
) {
    match out {
        Out::Frame(stream, frame) => {
            let mut bytes = Vec::new();
            encode(&frame, &mut bytes);
            let mut state = shared.lock();
            let writer = match stream {
                Named::Control => control.clone(),
                Named::Conversation(id) => match writer_of(&mut state, open, id) {
                    Some(writer) => writer,
                    None => return,
                },
            };
            // Bytes handed to a writer are unacknowledged as far as precedence is concerned, until
            // they are written or dropped.
            state.queued += bytes.len() as u64;
            if let Err(unsent) = writer.send(Command::Write(bytes))
                && let Command::Write(bytes) = unsent.0
            {
                state.queued -= bytes.len() as u64;
            }
        }
        Out::Finish(id) | Out::Reset(id) => {
            let command = if matches!(out, Out::Finish(_)) {
                Command::Finish
            } else {
                Command::Reset
            };
            let mut state = shared.lock();
            // A reset can be the first thing on a stream of this side's: it is opened, then reset.
            if matches!(out, Out::Reset(_)) {
                let _ = writer_of(&mut state, open, id);
            }
            if let Some(writer) = state.writers.remove(&id) {
                let _ = writer.send(command);
            }
        }
        Out::CloseSession => {
            // Each side's control stream is done once both let it go, which the session needs
            // before it can end with every stream done.
            let _ = control.send(Command::Finish);
            let let_go = shared.lock().let_go_peer_control.take();
            if let Some(let_go) = let_go {
                let_go();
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
        let stream = Shareable(Arc::new(Mutex::new(Some(stream))));
        if number == 1 {
            let held = stream.clone();
            shared.lock().let_go_peer_control = Some(Box::new(move || {
                if let Some(stream) = held.lock().take() {
                    tokio::spawn(stream.close());
                }
            }));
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
        shared.lock().writers.insert(id, tx);
        tokio::spawn(read(
            shared.clone(),
            Named::Conversation(id),
            stream.clone(),
            true,
        ));
        tokio::spawn(write(shared.clone(), Some(id), stream, rx));
    }
}

/// Writes what the engine sends on a stream, then ends or resets it.
async fn write<T: Stream>(
    shared: Arc<Shared>,
    id: Option<ConversationId>,
    mut stream: Shareable<T>,
    mut commands: mpsc::UnboundedReceiver<Command>,
) {
    while let Some(command) = commands.recv().await {
        match command {
            Command::Write(bytes) => {
                let written = stream.write_all(&bytes).await;
                shared.lock().queued -= bytes.len() as u64;
                // Room in the session's window can let a part that precedence held be written.
                shared.bump();
                if written.is_err() {
                    break;
                }
            }
            Command::Finish | Command::Reset => {
                let taken = stream.lock().take();
                let Some(taken) = taken else { break };
                if matches!(command, Command::Reset) {
                    taken.reset(VIOLATION);
                    let done = taken.done();
                    drop(taken);
                    done.await;
                    if let Some(id) = id {
                        shared.lock().engine.done(id);
                    }
                } else if let Some(id) = id {
                    let ended = taken.close().await;
                    let mut state = shared.lock();
                    match ended {
                        Ended::Finished => state.engine.done(id),
                        // A reset that came after this side let the stream go is still a reset:
                        // the peer did not read all this side wrote.
                        Ended::Reset => {
                            if let Err(problem) = state.engine.peer_reset(id) {
                                state.violations.push(problem);
                            }
                        }
                        Ended::Unfinished => {}
                    }
                } else {
                    taken.close().await;
                }
                shared.bump();
                break;
            }
        }
    }
    // Bytes that will never be written must not hold room in the session's window.
    while let Ok(Command::Write(bytes)) = commands.try_recv() {
        shared.lock().queued -= bytes.len() as u64;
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
    let mut changes = shared.changed.subscribe();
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
    }
    loop {
        // Changes from here on are seen by the wait below, so none made after the engine is
        // looked at is missed.
        changes.borrow_and_update();
        let (fed, want_more, room) = {
            let mut state = shared.lock();
            let (fed, broken) = Shared::feed(&mut state, named, false, &mut first);
            if broken {
                drop(state);
                shared.bump();
                return;
            }
            if let Named::Conversation(id) = named
                && !first
                && !state.engine.holds(id)
            {
                state.decoders.remove(&named);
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
            (
                fed,
                wants,
                longest.saturating_sub(decoder.buffered()).min(READ),
            )
        };
        if fed {
            shared.bump();
        }
        if !want_more || room == 0 {
            let ended = async {
                match ending.as_mut() {
                    Some(ended) => ended.await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { return },
                () = ended => {
                    ending = None;
                    let reset = stream.lock().as_ref().and_then(Stream::reset_by_peer);
                    if let (Named::Conversation(id), Some(_)) = (named, reset) {
                        let mut state = shared.lock();
                        if let Err(problem) = state.engine.peer_reset(id) {
                            state.violations.push(problem);
                        }
                        state.decoders.remove(&named);
                        drop(state);
                        shared.bump();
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
                    drop(state);
                    shared.bump();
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
                    if let (Named::Conversation(id), Some(_)) = (named, reset)
                        && let Err(problem) = state.engine.peer_reset(id)
                    {
                        state.violations.push(problem);
                    }
                    // A stream reset, or let go here, has nothing more to give. Otherwise the
                    // session has ended, and its frames already read are taken as it ends.
                    if reset.is_some() || let_go {
                        state.decoders.remove(&named);
                    }
                    drop(state);
                    shared.bump();
                    return;
                }
            },
            changed = changes.changed() => if changed.is_err() { return },
        }
    }
}
