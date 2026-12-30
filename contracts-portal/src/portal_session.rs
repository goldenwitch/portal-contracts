// SPDX-License-Identifier: BUSL-1.1
//! Portal's session and streams, as the adapter needs them.

use std::future::Future;
use std::io;

use portal::{Ending, NotStarted, Portal, PortalStream};

use crate::{Ended, Session, Stream};

impl Session for Portal {
    type Stream = PortalStream;

    fn open_stream(&self) -> impl Future<Output = io::Result<PortalStream>> + Send {
        Portal::open_stream(self)
    }

    fn accept_stream(&self) -> impl Future<Output = Option<PortalStream>> + Send {
        Portal::accept_stream(self)
    }

    fn close(&self) {
        Portal::close(self);
    }

    fn unacked(&self) -> u64 {
        let progress = self.state().now().progress;
        progress.written.saturating_sub(progress.acked)
    }

    fn acked(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut state = self.state();
        let acked = state.now().progress.acked;
        async move {
            // Once the session settles, no more acknowledgements come: that resolves it too.
            let _ = state.until(|now| now.progress.acked != acked).await;
        }
    }

    fn started(&self) -> impl Future<Output = Result<(), NotStarted>> + Send + 'static {
        let state = self.state();
        async move { state.started().await }
    }

    fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let state = self.state();
        async move {
            state.ended().await;
        }
    }
}

impl Stream for PortalStream {
    fn number(&self) -> u64 {
        PortalStream::number(self)
    }

    fn reset(&self, code: u64) {
        PortalStream::reset(self, code);
    }

    fn reset_by_peer(&self) -> Option<u64> {
        PortalStream::reset_by_peer(self)
    }

    fn done(&self) -> impl Future<Output = ()> + Send + 'static {
        let done = PortalStream::done(self);
        async move {
            done.await;
        }
    }

    fn close(self) -> impl Future<Output = Ended> + Send + 'static {
        let done = PortalStream::close(self);
        async move {
            match done.await {
                Ending::Finished => Ended::Finished,
                Ending::Reset { .. } => Ended::Reset,
                Ending::Unfinished(_) => Ended::Unfinished,
            }
        }
    }
}
