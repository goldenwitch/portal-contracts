// SPDX-License-Identifier: BUSL-1.1
//! A session in memory, with the rules of Portal's that the adapter relies on: a side's
//! streams are numbered from 1 in the order it opens them; a stream is done once each side has
//! let its half go, or once it is reset, which the peer answers at once; closing the session
//! lets the peer take no more streams once those it opened are taken; and losing it makes
//! reads and writes fail. A side holds the bytes it wrote unacknowledged until the peer reads
//! them, or they are discarded by a reset or by the peer letting its half go. For tests of the
//! adapter, and of what is built on it.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use crate::{Ended, Session, Stream};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::watch;

#[derive(Default)]
struct Half {
    bytes: VecDeque<u8>,
    ended: bool,
    /// The reader let the stream go.
    gone: bool,
    reader: Option<Waker>,
}

#[derive(Default)]
struct Pipe {
    /// The half each side writes, by side.
    halves: [Half; 2],
    let_go: [bool; 2],
    reset: Option<(u64, usize)>,
}

impl Pipe {
    fn done(&self) -> bool {
        self.reset.is_some() || (self.let_go[0] && self.let_go[1])
    }
}

#[derive(Default)]
struct Book {
    pipes: HashMap<(usize, u64), Pipe>,
    opened: [u64; 2],
    waiting: [VecDeque<(usize, u64)>; 2],
    closed: [bool; 2],
    lost: bool,
    /// The bytes each side wrote that the peer has not read, and that were not discarded.
    unacked: [u64; 2],
    /// The bytes of each side's that the peer has read, over the session.
    acked: [u64; 2],
}

impl Book {
    fn ended(&self) -> bool {
        self.lost || (self.closed[0] && self.closed[1] && self.pipes.values().all(Pipe::done))
    }

    /// Lets go of the bytes `side` wrote that will never be read.
    fn discard(&mut self, side: usize, bytes: usize) {
        self.unacked[side] = self.unacked[side].saturating_sub(bytes as u64);
    }
}

struct Shared {
    book: Mutex<Book>,
    changed: watch::Sender<u64>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Book> {
        self.book.lock().expect("book")
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    async fn until(self: &Arc<Self>, mut reached: impl FnMut(&Book) -> bool) {
        let mut changes = self.changed.subscribe();
        loop {
            if reached(&self.lock()) {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }
}

/// One side of a session in memory.
pub struct Memory {
    shared: Arc<Shared>,
    side: usize,
}

/// Two sides of one session.
pub fn pair() -> (Memory, Memory) {
    let (changed, _) = watch::channel(0);
    let shared = Arc::new(Shared {
        book: Mutex::new(Book::default()),
        changed,
    });
    (
        Memory {
            shared: shared.clone(),
            side: 0,
        },
        Memory { shared, side: 1 },
    )
}

/// Ends the session as broken, as Portal does once the peer has been gone too long.
pub fn lose(side: &Memory) {
    let mut book = side.shared.lock();
    book.lost = true;
    for pipe in book.pipes.values_mut() {
        for half in &mut pipe.halves {
            if let Some(waker) = half.reader.take() {
                waker.wake();
            }
        }
    }
    drop(book);
    side.shared.bump();
}

impl Memory {
    /// A handle on the same side.
    pub fn handle(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            side: self.side,
        }
    }

    /// The streams of the session that are not done.
    pub fn open_streams(&self) -> usize {
        self.shared
            .lock()
            .pipes
            .values()
            .filter(|p| !p.done())
            .count()
    }
}

impl Session for Memory {
    type Stream = MemoryStream;

    fn open_stream(&self) -> impl Future<Output = io::Result<MemoryStream>> + Send {
        let mut book = self.shared.lock();
        let result = if book.closed[self.side] || book.lost {
            Err(io::ErrorKind::BrokenPipe.into())
        } else {
            book.opened[self.side] += 1;
            let key = (self.side, book.opened[self.side]);
            book.pipes.insert(key, Pipe::default());
            book.waiting[1 - self.side].push_back(key);
            Ok(MemoryStream {
                shared: self.shared.clone(),
                key,
                side: self.side,
            })
        };
        drop(book);
        self.shared.bump();
        async move { result }
    }

    fn accept_stream(&self) -> impl Future<Output = Option<MemoryStream>> + Send {
        let (shared, side) = (self.shared.clone(), self.side);
        async move {
            shared
                .until(|book| {
                    !book.waiting[side].is_empty()
                        || book.closed[side]
                        || book.closed[1 - side]
                        || book.lost
                })
                .await;
            let key = shared.lock().waiting[side].pop_front()?;
            Some(MemoryStream { shared, key, side })
        }
    }

    fn close(&self) {
        self.shared.lock().closed[self.side] = true;
        self.shared.bump();
    }

    fn unacked(&self) -> u64 {
        self.shared.lock().unacked[self.side]
    }

    fn acked(&self) -> impl Future<Output = ()> + Send + 'static {
        let (shared, side) = (self.shared.clone(), self.side);
        let acked = shared.lock().acked[side];
        async move {
            shared
                .until(|book| book.acked[side] != acked || book.ended())
                .await;
        }
    }

    /// A session in memory has started when it is made: its peer is the other of the pair.
    fn started(&self) -> impl Future<Output = Result<(), portal::NotStarted>> + Send + 'static {
        std::future::ready(Ok(()))
    }

    fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let shared = self.shared.clone();
        async move {
            shared.until(Book::ended).await;
        }
    }
}

/// A stream of a session in memory.
pub struct MemoryStream {
    shared: Arc<Shared>,
    key: (usize, u64),
    side: usize,
}

impl MemoryStream {
    fn with<R>(&self, f: impl FnOnce(&mut Pipe, bool) -> R) -> R {
        self.with_book(|book| {
            let lost = book.lost;
            f(book.pipes.get_mut(&self.key).expect("pipe"), lost)
        })
    }

    fn with_book<R>(&self, f: impl FnOnce(&mut Book) -> R) -> R {
        let mut book = self.shared.lock();
        let result = f(&mut book);
        drop(book);
        self.shared.bump();
        result
    }
}

impl AsyncRead for MemoryStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let side = self.side;
        let mut book = self.shared.lock();
        let lost = book.lost;
        let pipe = book.pipes.get_mut(&self.key).expect("pipe");
        if pipe.reset.is_some() {
            return Poll::Ready(Err(io::ErrorKind::ConnectionReset.into()));
        }
        if lost {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        let half = &mut pipe.halves[1 - side];
        if !half.bytes.is_empty() {
            let n = buf.remaining().min(half.bytes.len());
            let bytes: Vec<u8> = half.bytes.drain(..n).collect();
            buf.put_slice(&bytes);
            // Reading them acknowledges them, which the writer may be waiting for.
            book.discard(1 - side, n);
            book.acked[1 - side] += n as u64;
            drop(book);
            self.shared.bump();
            return Poll::Ready(Ok(()));
        }
        if half.ended {
            return Poll::Ready(Ok(()));
        }
        half.reader = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl AsyncWrite for MemoryStream {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let (side, key) = (self.side, self.key);
        Poll::Ready(self.with_book(|book| {
            let lost = book.lost;
            let pipe = book.pipes.get_mut(&key).expect("pipe");
            if lost || pipe.reset.is_some() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let half = &mut pipe.halves[side];
            let kept = !half.gone;
            if kept {
                half.bytes.extend(buf);
            }
            if let Some(waker) = half.reader.take() {
                waker.wake();
            }
            if kept {
                book.unacked[side] += buf.len() as u64;
            }
            Ok(buf.len())
        }))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let side = self.side;
        self.with(|pipe, _| {
            pipe.halves[side].ended = true;
            if let Some(waker) = pipe.halves[side].reader.take() {
                waker.wake();
            }
        });
        Poll::Ready(Ok(()))
    }
}

impl Stream for MemoryStream {
    fn number(&self) -> u64 {
        self.key.1
    }

    fn reset(&self, code: u64) {
        let (side, key) = (self.side, self.key);
        self.with_book(|book| {
            let pipe = book.pipes.get_mut(&key).expect("pipe");
            if pipe.reset.is_some() {
                return;
            }
            pipe.reset = Some((code, side));
            let mut discarded = [0; 2];
            for (writer, half) in pipe.halves.iter_mut().enumerate() {
                discarded[writer] = half.bytes.len();
                half.bytes.clear();
                if let Some(waker) = half.reader.take() {
                    waker.wake();
                }
            }
            for (writer, bytes) in discarded.into_iter().enumerate() {
                book.discard(writer, bytes);
            }
        });
    }

    fn reset_by_peer(&self) -> Option<u64> {
        let side = self.side;
        self.with(|pipe, _| {
            pipe.reset
                .filter(|(_, by)| *by != side)
                .map(|(code, _)| code)
        })
    }

    fn done(&self) -> impl Future<Output = ()> + Send + 'static {
        let (shared, key) = (self.shared.clone(), self.key);
        async move {
            shared
                .until(|book| book.lost || book.pipes.get(&key).is_some_and(Pipe::done))
                .await;
        }
    }

    fn close(self) -> impl Future<Output = Ended> + Send + 'static {
        let (side, key) = (self.side, self.key);
        self.with_book(|book| {
            let pipe = book.pipes.get_mut(&key).expect("pipe");
            pipe.let_go[side] = true;
            pipe.halves[side].ended = true;
            if let Some(waker) = pipe.halves[side].reader.take() {
                waker.wake();
            }
            let theirs = &mut pipe.halves[1 - side];
            theirs.gone = true;
            let discarded = theirs.bytes.len();
            theirs.bytes.clear();
            book.discard(1 - side, discarded);
        });
        let (shared, key) = (self.shared.clone(), self.key);
        async move {
            shared
                .until(|book| book.lost || book.pipes.get(&key).is_some_and(Pipe::done))
                .await;
            let book = shared.lock();
            match book.pipes.get(&key) {
                Some(pipe) if pipe.reset.is_some() => Ended::Reset,
                Some(pipe) if pipe.done() => Ended::Finished,
                _ => Ended::Unfinished,
            }
        }
    }
}
