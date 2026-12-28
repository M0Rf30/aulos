// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The look-ahead slot: the next track, queued ahead for gapless and crossfade.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use web_time::Instant;

use playcore::decoder::SymphoniaDecoder;

use super::context::*;
use super::source::*;
use crate::player::backend::PlayerError;

/// A track queued via [`PlaybackEngine::queue_next`] for gapless/crossfade
/// look-ahead — mirrors rmpd's `next_song` slot (see the report's §7).
pub(super) struct PendingTrack {
    pub(super) source: PendingSource,
    pub(super) replay_gain_db: Option<f32>,
    /// The caller's identity for this track, echoed in
    /// [`PlaybackEvent::Advanced`] when the thread moves on to it, so the
    /// controlling side can tell the track it queued from one it has
    /// replaced since.
    pub(super) token: u64,
    /// What to reopen if the stream drops while this track plays.
    pub(super) retry: Option<PlaySource>,
}

/// A claimed look-ahead track, opened.
pub(super) struct Claimed {
    pub(super) decoder: SymphoniaDecoder,
    pub(super) gain: f32,
    pub(super) token: u64,
    pub(super) retry: Option<PlaySource>,
}

/// How a queued track becomes a decoder at the track boundary.
pub(super) enum PendingSource {
    /// Not opened yet. A local file is opened on the playback thread when
    /// claimed: a header probe takes milliseconds, which the output buffer
    /// covers, and opening it early would only hold a file handle. A network
    /// source is moved on to [`Self::Opening`] by [`start_pending_open`] once
    /// the current track nears its end, and is opened on the spot only if it
    /// is claimed before that (a skip, a short track).
    Lazy(PlaySource),
    /// Being opened on a helper thread, so the boundary only claims the
    /// result instead of waiting on an HTTP connect + probe. Dropping the
    /// receiver (slot cleared, replaced, stop, engine drop) makes the
    /// helper's `send` fail once its open returns, which drops the decoder
    /// and with it the connection; nothing waits on the helper.
    Opening(std::sync::mpsc::Receiver<Result<SymphoniaDecoder>>),
    /// Already open and rewound to the start: a look-ahead that a
    /// crossfade claimed and then abandoned, handed back so the gapless
    /// advance at end-of-stream still finds it.
    Opened(Box<SymphoniaDecoder>),
    /// A look-ahead a crossfade claimed but could not open, left in the
    /// slot so the end-of-stream claim reports it (and so a re-queue from
    /// the controlling side replaces it like any other look-ahead).
    Failed(String),
}

impl PendingSource {
    /// Whether this is a network source whose open [`Self::start_opening`]
    /// can begin ahead of the boundary.
    pub(super) fn is_remote(&self) -> bool {
        matches!(self, Self::Lazy(source) if !matches!(source, PlaySource::LocalFile(_)))
    }

    /// Begin opening a network source on a helper thread; anything else is
    /// returned unchanged. A failed open stays in the channel and reaches
    /// the claim as an `Err`, like a failed open at the boundary.
    pub(super) fn start_opening(self, stop: &Arc<AtomicBool>, gapless: bool) -> Self {
        if !self.is_remote() {
            return self;
        }
        let Self::Lazy(source) = self else {
            unreachable!("is_remote holds only for Lazy")
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("aulos-next-open".into())
            .spawn({
                let tx = tx.clone();
                let stop = Arc::clone(stop);
                move || {
                    let began = Instant::now();
                    let result = source.open_decoder(&stop, gapless);
                    tracing::debug!(
                        elapsed_ms = began.elapsed().as_millis(),
                        ok = result.is_ok(),
                        "pre-opened the next streamed track"
                    );
                    let _ = tx.send(result);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("cannot spawn next-track opener: {e}");
            drop(tx);
            // The receiver reports a disconnect, i.e. a failed open.
        }
        Self::Opening(rx)
    }

    pub(super) fn open(self, stop: &Arc<AtomicBool>, gapless: bool) -> Result<SymphoniaDecoder> {
        match self {
            Self::Lazy(source) => {
                if !matches!(source, PlaySource::LocalFile(_)) {
                    tracing::info!("the next streamed track was not pre-opened; opening it now");
                }
                source.open_decoder(stop, gapless)
            }
            Self::Opened(decoder) => Ok(*decoder),
            Self::Failed(message) => Err(PlayerError(message)),
            Self::Opening(rx) => {
                let began = Instant::now();
                let result = loop {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(result) => break result,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if stop.load(Ordering::Acquire) {
                                break Err(PlayerError("next-track open cancelled".into()));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            break Err(PlayerError(
                                "next-track opener ended without a result".into(),
                            ));
                        }
                    }
                };
                let waited = began.elapsed();
                if waited >= SLOW_CLAIM {
                    tracing::info!(
                        waited_ms = waited.as_millis(),
                        "the pre-opened next track was not ready at the boundary"
                    );
                }
                result
            }
        }
    }
}

/// How long before the end of the current track a streamed look-ahead track
/// starts opening (connect, first bytes, format probe), so it is decoded and
/// buffered by the boundary. Covers the 10 s connect timeout, the prebuffer
/// wait and the probe, with room to spare; opening much earlier would only
/// hold a connection and buffered bytes for a track the user may yet skip.
pub(super) const PRE_OPEN_LEAD_SECS: f64 = 25.0;

/// The crossfade claims the look-ahead this early, so the opening starts
/// that much before the crossfade does.
pub(super) const PRE_OPEN_CROSSFADE_MARGIN_SECS: f64 = 10.0;

/// A claim that had to wait this long for the opening look-ahead is logged
/// as a gap.
pub(super) const SLOW_CLAIM: Duration = Duration::from_millis(50);

/// How long before the end of the current track a look-ahead network source
/// starts opening: [`PRE_OPEN_LEAD_SECS`], or earlier when the crossfade
/// claims the look-ahead earlier than that.
pub(super) fn pre_open_lead_secs(crossfade_secs: f32) -> f64 {
    PRE_OPEN_LEAD_SECS.max(f64::from(crossfade_secs) + PRE_OPEN_CROSSFADE_MARGIN_SECS)
}

/// Whether the look-ahead should start opening: `remaining` seconds are left
/// of the current track, `None` when its length is unknown (then there is no
/// telling when the end comes, so open at once).
pub(super) fn pre_open_due(remaining_secs: Option<f64>, crossfade_secs: f32) -> bool {
    remaining_secs.is_none_or(|remaining| remaining <= pre_open_lead_secs(crossfade_secs))
}

/// Start opening a queued network look-ahead if the current track is near
/// enough to its end. Called from the playback loops once per iteration: a
/// single atomic load unless a network look-ahead is waiting.
pub(super) fn start_pending_open(ctx: &ThreadContext, remaining_secs: Option<f64>) {
    if !ctx.status.preopen_waiting.load(Ordering::Acquire) {
        return;
    }
    if !pre_open_due(
        remaining_secs,
        f32::from_bits(ctx.crossfade_bits.load(Ordering::Acquire)),
    ) {
        return;
    }
    let mut slot = ctx.next_track.lock();
    if ctx.stop_flag.load(Ordering::Acquire) {
        return;
    }
    // Under the slot's lock, like the flag's other writer (`queue_next`).
    ctx.status.preopen_waiting.store(false, Ordering::Release);
    if let Some(pending) = slot.take() {
        let source = pending
            .source
            .start_opening(&ctx.stop_flag, ctx.gapless.load(Ordering::Acquire));
        *slot = Some(PendingTrack { source, ..pending });
    }
}

/// Take the look-ahead track out of its slot. A function of its own so the
/// slot's lock is released before the caller opens the track (an HTTP
/// connect + probe, blocking the controlling side's `queue_next` and
/// `clear_next` meanwhile) or runs a crossfade, and so that
/// [`requeue_next`], which locks the slot again, cannot self-deadlock: a
/// guard held in a `let` chain or an `if let` scrutinee lives for the whole
/// block.
///
/// A stopped thread takes nothing: it may wake long after its successor's
/// track was queued. This (like every other use of the slot by a playback
/// thread) is checked under the slot's lock, and the flag is raised before
/// the slot is cleared for the successor.
pub(super) fn claim_next(ctx: &ThreadContext) -> Option<PendingTrack> {
    let mut slot = ctx.next_track.lock();
    if ctx.stop_flag.load(Ordering::Acquire) {
        return None;
    }
    slot.take()
}

/// Open a claimed look-ahead track's decoder, computing its linear gain.
/// The caller decides what a failed open means: the track was claimed, so
/// the controlling side already counts it as the one playing next.
pub(super) fn open_pending(
    pending: PendingTrack,
    stop: &Arc<AtomicBool>,
    gapless: bool,
) -> Result<Claimed> {
    let gain = replay_gain_linear(pending.replay_gain_db);
    match pending.source.open(stop, gapless) {
        Ok(decoder) => Ok(Claimed {
            decoder,
            gain,
            token: pending.token,
            retry: pending.retry,
        }),
        Err(e) => {
            tracing::warn!("failed to open pre-queued next track: {e}");
            Err(e)
        }
    }
}

/// The message for a pre-queued track that could not be opened.
pub(super) fn next_track_failure(e: &PlayerError) -> String {
    format!("Cannot play the next track: {e}")
}

/// Leave a failed look-ahead open in the slot (see [`PendingSource::Failed`]),
/// unless the controlling side already queued something else.
pub(super) fn requeue_failure(error: &PlayerError, ctx: &ThreadContext) {
    let mut slot = ctx.next_track.lock();
    if slot.is_none() && !ctx.stop_flag.load(Ordering::Acquire) {
        *slot = Some(PendingTrack {
            source: PendingSource::Failed(error.0.clone()),
            replay_gain_db: None,
            token: 0,
            retry: None,
        });
    }
}

/// Hand a claimed decoder back to the look-ahead slot, so the advance at
/// end-of-stream still finds it: after an abandoned crossfade (`rewind`: the
/// decoder was read from, so it goes back to its start; dropped when it
/// cannot be rewound), or when the blend never started (a decoder in
/// another format, which is not read). Skipped when the controlling side
/// already queued something else.
pub(super) fn requeue_next(mut claimed: Claimed, rewind: bool, ctx: &ThreadContext) {
    if rewind && let Err(e) = claimed.decoder.seek(0.0) {
        tracing::warn!("cannot rewind abandoned crossfade track; dropping it: {e}");
        return;
    }
    let mut slot = ctx.next_track.lock();
    if slot.is_none() && !ctx.stop_flag.load(Ordering::Acquire) {
        *slot = Some(PendingTrack {
            source: PendingSource::Opened(Box::new(claimed.decoder)),
            replay_gain_db: Some(20.0 * claimed.gain.max(f32::MIN_POSITIVE).log10()),
            token: claimed.token,
            retry: claimed.retry,
        });
    }
}
