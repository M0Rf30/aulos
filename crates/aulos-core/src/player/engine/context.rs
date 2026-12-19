// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! State shared between the controlling side and the playback thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

use playcore::convert::db_to_linear;
use playcore::decoder::SymphoniaDecoder;
use playcore::fade::FadeControl;

use super::lookahead::*;
use super::source::*;
use crate::player::backend::PlayerError;
use crate::player::eq_source::SharedCoeffs;
#[cfg(feature = "visualizer")]
use crate::player::pcm::PcmBuffer;

pub type Result<T, E = PlayerError> = std::result::Result<T, E>;

/// Interleaved `f32` samples decoded per chunk (matches rmpd's `BUFFER_SIZE`).
pub(super) const BUFFER_SIZE: usize = 4096;

/// Default output ring-buffer depth in milliseconds (matches rmpd's default;
/// see `CpalOutput::start`'s channel-depth sizing).
pub(super) const DEFAULT_BUFFER_TIME_MS: u32 = 500;

/// Lock-free playback run-state values stored in `Arc<AtomicU8>`.
pub(super) const RUN_STOPPED: u8 = 0;
pub(super) const RUN_PLAYING: u8 = 1;
pub(super) const RUN_PAUSED: u8 = 2;

/// Out-of-band commands sent to the playback thread (mirrors rmpd's
/// `PlaybackCommand`, minus everything but seek — aulos has no CUE ranges).
pub(super) enum EngineCommand {
    Seek(Duration),
}

/// What to run on the freshly spawned playback thread.
pub(super) enum ThreadStart {
    /// Already open (local files — opened synchronously by `play()`).
    Ready(SymphoniaDecoder),
    /// Opened lazily on the playback thread (HTTP streams).
    Pending(PlaySource),
}

/// Lock-free playback status, readable by the controlling side
/// (`LocalBackend`) without ever touching the hot loop.
#[derive(Default)]
pub(super) struct SharedStatus {
    /// Nanoseconds of the current track played so far.
    pub(super) position_nanos: AtomicU64,
    /// Nanoseconds total duration of the current track (0 = unknown).
    pub(super) duration_nanos: AtomicU64,
    /// `true` between `play()` returning and the playback thread finishing
    /// its open/probe — generalizes the pre-engine backend's HTTP-only
    /// `loading` flag to both source kinds (for local files this window is
    /// a header-probe's worth of time; for HTTP it is a real network RTT).
    pub(super) probing: AtomicBool,
    /// Set by the playback thread whenever it crosses a track boundary
    /// (gapless/crossfade-advanced, or truly exhausted) — mirrors the old
    /// `TrackBoundarySource`'s shared flag. A pulse: consumed by
    /// `is_finished()`, and cleared by `play()`/`stop()`.
    pub(super) track_finished: AtomicBool,
    /// Set once the playback thread has permanently stopped because the
    /// whole queue is exhausted (no pending track at the final EOS).
    /// Fallback for `is_finished()`, analogous to the old backend's
    /// `sink.empty()` check. An output failure does NOT set it: see
    /// [`Self::failed`].
    pub(super) queue_exhausted: AtomicBool,
    /// Set when the playback thread stopped because the output failed (the
    /// device was lost, or no output could be opened). Not end-of-queue:
    /// `is_finished()` stays `false` so the player does not advance to a
    /// track that would hit the same dead output. Sticky until
    /// `play()`/`stop()`; the message is handed out once by
    /// [`PlaybackEngine::take_failure`].
    pub(super) failed: AtomicBool,
    pub(super) failure: Mutex<Option<String>>,
    /// A network look-ahead is queued and not yet opening: the playback
    /// loops watch for the moment to start it (see [`start_pending_open`]).
    /// Written under the look-ahead slot's lock, by `queue_next` and by the
    /// playback thread, so neither overwrites the other's news.
    pub(super) preopen_waiting: AtomicBool,
}

impl SharedStatus {
    pub(super) fn reset_for_play(&self) {
        self.probing.store(true, Ordering::Release);
        self.preopen_waiting.store(false, Ordering::Release);
        self.track_finished.store(false, Ordering::Release);
        self.queue_exhausted.store(false, Ordering::Release);
        self.clear_failure();
        self.position_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    pub(super) fn reset_for_stop(&self) {
        self.probing.store(false, Ordering::Release);
        self.preopen_waiting.store(false, Ordering::Release);
        self.track_finished.store(false, Ordering::Release);
        self.queue_exhausted.store(false, Ordering::Release);
        self.clear_failure();
        self.position_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    pub(super) fn clear_failure(&self) {
        let mut slot = self.failure.lock();
        *slot = None;
        self.failed.store(false, Ordering::Release);
    }
}

/// Everything the playback thread needs, cloned once per `play()` call.
/// All fields are `Arc`s so `#[derive(Clone)]` is cheap and config changes
/// (volume, crossfade, EQ, the visualizer buffer) made on the controlling
/// side are visible to the hot loop immediately, with no respawn.
#[derive(Clone)]
pub(super) struct ThreadContext {
    pub(super) run_state: Arc<AtomicU8>,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub(super) volume: Arc<AtomicU8>,
    pub(super) eq_coeffs: SharedCoeffs,
    pub(super) eq_bypass: Arc<AtomicBool>,
    /// `f32` crossfade seconds, bit-packed for lock-free reads.
    pub(super) crossfade_bits: Arc<AtomicU32>,
    /// Whether decoders trim encoder delay/padding (the user's gapless
    /// setting); read when a decoder is opened.
    pub(super) gapless: Arc<AtomicBool>,
    pub(super) next_track: Arc<Mutex<Option<PendingTrack>>>,
    pub(super) status: Arc<SharedStatus>,
    /// Fade in/out ramp control shared with the output's device callback.
    pub(super) fade: Arc<FadeControl>,
    /// Set (together with `stop_flag`) when this thread should fade out
    /// before closing its stream — see `PlaybackEngine::retire`.
    pub(super) graceful_stop: Arc<AtomicBool>,
    #[cfg(feature = "visualizer")]
    pub(super) pcm_buffer: Arc<Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>,
}

impl ThreadContext {
    /// Record that this thread is stopping because the output failed. The
    /// end of the thread then leaves `queue_exhausted` unset, so the player
    /// reports `message` instead of advancing to the next track. Ignored
    /// once this thread was told to stop: a write that failed during a
    /// teardown is not a failure. The flag is checked under the status lock
    /// that `play()`/`stop()` also take when clearing, so a thread being
    /// replaced can never leave its failure behind for the next one.
    pub(super) fn report_failure(&self, message: impl Into<String>) {
        let mut slot = self.status.failure.lock();
        if self.stop_flag.load(Ordering::Acquire) {
            return;
        }
        *slot = Some(message.into());
        self.status.failed.store(true, Ordering::Release);
        self.status.probing.store(false, Ordering::Release);
    }
}

/// Count `samples` more played samples of the current track and publish the
/// position.
pub(super) fn advance_position(
    total_samples: &mut u64,
    samples: usize,
    samples_per_second: u64,
    ctx: &ThreadContext,
) {
    *total_samples += samples as u64;
    ctx.status.position_nanos.store(
        units_to_nanos(*total_samples, samples_per_second),
        Ordering::Release,
    );
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Seek the decoder and move the reported position; `false` (and no position
/// change) when the decoder cannot seek, so callers keep the buffered audio.
pub(super) fn apply_seek(
    decoder: &mut SymphoniaDecoder,
    position: Duration,
    samples_per_second: u64,
    total_samples: &mut u64,
    ctx: &ThreadContext,
) -> bool {
    match decoder.seek(position.as_secs_f64()) {
        Ok(()) => {
            *total_samples = (position.as_secs_f64() * samples_per_second as f64).round() as u64;
            ctx.status
                .position_nanos
                .store(position.as_nanos() as u64, Ordering::Release);
            true
        }
        Err(e) => {
            tracing::error!("seek failed: {e}");
            false
        }
    }
}

/// Convert a running unit count (samples or DSD bytes) at `units_per_second`
/// into nanoseconds, without overflowing for very long tracks.
pub(super) fn units_to_nanos(units: u64, units_per_second: u64) -> u64 {
    if units_per_second == 0 {
        return 0;
    }
    (u128::from(units) * 1_000_000_000u128 / u128::from(units_per_second)) as u64
}

/// The largest ReplayGain adjustment (either way, dB) the engine applies.
/// Tags are untrusted input: without a bound a malformed value would be a
/// full-scale blast.
pub(super) const MAX_REPLAY_GAIN_DB: f32 = 30.0;

/// The linear multiplier for a ReplayGain adjustment in dB: none or a
/// non-finite value (a `nan`/`inf` tag) means 0 dB, anything else is clamped
/// to ±[`MAX_REPLAY_GAIN_DB`].
pub(super) fn replay_gain_linear(db: Option<f32>) -> f32 {
    match db {
        Some(db) if db.is_finite() => {
            db_to_linear(db.clamp(-MAX_REPLAY_GAIN_DB, MAX_REPLAY_GAIN_DB))
        }
        _ => 1.0,
    }
}

pub(super) fn secs_to_nanos(secs: Option<f64>) -> u64 {
    secs.map(|s| (s.max(0.0) * 1_000_000_000.0) as u64)
        .unwrap_or(0)
}
