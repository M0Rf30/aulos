// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The playback-thread engine: decode → gain → EQ → output (volume in the device callback).
//!
//! One dedicated [`std::thread`] per [`PlaybackEngine::play`] call owns the
//! decoder(s) and drives decode → gain → EQ → output for the
//! entire remaining lifetime of the queue — surviving gapless/crossfade
//! transitions via look-ahead, only respawning on an explicit new `play()`,
//! manual skip, or `stop()`. Playback state (playing/paused) is shared via
//! an `Arc<AtomicU8>` so the hot loop never takes a lock to check pause
//! state.
//!
//! The hot loop has the shape of rmpd's player engine, with one deliberate
//! simplification: rmpd's decode thread → `MultiOutput` worker →
//! `CpalOutput`-internal-channel double hop collapses to a single hop here,
//! since aulos only ever has one output.
//! The decode thread applies ReplayGain and [`EqFilter`] directly, then
//! hands samples straight to [`CpalOutput::write`] /
//! [`DopOutput::write`] — no `MultiOutput`-equivalent fan-out type exists.
//! The software volume is applied in [`CpalOutput`]'s device callback, next to
//! the fade ramp, so it is audible at once rather than a buffer depth later.
//! With the `visualizer` feature, [`CpalOutput`]'s cpal device callback
//! (in `output.rs`, downstream of the ~500ms-deep buffered `sync_channel`
//! `CpalOutput::write` sends into) additionally taps the exact samples it
//! just handed to the device — deliberately *not* on this decode thread,
//! which would otherwise let the visualizer see/react to audio up to that
//! whole buffer depth before it's actually heard.
//!
//! The whole module is deliberately synchronous — no `tokio`/`async`
//! anywhere — since [`crate::player::backend::PlaybackBackend`] is a fully
//! synchronous trait.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{self};
use std::thread;
use std::time::Duration;
use web_time::Instant;

use parking_lot::Mutex;

use playcore::decoder::{DecoderOptions, SymphoniaDecoder};
use playcore::fade::FadeControl;

use super::context::*;
use super::lookahead::*;
use super::source::*;
use super::thread::*;
use crate::player::backend::{PlaybackEvent, PlayerError};
use crate::player::eq_source::SharedCoeffs;
#[cfg(feature = "visualizer")]
use crate::player::pcm::PcmBuffer;

/// Playback engine: owns the dedicated decode/output thread and the shared
/// state the controlling side (`LocalBackend`) reads/writes without ever
/// blocking the hot loop.
pub struct PlaybackEngine {
    pub(super) run_state: Arc<AtomicU8>,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub(super) thread: Option<thread::JoinHandle<()>>,
    pub(super) command_tx: Option<mpsc::Sender<EngineCommand>>,
    pub(super) volume: Arc<AtomicU8>,
    pub(super) eq_coeffs: SharedCoeffs,
    pub(super) eq_bypass: Arc<AtomicBool>,
    pub(super) crossfade_bits: Arc<AtomicU32>,
    /// Whether decoders trim encoder delay/padding (the user's gapless
    /// setting); read when a decoder is opened.
    pub(super) gapless: Arc<AtomicBool>,
    pub(super) next_track: Arc<Mutex<Option<PendingTrack>>>,
    pub(super) status: Arc<SharedStatus>,
    pub(super) fade: Arc<FadeControl>,
    pub(super) graceful_stop: Arc<AtomicBool>,
    /// Threads told to stop (some fading out) that may still be running;
    /// joined by the next playback thread (or, bounded, on drop) so
    /// `stop()`/`play()` never block the UI thread for the duration of a
    /// fade or a stalled network read.
    pub(super) retiring: Vec<thread::JoinHandle<()>>,
    /// Where playback threads report ([`PlaybackEvent`]); the receiving end
    /// sits behind a lock only so the engine stays `Sync`.
    pub(super) events_tx: mpsc::Sender<TaggedEvent>,
    pub(super) events_rx: Mutex<mpsc::Receiver<TaggedEvent>>,
    /// Counts the `play()`/`stop()` calls: events of an older generation
    /// come from a thread that has since been replaced and are dropped.
    pub(super) generation: u64,
    /// Whether the current thread already ended the playback with an event.
    pub(super) terminal: Arc<AtomicBool>,
    #[cfg(feature = "visualizer")]
    pub(super) pcm_buffer: Arc<Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>,
}

impl PlaybackEngine {
    /// Create a new, idle engine. The output device is opened lazily by the
    /// first `play()` call (sized to that track's format), not here.
    ///
    /// `eq_coeffs`/`eq_bypass` should be the same `Arc`s backing the
    /// caller's [`crate::player::eq_source::EqController`] — the engine
    /// builds a fresh [`EqFilter`] from them for each open output so UI-side
    /// EQ adjustments apply live, exactly as before.
    pub fn new(eq_coeffs: SharedCoeffs, eq_bypass: Arc<AtomicBool>) -> Self {
        let (events_tx, events_rx) = mpsc::channel();
        Self {
            run_state: Arc::new(AtomicU8::new(RUN_STOPPED)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            thread: None,
            command_tx: None,
            volume: Arc::new(AtomicU8::new(100)),
            eq_coeffs,
            eq_bypass,
            crossfade_bits: Arc::new(AtomicU32::new(0f32.to_bits())),
            gapless: Arc::new(AtomicBool::new(true)),
            next_track: Arc::new(Mutex::new(None)),
            status: Arc::new(SharedStatus::default()),
            fade: FadeControl::new(),
            graceful_stop: Arc::new(AtomicBool::new(false)),
            retiring: Vec::new(),
            events_tx,
            events_rx: Mutex::new(events_rx),
            generation: 0,
            terminal: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "visualizer")]
            pcm_buffer: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn context(&self) -> ThreadContext {
        ThreadContext {
            run_state: self.run_state.clone(),
            stop_flag: self.stop_flag.clone(),
            volume: self.volume.clone(),
            eq_coeffs: self.eq_coeffs.clone(),
            eq_bypass: self.eq_bypass.clone(),
            crossfade_bits: self.crossfade_bits.clone(),
            gapless: self.gapless.clone(),
            next_track: self.next_track.clone(),
            status: self.status.clone(),
            fade: self.fade.clone(),
            graceful_stop: self.graceful_stop.clone(),
            events: EventSink::new(
                self.events_tx.clone(),
                self.generation,
                self.stop_flag.clone(),
                self.terminal.clone(),
            ),
            #[cfg(feature = "visualizer")]
            pcm_buffer: self.pcm_buffer.clone(),
        }
    }

    /// Whether a fade-out is worth doing right now: fades are enabled and
    /// audio is audibly running (not paused/stopped/still opening).
    fn can_fade_out(&self) -> bool {
        self.fade.enabled()
            && self.run_state.load(Ordering::Acquire) == RUN_PLAYING
            && !self.status.probing.load(Ordering::Acquire)
            && self.thread.as_ref().is_some_and(|h| !h.is_finished())
    }

    /// Tell the current thread to stop (with a fade-out when `graceful`)
    /// WITHOUT waiting for it: it may be blocked on a stalled HTTP connect
    /// or read for tens of seconds, and the callers run on the UI thread.
    /// Returns every handle the caller is now responsible for joining
    /// (this thread plus earlier retirees that are still running); the next
    /// playback thread joins them before it opens its output, and
    /// [`Drop`] joins them with a bound.
    /// Leaves `run_state`/`status` untouched: callers decide what those
    /// become (a fresh `play()` vs. a real `stop()`).
    pub(super) fn retire(&mut self, graceful: bool) -> Vec<thread::JoinHandle<()>> {
        if graceful {
            self.graceful_stop.store(true, Ordering::Release);
        }
        self.stop_flag.store(true, Ordering::Release);
        self.command_tx = None;
        let mut handles = std::mem::take(&mut self.retiring);
        handles.extend(self.thread.take());
        // A thread that already ended needs no join.
        handles.retain(|handle| !handle.is_finished());
        handles
    }

    /// Start playing `source` on a fresh dedicated playback thread,
    /// replacing any previously running one. `replay_gain_db` is a
    /// precomputed dB adjustment, converted to a linear multiplier once
    /// here.
    ///
    /// The old thread is never joined here: with fades enabled and audio
    /// running it fades out on its own, otherwise it is just told to stop,
    /// and the new thread waits for it before opening its output. A manual
    /// skip is thus "fade out, then fade in" without blocking the caller,
    /// and a source stuck connecting cannot freeze the UI.
    pub fn play(&mut self, source: PlaySource, replay_gain_db: Option<f32>) -> Result<()> {
        let prev = self.retire(self.can_fade_out());
        // Each thread owns its own stop flags: the retired one keeps
        // seeing `true` while the new one starts from `false`.
        self.stop_flag = Arc::new(AtomicBool::new(false));
        self.graceful_stop = Arc::new(AtomicBool::new(false));
        self.terminal = Arc::new(AtomicBool::new(false));
        self.generation += 1;

        *self.next_track.lock() = None;
        self.status.reset_for_play();

        // Local files: open (a fast header probe) synchronously so a bad or
        // missing file surfaces immediately through this `Result`, matching
        // the previous backend's behaviour exactly. HTTP streams and live
        // radio streams: the connect + probe is genuinely slow (a real
        // network round trip), so it happens on the dedicated playback
        // thread instead — see `PlaySource::open_decoder` / `ThreadStart::Pending`.
        let start = match source {
            PlaySource::LocalFile(path) => {
                match SymphoniaDecoder::open(
                    &path,
                    DecoderOptions {
                        gapless: self.gapless.load(Ordering::Acquire),
                    },
                ) {
                    Ok(decoder) => {
                        self.status
                            .duration_nanos
                            .store(secs_to_nanos(decoder.duration()), Ordering::Release);
                        ThreadStart::Ready(decoder)
                    }
                    Err(e) => {
                        // Keep tracking the threads that are still fading out.
                        self.retiring = prev;
                        // Undo `reset_for_play`: no playback thread exists for
                        // this call, so `probing` would otherwise stay `true`
                        // forever (position pinned to zero, `is_finished` false).
                        self.run_state.store(RUN_STOPPED, Ordering::Release);
                        self.status.reset_for_stop();
                        return Err(e.into());
                    }
                }
            }
            pending_source => ThreadStart::Pending(pending_source),
        };

        let (tx, rx) = mpsc::channel();
        self.command_tx = Some(tx);
        let ctx = self.context();
        self.fade.request_fade_in();

        // Named explicitly: an unnamed thread inherits the comm name of
        // whichever thread called `play`, which makes thread listings ambiguous.
        let spawned = thread::Builder::new()
            .name("aulos-playback".into())
            .spawn(move || {
                playback_thread_main(start, replay_gain_db, rx, ctx, prev);
            });
        self.thread = Some(match spawned {
            Ok(handle) => handle,
            Err(e) => {
                // The retiring threads were already signalled to exit; undo
                // `reset_for_play` as in the decoder-open failure above.
                self.run_state.store(RUN_STOPPED, Ordering::Release);
                self.status.reset_for_stop();
                return Err(PlayerError(format!(
                    "cannot spawn the playback thread: {e}"
                )));
            }
        });
        self.run_state.store(RUN_PLAYING, Ordering::Release);
        Ok(())
    }

    /// Pause playback (hot loop polls `run_state` and pauses the hardware
    /// stream within one decode chunk).
    pub fn pause(&self) {
        self.run_state.store(RUN_PAUSED, Ordering::Release);
    }

    /// Resume playback after a pause.
    pub fn resume(&self) {
        self.run_state.store(RUN_PLAYING, Ordering::Release);
    }

    /// Stop playback entirely. The thread exits in the background (after a
    /// fade-out when fades are enabled and audio is running) and is joined
    /// later; the caller is never blocked, not for the fade and not for a
    /// source that is stalled.
    pub fn stop(&mut self) {
        self.retiring = self.retire(self.can_fade_out());
        // Whatever the retired thread still reports is no longer news.
        self.generation += 1;
        self.run_state.store(RUN_STOPPED, Ordering::Release);
        *self.next_track.lock() = None;
        self.status.reset_for_stop();
    }

    /// Seek to `position` in the current track. Fire-and-forget: the
    /// playback thread applies it within one decode chunk, mirroring rmpd's
    /// non-blocking `PlaybackCommand::Seek`.
    pub fn seek(&self, position: Duration) -> Result<()> {
        let Some(tx) = &self.command_tx else {
            return Err(PlayerError("no active playback".to_owned()));
        };
        tx.send(EngineCommand::Seek(position))
            .map_err(|_| PlayerError("playback thread is not running".to_owned()))?;
        if self.status.probing.load(Ordering::Acquire) {
            let nanos = u64::try_from(position.as_nanos()).unwrap_or(u64::MAX);
            self.status.resume_nanos.store(nanos, Ordering::Release);
        }
        Ok(())
    }

    /// Set the software volume, `0.0..=1.0`, converted to the live
    /// `0..=100` scale the device callback reads.
    pub fn set_volume(&self, volume: f32) {
        let scaled = (volume.clamp(0.0, 1.0) * 100.0).round() as u8;
        self.volume.store(scaled.min(100), Ordering::Release);
    }

    /// Set the crossfade duration in seconds (`0.0` = disabled/gapless-only).
    pub fn set_crossfade(&self, seconds: f32) {
        self.crossfade_bits
            .store(seconds.max(0.0).to_bits(), Ordering::Release);
    }

    /// Turn decoder-side gapless trimming on or off. Applies to decoders opened
    /// afterwards (the next `play()` / look-ahead), not the one playing now.
    pub fn set_gapless(&self, on: bool) {
        self.gapless.store(on, Ordering::Release);
    }

    /// Set the fade in/out duration in seconds (`0.0` = fades disabled).
    pub fn set_fade_secs(&self, seconds: f32) {
        self.fade.set_secs(seconds);
    }

    /// Pre-queue `source` for a gapless (claimed at end-of-stream) or
    /// crossfade (claimed early, once the current track nears its end)
    /// transition. Mirrors rmpd's `next_song` look-ahead slot; which
    /// mechanism actually fires is decided by the playback thread based on
    /// the current crossfade setting, not by the caller.
    ///
    /// `token` is the caller's name for this track: the thread echoes it in
    /// [`PlaybackEvent::Advanced`] when it moves on to it, so a boundary the
    /// caller has since stopped expecting (it queued another track, or
    /// cleared the slot) is told apart from the one it is waiting for.
    pub fn queue_next(&self, source: PlaySource, replay_gain_db: Option<f32>, token: u64) {
        let retry = source.reopenable();
        let source = PendingSource::Lazy(source);
        let mut slot = self.next_track.lock();
        // A network source is opened ahead of the boundary by the playback
        // thread (see [`start_pending_open`]), not at once: the connection
        // would idle for the rest of the current track, and a server or
        // proxy may drop it by then.
        self.status
            .preopen_waiting
            .store(source.is_remote(), Ordering::Release);
        *slot = Some(PendingTrack {
            source,
            replay_gain_db,
            token,
            retry,
        });
    }

    /// Clear the look-ahead slot without affecting current playback.
    /// Call whenever the caller's prediction of "what comes next" changes
    /// (queue edit, shuffle/repeat toggle, jump) so the playback thread
    /// doesn't gapless/crossfade into a track that's no longer next.
    pub fn clear_next(&self) {
        let mut slot = self.next_track.lock();
        self.status.preopen_waiting.store(false, Ordering::Release);
        *slot = None;
    }

    /// Current playback position within the current track. While the
    /// playback thread is still opening/probing the source, where it will
    /// start: the target of a [`Self::seek`] made meanwhile, else zero.
    pub fn position(&self) -> Duration {
        let nanos = if self.status.probing.load(Ordering::Acquire) {
            &self.status.resume_nanos
        } else {
            &self.status.position_nanos
        };
        Duration::from_nanos(nanos.load(Ordering::Acquire))
    }

    /// Duration of the current track. Zero while unknown (still probing, or
    /// a stream with no reported length, e.g. internet radio).
    pub fn duration(&self) -> Duration {
        Duration::from_nanos(self.status.duration_nanos.load(Ordering::Acquire))
    }

    /// The next thing the playback thread reported, oldest first: a move
    /// on to a queued track, the end of the queue, or a failure (an output
    /// that was lost, a stream cut off, a file that cannot be decoded).
    /// A failure is not an end: the queue did not run out, and advancing
    /// would only hit the same fault on every track, so the caller reports
    /// the message and stops the engine. Events of a thread replaced by
    /// `play()`/`stop()` since are dropped.
    pub fn poll_event(&self) -> Option<PlaybackEvent> {
        let rx = self.events_rx.lock();
        while let Ok((generation, event)) = rx.try_recv() {
            if generation == self.generation {
                return Some(event);
            }
        }
        None
    }

    /// Set (or clear) the shared PCM buffer the visualizer reads from.
    #[cfg(feature = "visualizer")]
    pub fn set_pcm_buffer(&self, buffer: Option<Arc<std::sync::Mutex<PcmBuffer>>>) {
        *self.pcm_buffer.lock() = buffer;
    }
}

/// How long [`PlaybackEngine`]'s drop waits for playback threads to wind
/// down. A thread stuck in a network read is left to the process exit.
const DROP_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Join the threads that end within `timeout` (in total); detach the rest.
pub(super) fn join_bounded(handles: Vec<thread::JoinHandle<()>>, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    for handle in handles {
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if handle.is_finished() {
            let _ = handle.join();
        }
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        let handles = self.retire(false);
        join_bounded(handles, DROP_JOIN_TIMEOUT);
    }
}
