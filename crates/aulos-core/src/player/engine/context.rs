// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! State shared between the controlling side and the playback thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use parking_lot::Mutex;

use playcore::decoder::SymphoniaDecoder;
use playcore::fade::FadeControl;

use super::lookahead::*;
use super::source::*;
use crate::player::backend::{PlaybackEvent, PlayerError};
use crate::player::eq_source::SharedCoeffs;
pub(super) use crate::player::gain::replay_gain_linear;
#[cfg(feature = "visualizer")]
use crate::player::pcm::PcmBuffer;

pub type Result<T, E = PlayerError> = std::result::Result<T, E>;

/// The failure message of a streamed track that ended before its length.
pub(super) const STREAM_CUT_OFF_MESSAGE: &str = "The stream ended before the end of the track";

/// Interleaved `f32` samples decoded per chunk (matches rmpd's `BUFFER_SIZE`).
pub(super) const BUFFER_SIZE: usize = 4096;

/// How many samples one decoded chunk holds for `channels`-channel audio:
/// [`BUFFER_SIZE`], rounded down to whole frames.
pub(super) fn chunk_len(channels: usize) -> usize {
    let channels = channels.max(1);
    (BUFFER_SIZE / channels).max(1) * channels
}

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

/// A [`PlaybackEvent`] tagged with the play generation it belongs to.
pub(super) type TaggedEvent = (u64, PlaybackEvent);

/// The playback thread's end of the event channel.
#[derive(Clone)]
pub(super) struct EventSink {
    tx: mpsc::Sender<TaggedEvent>,
    /// The `play()` this sink was made for: events of an older one are
    /// dropped by [`PlaybackEngine::poll_event`].
    generation: u64,
    /// This thread's stop flag: a thread told to stop reports nothing, so a
    /// write that failed during a teardown is not a failure.
    stop: Arc<AtomicBool>,
    /// Whether this thread already sent an [`PlaybackEvent::Ended`] or
    /// [`PlaybackEvent::Failed`] (shared by the clones of one `play()`).
    terminal: Arc<AtomicBool>,
}

impl EventSink {
    pub(super) fn new(
        tx: mpsc::Sender<TaggedEvent>,
        generation: u64,
        stop: Arc<AtomicBool>,
        terminal: Arc<AtomicBool>,
    ) -> Self {
        Self {
            tx,
            generation,
            stop,
            terminal,
        }
    }

    fn send(&self, event: PlaybackEvent) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        if matches!(event, PlaybackEvent::Ended | PlaybackEvent::Failed(_)) {
            self.terminal.store(true, Ordering::Release);
        }
        // A closed channel means the engine is gone; nothing to tell.
        let _ = self.tx.send((self.generation, event));
    }

    pub(super) fn advanced(&self, token: u64) {
        self.send(PlaybackEvent::Advanced { token });
    }

    pub(super) fn ended(&self) {
        self.send(PlaybackEvent::Ended);
    }

    pub(super) fn failed(&self, message: String) {
        self.send(PlaybackEvent::Failed(message));
    }

    /// Whether the thread already ended the playback with an event.
    pub(super) fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::Acquire)
    }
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
    /// Where a seek asked for while `probing` will start: the position
    /// reported until the source is open.
    pub(super) resume_nanos: AtomicU64,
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
        self.position_nanos.store(0, Ordering::Release);
        self.resume_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    pub(super) fn reset_for_stop(&self) {
        self.probing.store(false, Ordering::Release);
        self.preopen_waiting.store(false, Ordering::Release);
        self.position_nanos.store(0, Ordering::Release);
        self.resume_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    /// The source is open, or never will be: a position asked for meanwhile
    /// stands until the decoder has moved there (or for good, when it
    /// cannot be opened, so the resume point is not lost).
    pub(super) fn finish_probing(&self) {
        let resume = self.resume_nanos.swap(0, Ordering::AcqRel);
        if resume > 0 {
            self.position_nanos.store(resume, Ordering::Release);
        }
        self.probing.store(false, Ordering::Release);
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
    pub(super) events: EventSink,
    #[cfg(feature = "visualizer")]
    pub(super) pcm_buffer: Arc<Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>,
}

impl ThreadContext {
    /// Record that this thread is stopping because something failed (see
    /// [`PlaybackEvent::Failed`]). Ignored once the thread was told to stop.
    pub(super) fn report_failure(&self, message: impl Into<String>) {
        self.status.finish_probing();
        self.events.failed(message.into());
    }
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

pub(super) fn secs_to_nanos(secs: Option<f64>) -> u64 {
    secs.map(|s| (s.max(0.0) * 1_000_000_000.0) as u64)
        .unwrap_or(0)
}
