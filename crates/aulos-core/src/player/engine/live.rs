// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reopening a stream that dropped: a live radio connection, or a streamed
//! track cut off before its end.

use std::sync::atomic::Ordering;
use std::time::Duration;

use playcore::decoder::{AudioFormat as DecoderFormat, SymphoniaDecoder};

use super::context::*;
use super::output::sleep_unless_stopped;
use super::source::*;

/// Maximum consecutive reconnect attempts for a live radio stream hiccup
/// (transient network drop, server-side reset) before giving up.
pub(super) const MAX_LIVE_RECONNECT_ATTEMPTS: u32 = 5;

/// Maximum reopen attempts for a streamed track that was cut off. The range
/// reader already resumes a broken body a few times on its own; these cover
/// a connection that stayed down longer.
pub(super) const MAX_RESUME_ATTEMPTS: u32 = 4;

/// A streamed track that stops this many seconds short of its known length
/// was cut off, not finished.
pub(super) const CUT_OFF_TOLERANCE_SECS: f64 = 2.0;

/// Reopen `source` for up to `attempts` tries with a capped, linear
/// backoff of `backoff_step` per attempt, seeking to `seek_to` when given.
/// Bails out at once when `stop()` is requested, including mid-backoff, so
/// the user's Stop is never delayed by a reconnect loop.
fn reopen(
    source: &PlaySource,
    attempts: u32,
    backoff_step: Duration,
    seek_to: Option<f64>,
    ctx: &ThreadContext,
) -> Option<SymphoniaDecoder> {
    for attempt in 1..=attempts {
        if ctx.stop_flag.load(Ordering::Acquire) {
            return None;
        }
        let reopened = source
            .clone()
            .open_decoder(&ctx.stop_flag, ctx.gapless.load(Ordering::Acquire))
            .and_then(|mut decoder| {
                if let Some(position) = seek_to {
                    decoder.seek(position)?;
                }
                Ok(decoder)
            });
        match reopened {
            Ok(decoder) => {
                tracing::info!("stream reopened after a drop (attempt {attempt})");
                return Some(decoder);
            }
            Err(e) => {
                tracing::warn!("stream reopen attempt {attempt}/{attempts} failed: {e}");
                if attempt == attempts {
                    break;
                }
                let backoff = (backoff_step * attempt).min(Duration::from_secs(8));
                sleep_unless_stopped(backoff, Some(&ctx.stop_flag));
            }
        }
    }
    tracing::error!("stream reopen exhausted {attempts} attempts, giving up");
    None
}

/// What `try_reconnect` found on success.
pub(super) enum Reconnected {
    /// The stream is back in the format the output was opened for.
    SameFormat {
        decoder: SymphoniaDecoder,
        /// A live stream starts over, so the position restarts at zero; a
        /// resumed track continues where it was.
        restarted: bool,
    },
    /// A live stream came back in another format: the caller rebuilds the
    /// output around the new decoder.
    FormatChanged(SymphoniaDecoder, f32),
}

/// Reopen the current stream after a read error or a premature end: a live
/// stream is reconnected from scratch, a streamed track is reopened and
/// seeked to `position_secs`. `None` when there is nothing to reopen (a
/// local file), every attempt failed, or a resumed track came back in
/// another format.
pub(super) fn try_reconnect(
    retry: Option<&PlaySource>,
    position_secs: f64,
    format: DecoderFormat,
    gain: f32,
    ctx: &ThreadContext,
) -> Option<Reconnected> {
    let source = retry?;
    match source {
        PlaySource::LiveStream { .. } => {
            let decoder = reopen(
                source,
                MAX_LIVE_RECONNECT_ATTEMPTS,
                Duration::from_millis(300),
                None,
                ctx,
            )?;
            if !decoder.is_dsd() && decoder.format() == format {
                Some(Reconnected::SameFormat {
                    decoder,
                    restarted: true,
                })
            } else {
                Some(Reconnected::FormatChanged(decoder, gain))
            }
        }
        PlaySource::Reader { .. } => {
            let decoder = reopen(
                source,
                MAX_RESUME_ATTEMPTS,
                Duration::from_secs(1),
                Some(position_secs),
                ctx,
            )?;
            (!decoder.is_dsd() && decoder.format() == format).then_some(Reconnected::SameFormat {
                decoder,
                restarted: false,
            })
        }
        PlaySource::LocalFile(_) => None,
    }
}

/// Whether a read that returned nothing left a streamed track cut off short
/// of its known length (as opposed to a clean end). Local files are never
/// judged by this: a partial last frame sets `truncated` on a file that is
/// complete for all practical purposes, and there is nothing to reopen.
pub(super) fn cut_off(
    decoder: &SymphoniaDecoder,
    retry: Option<&PlaySource>,
    played_secs: f64,
) -> bool {
    matches!(retry, Some(PlaySource::Reader { .. }))
        && decoder.truncated()
        && decoder
            .duration()
            .is_some_and(|total| total - played_secs > CUT_OFF_TOLERANCE_SECS)
}

/// Whether `retry` is a live radio stream (which has no natural end: a bare
/// end of stream there is a dropped connection).
pub(super) fn is_live(retry: Option<&PlaySource>) -> bool {
    matches!(retry, Some(PlaySource::LiveStream { .. }))
}

/// Stops a stream that is reopened over and over without getting any
/// further: each reopen that works is followed by another break at the same
/// spot. A few such rounds in a row end the playback with a failure.
#[derive(Default)]
pub(super) struct ResumeGuard {
    at: Option<u64>,
    stalled: u32,
}

impl ResumeGuard {
    /// Rounds without progress tolerated before giving up.
    const MAX_STALLED: u32 = 3;

    /// Whether to try reopening a stream that broke after `position`
    /// samples.
    pub(super) fn allow(&mut self, position: u64) -> bool {
        if self.at == Some(position) {
            self.stalled += 1;
        } else {
            self.stalled = 0;
        }
        self.at = Some(position);
        self.stalled < Self::MAX_STALLED
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_gives_up_on_a_stream_that_never_gets_further() {
        let mut guard = ResumeGuard::default();
        assert!(guard.allow(1_000));
        assert!(guard.allow(1_000));
        assert!(guard.allow(1_000));
        assert!(!guard.allow(1_000));
    }

    #[test]
    fn progress_resets_the_guard() {
        let mut guard = ResumeGuard::default();
        for _ in 0..3 {
            guard.allow(1_000);
        }
        assert!(guard.allow(2_000));
        assert!(guard.allow(2_000));
    }
}
