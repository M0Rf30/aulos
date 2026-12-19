// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Cancelling the editor's background jobs.
//!
//! Every job the state hands out carries a [`CancelToken`]; the state keeps a
//! clone and cancels it when the user gives up (or replaces the work). A job
//! checks the token before it starts its next unit of work and races its
//! network waits against [`CancelToken::cancelled`], so a queued save, scan
//! or MusicBrainz request never runs once it was cancelled and the throttled
//! services are not kept busy for results nobody wants. A unit already inside
//! a blocking call (decoding audio for a fingerprint, writing a file) is not
//! interrupted: writes finish so a file is never left half-written.

use futures::future::{Either, select};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Inner {
    cancelled: AtomicBool,
    wake: Notify,
}

/// A shared "stop" flag a job can poll or await.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<Inner>);

impl CancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops every job holding a clone of this token.
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        self.0.wake.notify_waiters();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    /// Resolves once the token is cancelled.
    pub async fn cancelled(&self) {
        loop {
            let notified = self.0.wake.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }

    /// `work`'s output, or `None` when the token is cancelled first (the
    /// work is dropped; a blocking call it was waiting for runs to its end).
    pub async fn run<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        if self.is_cancelled() {
            return None;
        }
        match select(pin!(work), pin!(self.cancelled())).await {
            Either::Left((value, _)) => Some(value),
            Either::Right(((), _)) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancelled_token_stops_work_before_it_starts() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        token.cancel();
        assert!(clone.is_cancelled());
        let out = futures::executor::block_on(clone.run(async { 1 }));
        assert_eq!(out, None);
    }

    #[test]
    fn work_that_finishes_first_is_returned_and_pending_work_is_abandoned() {
        let token = CancelToken::new();
        assert_eq!(futures::executor::block_on(token.run(async { 7 })), Some(7));
        let stopper = token.clone();
        let out = futures::executor::block_on(token.run(async move {
            stopper.cancel();
            futures::future::pending::<u8>().await
        }));
        assert_eq!(out, None);
    }
}
