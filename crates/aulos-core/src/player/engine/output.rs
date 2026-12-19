// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! cpal-backed PCM audio output.
//!
//! Builds one of three near-identical `cpal::Stream` variants (F32/I16/I32)
//! fed by a [`SampleBuffer`] pull adapter; `write` resamples to the device's
//! negotiated rate when required and blocks on a bounded channel send, which
//! is the actual backpressure primitive pacing the decode thread to
//! real-time. The small `AudioOutput`/`PauseState` seam lives in this file
//! too since `engine/mod.rs` doesn't declare a separate module for it.
//!
//! With the `visualizer` feature, each of the three callback closures also
//! taps the exact samples it just handed to the device this period into
//! [`crate::player::pcm::PcmBuffer`] (see
//! [`CpalOutput::set_viz_tap`]/`tap_viz`) — deliberately *here*, in the
//! realtime device callback, rather than on the decode thread that fills
//! the ~500ms-deep `sync_channel` above: tapping on the decode side would
//! let the visualizer see (and react to) audio up to that whole buffer
//! depth before it's actually heard.

use crate::channel_mix::Mixer;
use crate::player::backend::PlayerError;
use crate::player::engine::cpal_utils::CpalDeviceConfig;
use crate::player::engine::sample_buffer::{ChunkPool, OutputClock, SampleBuffer, recycle_channel};
#[cfg(feature = "visualizer")]
use crate::player::pcm::PcmBuffer;
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use playcore::convert as conversion;
use playcore::fade::{FadeControl, FadeRamp};
use playcore::resample::{ResamplerQuality, StreamResampler};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::time::Duration;

/// Record the device's playback delay the callback was told about.
fn note_latency(clock: &OutputClock, info: &cpal::OutputCallbackInfo) {
    let timestamp = info.timestamp();
    clock.set_latency(timestamp.playback.duration_since(timestamp.callback));
}

pub type Result<T, E = PlayerError> = std::result::Result<T, E>;

/// What the user is told when the output device disappears or is
/// invalidated under a running stream (unplugged, reconfigured, server gone).
pub(crate) const DEVICE_LOST_MESSAGE: &str = "The audio output device was lost or changed";

/// What the user is told when the device stops taking samples while the
/// stream reports no error.
pub(crate) const DEVICE_STALLED_MESSAGE: &str = "Audio device stopped consuming samples";

/// Whether a cpal stream error means the stream can no longer deliver audio.
/// A reroute to another default device keeps the stream alive, and a
/// buffer xrun or a refused real-time priority only glitch it; anything
/// else (device gone, stream invalidated, backend failure) is permanent.
pub(crate) fn is_fatal_stream_error(kind: cpal::ErrorKind) -> bool {
    !matches!(
        kind,
        cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied
    )
}

/// Collapses a stream's repeated identical errors into one log line.
///
/// cpal's ALSA worker calls the error callback on every pass of its poll
/// loop and only leaves that loop for `DeviceNotAvailable`; a PCM that
/// keeps failing the same way (the PipeWire/Pulse ALSA plugin answering
/// `snd_pcm_avail_delay` with `EIO` once its stream died) therefore reports
/// the same error dozens of times per millisecond until the stream is
/// dropped. The first occurrence is logged; repeats are only counted and
/// summed up in one line when a different error arrives or the stream (and
/// with it this callback) is dropped.
struct ErrorThrottle {
    label: &'static str,
    last: Option<cpal::Error>,
    repeats: u64,
}

impl ErrorThrottle {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            last: None,
            repeats: 0,
        }
    }

    /// Account for `error`; `true` when it is new (not a repeat of the
    /// previous error) and should be logged. Repeats are compared in place:
    /// this runs on the audio worker, dozens of times per millisecond while
    /// a stream is failing, so it formats and allocates nothing for them.
    fn record(&mut self, error: &cpal::Error) -> bool {
        if self.last.as_ref() == Some(error) {
            self.repeats += 1;
            return false;
        }
        self.flush();
        self.last = Some(error.clone());
        true
    }

    fn flush(&mut self) {
        if self.repeats > 0 {
            tracing::warn!(
                "{} error repeated {} more times (suppressed)",
                self.label,
                self.repeats
            );
            self.repeats = 0;
        }
    }
}

impl Drop for ErrorThrottle {
    fn drop(&mut self) {
        self.flush();
    }
}

/// The cpal stream error callback shared by the PCM and DoP outputs: logs
/// (each distinct error once, see [`ErrorThrottle`]), and on a fatal error
/// raises `failed` for the playback thread to see (instead of it noticing
/// seconds later through a stalled write).
pub(crate) fn stream_error_callback(
    label: &'static str,
    failed: Arc<AtomicBool>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    let mut throttle = ErrorThrottle::new(label);
    move |err| {
        if throttle.record(&err) {
            tracing::error!("{label} error: {err}");
        }
        if is_fatal_stream_error(err.kind()) {
            failed.store(true, Ordering::Release);
        }
    }
}

/// The engine's shared visualizer tap slot (`ThreadContext::pcm_buffer`):
/// the outer lock is shared with the controlling side, and the inner
/// `Option` is flipped on visualizer activate/deactivate.
#[cfg(feature = "visualizer")]
pub type VizTapSlot = Arc<parking_lot::Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>;

/// Minimal decoded-stream format descriptor: sample rate, channel count, and
/// bit depth. Self-contained here (no dependency on `decoder.rs`, which is a
/// sibling module ported separately); the later wiring phase reconciles this
/// with whatever shape `decoder.rs` exposes (same fields).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u8,
    pub bits_per_sample: u32,
}

/// Tracks pause state for output backends with simple flag-based pausing.
///
/// Backends that need hardware-level pause (e.g. cpal stream control) should
/// override the trait methods instead of relying on these defaults.
#[derive(Debug, Default)]
pub struct PauseState {
    paused: bool,
}

impl PauseState {
    pub fn new() -> Self {
        Self { paused: false }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

/// An audio output backend.
///
/// All methods are called from a blocking (non-async) thread.
pub trait AudioOutput: Send {
    /// Open the output device / file / pipe and prepare for playback.
    fn start(&mut self) -> Result<()>;

    /// Write interleaved f32 PCM samples (range −1.0 … +1.0).
    fn write(&mut self, samples: &[f32]) -> Result<()>;

    /// Stop playback and close the underlying resource.
    fn stop(&mut self) -> Result<()>;

    /// Access the embedded [`PauseState`]. Required for default
    /// `pause` / `resume` / `is_paused` implementations.
    fn pause_state(&self) -> &PauseState;

    /// Mutable access to the embedded [`PauseState`].
    fn pause_state_mut(&mut self) -> &mut PauseState;

    /// Pause: stop consuming samples (silence / no-op writes).
    fn pause(&mut self) -> Result<()> {
        self.pause_state_mut().set_paused(true);
        Ok(())
    }

    /// Resume after a pause.
    fn resume(&mut self) -> Result<()> {
        self.pause_state_mut().set_paused(false);
        Ok(())
    }

    /// Whether the output is currently paused.
    fn is_paused(&self) -> bool {
        self.pause_state().is_paused()
    }
}

/// The linear gain of a `0..=100` software volume.
fn volume_scale(volume: u8) -> f32 {
    f32::from(volume.min(100)) / 100.0
}

/// The gain the device callback applies this period: the live volume, or
/// unity with none wired. Realtime-safe: one atomic load.
#[inline]
fn callback_volume(volume: &Option<Arc<AtomicU8>>) -> f32 {
    volume
        .as_ref()
        .map_or(1.0, |v| volume_scale(v.load(Ordering::Acquire)))
}

/// Samples of the on-stack scratch the I16/I32 callbacks convert through
/// before tapping the visualizer.
#[cfg(feature = "visualizer")]
const VIZ_SCRATCH: usize = 1024;

/// How many samples one scratch round covers: as many whole frames of
/// `channels` as fit in [`VIZ_SCRATCH`] (at least one frame).
#[cfg(feature = "visualizer")]
fn viz_chunk_len(channels: usize) -> usize {
    let channels = channels.clamp(1, VIZ_SCRATCH);
    VIZ_SCRATCH / channels * channels
}

/// How long [`CpalOutput::write`] waits for room in the sample channel
/// before declaring the device stalled.
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Poll interval while waiting on the sample channel.
const POLL_INTERVAL: Duration = Duration::from_millis(2);

/// Wait until everything queued on `sender`'s channel has been taken by the
/// device callback, within `timeout`. Returns `true` when drained, `false`
/// on timeout, disconnect or when `stop` was raised.
///
/// The sender cannot observe the receiver's backlog, so this queues `tail`
/// (if any) and then `depth` empty chunks: the channel holds at most `depth`
/// chunks, so once the last empty one is accepted every chunk queued before
/// it has been consumed. An empty chunk plays back as a single silent
/// sample, which is harmless at a stream end.
pub(crate) fn drain_channel<T>(
    sender: &SyncSender<Vec<T>>,
    tail: Option<Vec<T>>,
    depth: usize,
    timeout: Duration,
    stop: Option<&AtomicBool>,
) -> bool {
    let deadline = web_time::Instant::now() + timeout;
    let chunks = tail
        .into_iter()
        .chain(std::iter::repeat_with(Vec::new).take(depth));
    for mut chunk in chunks {
        loop {
            match sender.try_send(chunk) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return false,
                Err(TrySendError::Full(back)) => {
                    if stop.is_some_and(|flag| flag.load(Ordering::Acquire))
                        || web_time::Instant::now() >= deadline
                    {
                        return false;
                    }
                    chunk = back;
                    std::thread::sleep(POLL_INTERVAL);
                }
            }
        }
    }
    true
}

/// Sleep for `duration` in short steps, returning early once `stop` is raised.
pub(crate) fn sleep_unless_stopped(duration: Duration, stop: Option<&AtomicBool>) {
    let deadline = web_time::Instant::now() + duration;
    while web_time::Instant::now() < deadline
        && !stop.is_some_and(|flag| flag.load(Ordering::Acquire))
    {
        std::thread::sleep(POLL_INTERVAL);
    }
}

pub struct CpalOutput {
    device: Device,
    stream: Option<Stream>,
    sample_sender: Option<SyncSender<Vec<f32>>>,
    config: StreamConfig,
    pause_state: PauseState,
    resampler: Option<StreamResampler>,
    /// Output buffer time in milliseconds; sizes the sync-channel depth.
    buffer_time_ms: u32,
    /// Depth of the live sample channel (set by [`Self::start`]); [`Self::stop`]
    /// needs it to wait for the channel to drain.
    channel_depth: usize,
    /// Length (samples, device rate) of the last chunk sent: the device
    /// callback may still be playing it when the channel reads as empty.
    last_chunk_len: usize,
    /// The engine's stop flag (see [`Self::set_stop_flag`]): aborts the
    /// blocking waits in [`Self::write`] and [`Self::stop`].
    stop_flag: Option<Arc<AtomicBool>>,
    /// Raised by the cpal error callback on a fatal stream error (device
    /// unplugged or invalidated); see [`Self::device_failed`].
    device_failed: Arc<AtomicBool>,
    /// Visualizer tap slot, wired via [`Self::set_viz_tap`] before
    /// [`Self::start`]. Doubly-`Option`-wrapped: the outer `Arc<Mutex<_>>`
    /// is `ThreadContext::pcm_buffer` itself, shared with the controlling
    /// side, so UI-side visualizer activate/deactivate (flipping the
    /// *inner* `Option`) takes effect on the very next cpal callback with
    /// no stream rebuild. `None` for a `CpalOutput` that never opts in
    /// (visualizer feature/tap not wired, or DoP/test callers).
    #[cfg(feature = "visualizer")]
    viz_tap: Option<VizTapSlot>,
    /// Fade ramp control shared with the engine (see [`Self::set_fade`]).
    fade: Option<Arc<FadeControl>>,
    /// Seek generation shared with the callback (see [`Self::flush`]).
    flush_gen: Arc<AtomicU64>,
    /// Software volume (`0..=100`) shared with the engine (see
    /// [`Self::set_volume`]).
    volume: Option<Arc<AtomicU8>>,
    /// Chunks the device callback has played, for [`Self::write`] to refill
    /// (set by [`Self::start`]).
    chunk_pool: Option<ChunkPool<f32>>,
    /// Folds the source's channels into the device's when the device cannot
    /// take them as they are (see [`Self::write`]).
    mixer: Option<Mixer>,
    /// Scratch for the mixer's output.
    mix_buf: Vec<f32>,
    /// What the device callback has played, for [`Self::delay`].
    clock: Arc<OutputClock>,
    /// Samples (device rate and channels) sent to the device so far, minus
    /// those flushed away: with the clock's count, how much is still queued.
    written: u64,
}

impl CpalOutput {
    pub fn new(
        format: AudioFormat,
        quality: ResamplerQuality,
        buffer_time_ms: u32,
    ) -> Result<Self> {
        Self::build(format, quality, buffer_time_ms, format.sample_rate)
    }

    /// Open the cpal stream at `target_device_rate` instead of
    /// `format.sample_rate`. The built-in resampler bridges the gap when they
    /// differ. Used by the DSD-to-PCM path to drive cpal at the device's native
    /// rate (e.g. 48000 Hz) rather than an advertised-but-resampled rate
    /// (e.g. 88200 Hz on a PipeWire 48 kHz graph), which prevents buffer
    /// underruns and keeps DSD ultrasonic shaped noise out of the audible band.
    pub fn with_target_rate(
        format: AudioFormat,
        quality: ResamplerQuality,
        buffer_time_ms: u32,
        target_device_rate: u32,
    ) -> Result<Self> {
        Self::build(format, quality, buffer_time_ms, target_device_rate)
    }

    fn build(
        format: AudioFormat,
        quality: ResamplerQuality,
        buffer_time_ms: u32,
        requested_device_rate: u32,
    ) -> Result<Self> {
        let device_config = CpalDeviceConfig::new(requested_device_rate, format.channels as u16)?;
        let device_channels = device_config.config.channels;
        let mixer = Mixer::new(format.channels as u16, device_channels);
        if mixer.is_some() {
            tracing::info!(
                "output device takes {device_channels} channels; mixing the source's {}",
                format.channels
            );
        }

        // If the device could not take the requested rate, CpalDeviceConfig
        // selected a supported one; resample to bridge the difference so the
        // file plays regardless of hardware constraints.
        let device_rate = device_config.config.sample_rate;
        let resampler = if device_rate != format.sample_rate {
            tracing::info!(
                "output device does not support {} Hz; resampling to {} Hz ({:?})",
                format.sample_rate,
                device_rate,
                quality
            );
            let rs = StreamResampler::new(
                format.sample_rate,
                device_rate,
                usize::from(device_channels),
                quality,
            );
            if rs.is_none() {
                tracing::error!(
                    "failed to build resampler {} -> {} Hz; audio may play at the wrong speed",
                    format.sample_rate,
                    device_rate
                );
            }
            rs
        } else {
            None
        };

        Ok(Self {
            device: device_config.device,
            stream: None,
            sample_sender: None,
            config: device_config.config,
            pause_state: PauseState::new(),
            resampler,
            buffer_time_ms,
            channel_depth: 0,
            last_chunk_len: 0,
            stop_flag: None,
            device_failed: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "visualizer")]
            viz_tap: None,
            fade: None,
            flush_gen: Arc::new(AtomicU64::new(0)),
            volume: None,
            chunk_pool: None,
            mixer,
            mix_buf: Vec::new(),
            clock: Arc::new(OutputClock::default()),
            written: 0,
        })
    }

    /// Whether the device reported a fatal stream error. Sticky for this
    /// output's lifetime: the playback thread polls it so a lost device
    /// ends playback at once, not after a stalled write times out.
    pub fn device_failed(&self) -> bool {
        self.device_failed.load(Ordering::Acquire)
    }

    /// Wire the shared visualizer tap slot (`ThreadContext::pcm_buffer`).
    /// Must be called before [`Self::start`]: the cpal callback closures
    /// capture a clone of this at stream-build time, so a call after
    /// `start()` has no effect on the already-built stream. Cloning only
    /// the outer `Arc` is enough — the render side flips the *inner*
    /// `Option` on visualizer activate/deactivate, which the callback
    /// observes on its very next invocation.
    #[cfg(feature = "visualizer")]
    pub fn set_viz_tap(&mut self, tap: VizTapSlot) {
        self.viz_tap = Some(tap);
    }

    /// Wire the shared fade control. Must be called before [`Self::start`]
    /// (the callback closures capture it at stream-build time). The ramp
    /// runs in the realtime device callback so a fade is audible
    /// immediately instead of ~500 ms later (the depth of the sample
    /// channel between the decode thread and the device).
    pub fn set_fade(&mut self, fade: Arc<FadeControl>) {
        self.fade = Some(fade);
    }

    /// Wire the software volume (`0..=100`). Must be called before
    /// [`Self::start`]. It is applied in the realtime device callback, next
    /// to the fade ramp, so a volume change is audible at once instead of
    /// ~500 ms later (the depth of the sample channel); the callback only
    /// loads the atomic.
    pub fn set_volume(&mut self, volume: Arc<AtomicU8>) {
        self.volume = Some(volume);
    }

    /// Wire the engine's stop flag. While it is set, [`Self::write`] stops
    /// waiting for channel space and [`Self::stop`] skips draining the
    /// buffered tail (the stream is being torn down on purpose).
    pub fn set_stop_flag(&mut self, stop_flag: Arc<AtomicBool>) {
        self.stop_flag = Some(stop_flag);
    }

    fn stop_requested(&self) -> bool {
        self.stop_flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
    }

    /// Build the per-stream fade ramp for the callback closures. With no
    /// control wired this is a unity-gain no-op ramp.
    fn new_fade_ramp(&self) -> FadeRamp {
        let control = self.fade.clone().unwrap_or_default();
        FadeRamp::new(
            control,
            self.config.sample_rate,
            self.config.channels as usize,
        )
    }

    /// Whether the default output device natively supports `rate`. Lets callers
    /// prefer a bit-exact rate before falling back to resampling.
    pub fn supports_rate(rate: u32) -> bool {
        CpalDeviceConfig::default_device_supports_rate(rate)
    }

    /// The default output device's preferred sample rate (Hz), if known.
    pub fn default_output_rate() -> Option<u32> {
        CpalDeviceConfig::default_output_rate()
    }

    /// Feed `channels`-interleaved samples that were just handed to the
    /// device this callback period into the visualizer's ring buffer, if a
    /// tap is wired and both locks are free.
    ///
    /// This runs on the realtime cpal callback thread, which must never
    /// block or allocate in steady state: both locks are `try_lock`, so a
    /// render thread that's mid-read just costs this period's
    /// contribution rather than stalling the audio device, and callers
    /// pass in the exact slice/scratch buffer they already have — no
    /// allocation happens here.
    #[cfg(feature = "visualizer")]
    #[inline]
    fn tap_viz(tap: &Option<VizTapSlot>, samples: &[f32], channels: usize) {
        if let Some(slot) = tap
            && let Some(inner) = slot.try_lock()
            && let Some(buf) = inner.as_ref()
            && let Ok(mut pcm) = buf.try_lock()
        {
            pcm.write_interleaved(samples, channels);
        }
    }

    pub fn start(&mut self) -> Result<()> {
        if self.stream.is_some() {
            return Ok(());
        }

        let mut device_config = CpalDeviceConfig {
            device: self.device.clone(),
            config: self.config,
            sample_format: SampleFormat::F32,
        };
        let sample_format = device_config.find_pcm_format()?;

        // Compute channel depth from buffer_time_ms. Each chunk sent over the
        // channel holds ~4096 samples across all channels (the engine's decode
        // loop writes BUFFER_SIZE = 4096 samples per iteration). We divide the
        // desired buffer by the chunk size and clamp to a minimum of 4 so the
        // device callback never starves on a cold start.
        const SAMPLES_PER_CHUNK: u64 = 4096;
        let channel_depth = if self.buffer_time_ms == 0 {
            32 // safe default if somehow zero
        } else {
            let samples_needed = (self.buffer_time_ms as u64
                * self.config.sample_rate as u64
                * self.config.channels as u64)
                / 1000;
            samples_needed.div_ceil(SAMPLES_PER_CHUNK).max(4) as usize
        };
        let (tx, rx) = sync_channel::<Vec<f32>>(channel_depth);
        // Chunks in flight: the channel's, the callback's, and the one
        // `write` is about to send.
        let (recycle_tx, chunk_pool) = recycle_channel::<f32>(channel_depth + 2);

        let stream = match sample_format {
            SampleFormat::F32 => {
                let mut buf = SampleBuffer::new(rx)
                    .with_recycle(recycle_tx.clone())
                    .with_flush(self.flush_gen.clone())
                    .with_clock(self.clock.clone());
                let clock = self.clock.clone();
                let mut ramp = self.new_fade_ramp();
                let volume = self.volume.clone();
                #[cfg(feature = "visualizer")]
                let viz_tap = self.viz_tap.clone();
                #[cfg(feature = "visualizer")]
                let viz_channels = self.config.channels as usize;
                self.device
                    .build_output_stream(
                        self.config,
                        move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                            note_latency(&clock, info);
                            ramp.begin();
                            buf.poll_flush();
                            let volume = callback_volume(&volume);
                            for sample in data.iter_mut() {
                                *sample = buf.next_sample() * ramp.next_gain() * volume;
                            }
                            // Tap AFTER filling `data`: this is exactly
                            // what was just handed to the device this
                            // period, at the moment it was handed over —
                            // see the module docs for why the tap lives
                            // here now instead of on the decode thread.
                            #[cfg(feature = "visualizer")]
                            Self::tap_viz(&viz_tap, data, viz_channels);
                        },
                        stream_error_callback("pcm output", self.device_failed.clone()),
                        None,
                    )
                    .map_err(|e| PlayerError(format!("Failed to build F32 stream: {e}")))?
            }
            SampleFormat::I16 => {
                let mut buf = SampleBuffer::new(rx)
                    .with_recycle(recycle_tx.clone())
                    .with_flush(self.flush_gen.clone())
                    .with_clock(self.clock.clone());
                let clock = self.clock.clone();
                let mut ramp = self.new_fade_ramp();
                let volume = self.volume.clone();
                #[cfg(feature = "visualizer")]
                let viz_tap = self.viz_tap.clone();
                #[cfg(feature = "visualizer")]
                let viz_channels = self.config.channels as usize;
                #[cfg(feature = "visualizer")]
                let viz_chunk = viz_chunk_len(viz_channels);
                self.device
                    .build_output_stream(
                        self.config,
                        move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                            note_latency(&clock, info);
                            ramp.begin();
                            buf.poll_flush();
                            let volume = callback_volume(&volume);
                            // The tap sees the f32 values handed to the
                            // device, taken in whole frames from a fixed
                            // stack scratch: nothing allocates in here.
                            #[cfg(feature = "visualizer")]
                            for out in data.chunks_mut(viz_chunk) {
                                let mut scratch = [0.0_f32; VIZ_SCRATCH];
                                for (sample, slot) in out.iter_mut().zip(scratch.iter_mut()) {
                                    let s = buf.next_sample() * ramp.next_gain() * volume;
                                    *slot = s;
                                    *sample = conversion::f32_to_i16(s);
                                }
                                Self::tap_viz(&viz_tap, &scratch[..out.len()], viz_channels);
                            }
                            #[cfg(not(feature = "visualizer"))]
                            for sample in data.iter_mut() {
                                let s = buf.next_sample() * ramp.next_gain() * volume;
                                *sample = conversion::f32_to_i16(s);
                            }
                        },
                        stream_error_callback("pcm output", self.device_failed.clone()),
                        None,
                    )
                    .map_err(|e| PlayerError(format!("Failed to build I16 stream: {e}")))?
            }
            SampleFormat::I32 => {
                let mut buf = SampleBuffer::new(rx)
                    .with_recycle(recycle_tx.clone())
                    .with_flush(self.flush_gen.clone())
                    .with_clock(self.clock.clone());
                let clock = self.clock.clone();
                let mut ramp = self.new_fade_ramp();
                let volume = self.volume.clone();
                #[cfg(feature = "visualizer")]
                let viz_tap = self.viz_tap.clone();
                #[cfg(feature = "visualizer")]
                let viz_channels = self.config.channels as usize;
                #[cfg(feature = "visualizer")]
                let viz_chunk = viz_chunk_len(viz_channels);
                self.device
                    .build_output_stream(
                        self.config,
                        move |data: &mut [i32], info: &cpal::OutputCallbackInfo| {
                            note_latency(&clock, info);
                            ramp.begin();
                            buf.poll_flush();
                            let volume = callback_volume(&volume);
                            // The tap sees the f32 values handed to the
                            // device, taken in whole frames from a fixed
                            // stack scratch: nothing allocates in here.
                            #[cfg(feature = "visualizer")]
                            for out in data.chunks_mut(viz_chunk) {
                                let mut scratch = [0.0_f32; VIZ_SCRATCH];
                                for (sample, slot) in out.iter_mut().zip(scratch.iter_mut()) {
                                    let s = buf.next_sample() * ramp.next_gain() * volume;
                                    *slot = s;
                                    *sample = conversion::f32_to_i32(s);
                                }
                                Self::tap_viz(&viz_tap, &scratch[..out.len()], viz_channels);
                            }
                            #[cfg(not(feature = "visualizer"))]
                            for sample in data.iter_mut() {
                                let s = buf.next_sample() * ramp.next_gain() * volume;
                                *sample = conversion::f32_to_i32(s);
                            }
                        },
                        stream_error_callback("pcm output", self.device_failed.clone()),
                        None,
                    )
                    .map_err(|e| PlayerError(format!("Failed to build I32 stream: {e}")))?
            }
            _ => {
                return Err(PlayerError(format!(
                    "Unsupported sample format: {sample_format:?}"
                )));
            }
        };

        stream
            .play()
            .map_err(|e| PlayerError(format!("Failed to start stream: {e}")))?;

        self.stream = Some(stream);
        self.sample_sender = Some(tx);
        self.chunk_pool = Some(chunk_pool);
        self.channel_depth = channel_depth;
        self.last_chunk_len = 0;
        self.pause_state.set_paused(false);

        tracing::info!(
            "pcm output started: {:?} format, {} Hz, {} channels",
            sample_format,
            self.config.sample_rate,
            self.config.channels
        );

        Ok(())
    }

    pub fn write(&mut self, samples: &[f32]) -> Result<usize> {
        if self.device_failed() {
            return Err(PlayerError(DEVICE_LOST_MESSAGE.to_owned()));
        }
        if self.pause_state.is_paused() {
            return Ok(0);
        }

        // Fold the source's channels into the device's first, so the
        // resampler (built for the device's channel count) sees them.
        let mixed = self.mixer.as_ref().map(|mixer| {
            let mut scratch = std::mem::take(&mut self.mix_buf);
            mixer.process(samples, &mut scratch);
            scratch
        });
        let samples = mixed.as_deref().unwrap_or(samples);

        // Resample to the device rate when required (bridges unsupported rates).
        let out = match (&mut self.resampler, &self.chunk_pool) {
            (Some(rs), pool) => {
                // The resampler allocates its own output: free the recycled
                // chunks here rather than in the callback.
                if let Some(pool) = pool {
                    pool.discard();
                }
                rs.process(samples)
            }
            (None, Some(pool)) => pool.copy_of(samples),
            (None, None) => samples.to_vec(),
        };
        let n = out.len();
        if let Some(scratch) = mixed {
            self.mix_buf = scratch;
        }

        match &self.sample_sender {
            Some(sender) => {
                if n > 0 {
                    // A blocking `send` would hang forever if the device
                    // stops draining (unplug, xrun) and then freeze every
                    // caller that joins this thread; give up after a bound,
                    // and as soon as the engine asks this thread to stop
                    // (the caller is about to join it).
                    let deadline = web_time::Instant::now() + SEND_TIMEOUT;
                    let mut payload = out;
                    loop {
                        match sender.try_send(payload) {
                            Ok(()) => break,
                            Err(TrySendError::Disconnected(_)) => {
                                return Err(PlayerError(
                                    "Failed to send samples to output".to_owned(),
                                ));
                            }
                            Err(TrySendError::Full(back)) => {
                                if self.stop_requested() {
                                    // Dropping this buffer is fine: the
                                    // playback loop sees the flag next.
                                    return Ok(0);
                                }
                                // A device that failed mid-wait never drains
                                // the channel again: report it now instead
                                // of after the full timeout (during which a
                                // failing stream keeps erroring).
                                if self.device_failed() {
                                    return Err(PlayerError(DEVICE_LOST_MESSAGE.to_owned()));
                                }
                                if web_time::Instant::now() >= deadline {
                                    return Err(PlayerError(DEVICE_STALLED_MESSAGE.to_owned()));
                                }
                                payload = back;
                                std::thread::sleep(std::time::Duration::from_millis(2));
                            }
                        }
                    }
                    self.last_chunk_len = n;
                    self.written += n as u64;
                }
                Ok(n)
            }
            None => Err(PlayerError("Output not started".to_owned())),
        }
    }

    pub fn pause(&mut self) -> Result<()> {
        if let Some(stream) = &self.stream {
            stream
                .pause()
                .map_err(|e| PlayerError(format!("Failed to pause: {e}")))?;
            self.pause_state.set_paused(true);
        }
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        if let Some(stream) = &self.stream {
            stream
                .play()
                .map_err(|e| PlayerError(format!("Failed to resume: {e}")))?;
            self.pause_state.set_paused(false);
        }
        Ok(())
    }

    /// Discard the audio queued for the device (a seek): the callback drops
    /// its current chunk and everything still in the channel on its next
    /// period, so the new position is audible at once instead of after the
    /// whole buffer depth. Like the fade ramp, this runs in the callback —
    /// the decode thread cannot reach the receiving end. The resampler's
    /// pending input (old-position audio) is dropped here as well.
    pub fn flush(&mut self) {
        if let Some(resampler) = &mut self.resampler {
            let _ = resampler.flush();
        }
        self.flush_gen.fetch_add(1, Ordering::Release);
        // What was queued is not going to be played: the baseline is what
        // the callback has consumed so far.
        self.written = self.clock.consumed();
    }

    /// How far behind the last sample handed to [`Self::write`] the speakers
    /// are: the audio still queued for the device plus the device's own
    /// delay. Subtracted from the decoder's position it gives what is
    /// being heard.
    pub fn delay(&self) -> Duration {
        let queued = self.written.saturating_sub(self.clock.consumed());
        let per_second =
            u64::from(self.config.sample_rate) * u64::from(self.config.channels).max(1);
        Duration::from_secs_f64(queued as f64 / per_second.max(1) as f64) + self.clock.latency()
    }

    pub fn stop(&mut self) -> Result<()> {
        // Drain any tail still buffered inside the resampler (a short final
        // chunk, plus its own filter delay) before the stream closes, so the
        // last fraction of a resampled track isn't silently dropped.
        let tail = self
            .resampler
            .as_mut()
            .map(StreamResampler::flush)
            .filter(|tail| !tail.is_empty());
        let tail_len = tail.as_ref().map_or(0, Vec::len);

        // Dropping the stream discards whatever the device callback has not
        // played yet — up to the whole ~500 ms channel. At a queue end or a
        // format change that is the last half second of the track, so wait
        // (bounded, abortable) for the channel to drain first. Skipped when
        // the engine is stopping on purpose, when the device is gone (nothing
        // will ever drain), and while paused (a paused stream never drains).
        if let Some(sender) = &self.sample_sender
            && self.stream.is_some()
            && !self.pause_state.is_paused()
            && !self.stop_requested()
            && !self.device_failed()
        {
            let drain_timeout = Duration::from_millis(u64::from(self.buffer_time_ms) + 100);
            let drained = drain_channel(
                sender,
                tail,
                self.channel_depth,
                drain_timeout,
                self.stop_flag.as_deref(),
            );
            if drained {
                // The callback may still be playing the last chunk it took
                // off the channel (the channel reads empty once it did).
                let last = self.last_chunk_len.max(tail_len);
                let per_second =
                    u64::from(self.config.sample_rate) * u64::from(self.config.channels).max(1);
                let tail_ms = (last as u64 * 1000 / per_second.max(1)).min(250);
                sleep_unless_stopped(
                    Duration::from_millis(tail_ms)
                        + self.clock.latency().min(Duration::from_millis(250)),
                    self.stop_flag.as_deref(),
                );
            }
        }
        if let Some(stream) = self.stream.take() {
            drop(stream);
        }
        self.sample_sender = None;
        self.pause_state.set_paused(false);
        Ok(())
    }

    pub fn is_paused(&self) -> bool {
        self.pause_state.is_paused()
    }
}

impl Drop for CpalOutput {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl AudioOutput for CpalOutput {
    fn start(&mut self) -> Result<()> {
        CpalOutput::start(self)
    }
    fn write(&mut self, samples: &[f32]) -> Result<()> {
        CpalOutput::write(self, samples).map(|_| ())
    }
    fn stop(&mut self) -> Result<()> {
        CpalOutput::stop(self)
    }
    fn pause_state(&self) -> &PauseState {
        &self.pause_state
    }
    fn pause_state_mut(&mut self) -> &mut PauseState {
        &mut self.pause_state
    }
    fn pause(&mut self) -> Result<()> {
        CpalOutput::pause(self)
    }
    fn resume(&mut self) -> Result<()> {
        CpalOutput::resume(self)
    }
    fn is_paused(&self) -> bool {
        CpalOutput::is_paused(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_channel_returns_once_consumer_took_everything() {
        let (tx, rx) = sync_channel::<Vec<f32>>(4);
        tx.send(vec![1.0; 8]).unwrap();
        tx.send(vec![2.0; 8]).unwrap();
        let consumer = std::thread::spawn(move || {
            let mut taken = 0;
            while let Ok(chunk) = rx.recv() {
                taken += chunk.len();
                std::thread::sleep(Duration::from_millis(5));
            }
            taken
        });
        assert!(drain_channel(
            &tx,
            Some(vec![3.0; 4]),
            4,
            Duration::from_secs(2),
            None
        ));
        drop(tx);
        assert_eq!(consumer.join().unwrap(), 20);
    }

    #[test]
    fn drain_channel_times_out_on_stalled_consumer() {
        let (tx, _rx) = sync_channel::<Vec<f32>>(2);
        tx.send(vec![0.0]).unwrap();
        tx.send(vec![0.0]).unwrap();
        assert!(!drain_channel(
            &tx,
            None,
            2,
            Duration::from_millis(20),
            None
        ));
    }

    #[test]
    fn drain_channel_aborts_on_stop_flag() {
        let (tx, _rx) = sync_channel::<Vec<f32>>(1);
        tx.send(vec![0.0]).unwrap();
        let stop = AtomicBool::new(true);
        let started = web_time::Instant::now();
        assert!(!drain_channel(
            &tx,
            None,
            1,
            Duration::from_secs(5),
            Some(&stop)
        ));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[cfg(feature = "visualizer")]
    #[test]
    fn viz_chunks_hold_whole_frames() {
        assert_eq!(viz_chunk_len(1), 1024);
        assert_eq!(viz_chunk_len(2), 1024);
        assert_eq!(viz_chunk_len(6), 1020);
        assert_eq!(viz_chunk_len(0), 1024);
        assert_eq!(viz_chunk_len(5000), 1024);
    }

    #[test]
    fn volume_scale_maps_the_percent_range_and_clamps() {
        assert_eq!(volume_scale(0), 0.0);
        assert_eq!(volume_scale(50), 0.5);
        assert_eq!(volume_scale(100), 1.0);
        assert_eq!(volume_scale(255), 1.0);
    }

    #[test]
    fn callback_volume_follows_the_live_atomic() {
        assert_eq!(callback_volume(&None), 1.0);
        let shared = Arc::new(AtomicU8::new(100));
        let wired = Some(Arc::clone(&shared));
        assert_eq!(callback_volume(&wired), 1.0);
        shared.store(25, Ordering::Release);
        assert_eq!(callback_volume(&wired), 0.25);
    }

    #[test]
    fn device_loss_errors_are_fatal_but_glitches_are_not() {
        assert!(is_fatal_stream_error(cpal::ErrorKind::DeviceNotAvailable));
        assert!(is_fatal_stream_error(cpal::ErrorKind::StreamInvalidated));
        assert!(is_fatal_stream_error(cpal::ErrorKind::BackendError));
        assert!(!is_fatal_stream_error(cpal::ErrorKind::DeviceChanged));
        assert!(!is_fatal_stream_error(cpal::ErrorKind::Xrun));
        assert!(!is_fatal_stream_error(cpal::ErrorKind::RealtimeDenied));
    }

    #[test]
    fn throttle_logs_only_the_first_of_identical_errors() {
        let mut throttle = ErrorThrottle::new("test");
        let eio = cpal::Error::with_message(cpal::ErrorKind::BackendError, "EIO");
        let enodev = cpal::Error::with_message(cpal::ErrorKind::BackendError, "ENODEV");
        assert!(throttle.record(&eio));
        assert!(!throttle.record(&eio));
        assert!(!throttle.record(&eio));
        assert_eq!(throttle.repeats, 2);
        // A different error is logged and resets the repeat count.
        assert!(throttle.record(&enodev));
        assert_eq!(throttle.repeats, 0);
        // The first error may be reported again after another one.
        assert!(throttle.record(&eio));
    }

    #[test]
    fn error_callback_raises_the_flag_only_for_fatal_errors() {
        let failed = Arc::new(AtomicBool::new(false));
        let mut callback = stream_error_callback("test", failed.clone());
        callback(cpal::Error::new(cpal::ErrorKind::Xrun));
        assert!(!failed.load(Ordering::Acquire));
        callback(cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable));
        assert!(failed.load(Ordering::Acquire));
    }
}
