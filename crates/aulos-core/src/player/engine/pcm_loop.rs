// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The PCM path: ReplayGain, EQ, output, gapless and crossfade hand-over.

use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;
use web_time::Instant;

use playcore::crossfade;
use playcore::decoder::{AudioFormat as DecoderFormat, SymphoniaDecoder};
use playcore::fade::{FadeControl, MAX_FADE_SECS};
use playcore::filter::AudioFilter;
use playcore::resample::ResamplerQuality;

use super::context::*;
use super::crossfade::*;
use super::live::*;
use super::lookahead::*;
use super::output::{
    AudioFormat as OutputFormat, CpalOutput, DEVICE_LOST_MESSAGE, sleep_unless_stopped,
};
use crate::player::eq_source::EqFilter;

// ---------------------------------------------------------------------------
// PCM path — ReplayGain → EQ → output (volume in the callback), with gapless/crossfade
// ---------------------------------------------------------------------------

pub(super) enum PcmOutcome {
    /// Advance to a freshly-opened decoder that needs a rebuilt output
    /// (format changed, or it turned out to be DSD).
    Advance(Box<SymphoniaDecoder>, f32),
    Done,
}

/// The live PCM output pipeline: hardware output and EQ, bundled together
/// since every decoded chunk (normal decode or a crossfade blend) runs
/// through the exact same gain → EQ → write sequence. The volume is applied
/// by the output's device callback.
///
/// The visualizer tap no longer lives in this pipeline: it moved to
/// [`CpalOutput`]'s cpal device callback (see `output.rs`'s module docs),
/// wired once via `CpalOutput::set_viz_tap` in [`Self::new`] below, so it
/// sees exactly what's handed to the device, at the moment it's handed
/// over — not whatever left the decode thread up to
/// [`DEFAULT_BUFFER_TIME_MS`] sooner.
pub(super) struct PcmSink {
    pub(super) eq: EqFilter,
    pub(super) output: CpalOutput,
    pub(super) paused: bool,
    pub(super) fade: Arc<FadeControl>,
    pub(super) stop_flag: Arc<AtomicBool>,
    pub(super) graceful_stop: Arc<AtomicBool>,
    /// While a fade-out ahead of a pause is running: when the stream is
    /// really paused (the fade has reached silence).
    pub(super) pause_fade_until: Option<Instant>,
}

impl PcmSink {
    pub(super) fn new(
        format: DecoderFormat,
        dsd_target_rate: Option<u32>,
        ctx: &ThreadContext,
    ) -> Result<Self> {
        let out_format = OutputFormat {
            sample_rate: format.sample_rate,
            channels: format.channels,
            bits_per_sample: u32::from(format.bits_per_sample),
        };
        let mut output = match dsd_target_rate {
            Some(rate) => CpalOutput::with_target_rate(
                out_format,
                ResamplerQuality::default(),
                DEFAULT_BUFFER_TIME_MS,
                rate,
            )?,
            None => CpalOutput::new(
                out_format,
                ResamplerQuality::default(),
                DEFAULT_BUFFER_TIME_MS,
            )?,
        };
        // Wire the visualizer tap before `start()` builds the cpal stream
        // closures below — they capture a clone of this slot at build
        // time, so it must be set first.
        #[cfg(feature = "visualizer")]
        output.set_viz_tap(ctx.pcm_buffer.clone());
        // Fade ramp: runs in the device callback (see `fade.rs`). Armed
        // here, before `start()` captures it. A pending request from
        // `play()` makes THIS stream start silent and fade in; format-
        // change rebuilds during gapless advances start at unity.
        let fade_in = ctx.fade.take_fade_in_pending();
        ctx.fade.arm_stream_start(fade_in);
        output.set_fade(ctx.fade.clone());
        output.set_volume(ctx.volume.clone());
        output.set_stop_flag(ctx.stop_flag.clone());
        output.start()?;

        let channels =
            NonZero::new(format.channels.max(1) as u16).expect("channels.max(1) is never zero");
        Ok(Self {
            eq: EqFilter::new(
                channels,
                format.sample_rate,
                ctx.eq_coeffs.clone(),
                ctx.eq_bypass.clone(),
            ),
            output,
            paused: false,
            fade: ctx.fade.clone(),
            stop_flag: ctx.stop_flag.clone(),
            graceful_stop: ctx.graceful_stop.clone(),
            pause_fade_until: None,
        })
    }

    /// Apply EQ and write — for a buffer that already carries its
    /// final gain (e.g. an already-blended crossfade chunk, or a plain
    /// decode chunk after `process` scales it). A failed write is recorded
    /// on `ctx` as an output failure, so every caller that gives up on the
    /// `Err` ends the thread as failed rather than as an exhausted queue.
    pub(super) fn finish(&mut self, buf: &mut [f32], ctx: &ThreadContext) -> Result<()> {
        self.eq.apply(buf);
        self.output.write(buf).map(|_| ()).inspect_err(|e| {
            // A lost device is reported by [`Self::device_lost`], once the
            // caller has had the chance to reopen the output.
            if !self.output.device_failed() {
                ctx.report_failure(e.to_string());
            }
        })
    }

    /// Whether the device reported a fatal error; if so, records the output
    /// failure so the caller can wind the thread down.
    pub(super) fn device_lost(&self, ctx: &ThreadContext) -> bool {
        if !self.output.device_failed() {
            return false;
        }
        tracing::error!("{DEVICE_LOST_MESSAGE}; stopping playback");
        ctx.report_failure(DEVICE_LOST_MESSAGE);
        true
    }

    /// Discard the buffered output audio so a seek is audible at once.
    pub(super) fn flush(&mut self) {
        self.output.flush();
    }

    /// Apply ReplayGain, then EQ/write via [`Self::finish`].
    pub(super) fn process(
        &mut self,
        buf: &mut [f32],
        gain: f32,
        ctx: &ThreadContext,
    ) -> Result<()> {
        for s in buf.iter_mut() {
            *s *= gain;
        }
        self.finish(buf, ctx)
    }

    /// Poll the shared run state; pauses/resumes the hardware stream on a
    /// transition. Returns `true` when the caller should skip decoding this
    /// iteration (currently paused).
    ///
    /// With fades enabled a pause first ramps the gain to silence (in the
    /// device callback, so it is audible at once) while decoding carries
    /// on; only when the ramp has finished is the stream really paused.
    pub(super) fn poll_pause(&mut self, ctx: &ThreadContext) -> bool {
        let is_paused = ctx.run_state.load(Ordering::Acquire) == RUN_PAUSED;
        if is_paused {
            if !self.paused {
                if self.fade.enabled() {
                    match self.pause_fade_until {
                        None => {
                            self.fade.fade_out();
                            self.pause_fade_until =
                                Some(Instant::now() + Duration::from_secs_f32(self.fade.secs()));
                            return false;
                        }
                        Some(deadline) if Instant::now() < deadline => return false,
                        Some(_) => {}
                    }
                }
                let _ = self.output.pause();
                self.paused = true;
                self.pause_fade_until = None;
            }
            thread::sleep(Duration::from_millis(100));
            true
        } else {
            let was_fading = self.pause_fade_until.take().is_some();
            if self.paused {
                let _ = self.output.resume();
                self.paused = false;
                // The gain is at silence after a faded pause; ramp back up
                // (an instant jump when fades have since been disabled).
                self.fade.fade_in();
            } else if was_fading {
                // Resumed before the pause-fade finished.
                self.fade.fade_in();
            }
            false
        }
    }

    /// Close the output. When this thread was retired gracefully (see
    /// `PlaybackEngine::retire`) the buffered audio is faded to
    /// silence first. Capped below the output's buffer depth since nothing
    /// is decoded during this wait.
    pub(super) fn stop(&mut self) {
        if self.fade.enabled()
            && !self.paused
            && self.stop_flag.load(Ordering::Acquire)
            && self.graceful_stop.load(Ordering::Acquire)
        {
            let secs = self
                .fade
                .secs()
                .min(MAX_FADE_SECS)
                .min(DEFAULT_BUFFER_TIME_MS as f32 / 1000.0 * 0.9);
            self.fade.ramp_to(0.0, secs);
            thread::sleep(Duration::from_secs_f32(secs));
        }
        let _ = self.output.stop();
    }
}

/// How many times the output of one `run_pcm` stretch is reopened after the
/// device reported a fatal stream error, within [`REBUILD_WINDOW`].
pub(super) const MAX_OUTPUT_REBUILDS: u32 = 3;

/// A reopen budget that refills once this long passes without a rebuild.
pub(super) const REBUILD_WINDOW: Duration = Duration::from_secs(60);

/// Pause between dropping a failed output and opening its replacement, so
/// the sound server can finish tearing the dead stream down.
pub(super) const REBUILD_SETTLE: Duration = Duration::from_millis(250);

/// Bounds how often a failing output is reopened: a stream that dies once
/// (a PipeWire/Pulse ALSA plugin stream erroring on a track change) is
/// replaced and playback goes on; one that keeps dying is given up on.
pub(super) struct RebuildBudget {
    pub(super) used: u32,
    pub(super) last: Option<Instant>,
}

impl RebuildBudget {
    pub(super) fn new() -> Self {
        Self {
            used: 0,
            last: None,
        }
    }

    /// Spend one rebuild; `false` once the budget is exhausted.
    pub(super) fn take(&mut self) -> bool {
        let now = Instant::now();
        if self
            .last
            .is_some_and(|last| now.duration_since(last) > REBUILD_WINDOW)
        {
            self.used = 0;
        }
        if self.used >= MAX_OUTPUT_REBUILDS {
            return false;
        }
        self.used += 1;
        self.last = Some(now);
        true
    }
}

/// Replace `sink`'s failed output with a freshly opened one. `false` when
/// the budget is spent, the thread was told to stop or the device cannot be
/// reopened; `sink` then still holds the failed output so the caller reports
/// the loss through [`PcmSink::device_lost`].
pub(super) fn rebuild_sink(
    sink: &mut PcmSink,
    format: DecoderFormat,
    dsd_target_rate: Option<u32>,
    budget: &mut RebuildBudget,
    ctx: &ThreadContext,
) -> bool {
    if !budget.take() {
        return false;
    }
    tracing::warn!("{DEVICE_LOST_MESSAGE}; reopening the audio output");
    // The failed output skips its drain, so this only drops the stream.
    sink.stop();
    sleep_unless_stopped(REBUILD_SETTLE, Some(&ctx.stop_flag));
    if ctx.stop_flag.load(Ordering::Acquire) {
        return false;
    }
    match PcmSink::new(format, dsd_target_rate, ctx) {
        Ok(fresh) => {
            *sink = fresh;
            true
        }
        Err(e) => {
            tracing::error!("failed to reopen the audio output: {e}");
            false
        }
    }
}

/// PCM decode loop, handling every consecutive track whose format matches
/// the one this output was opened for. Returns [`PcmOutcome::Advance`] (with
/// the output already torn down) the moment a transition needs a different
/// output — a format change, or the next track being DSD — so the caller
/// can rebuild appropriately; returns internally via `continue 'buf` for
/// same-format gapless/crossfade transitions, which is what keeps the
/// device open (no click) across an ordinary track change.
pub(super) fn run_pcm(
    mut decoder: SymphoniaDecoder,
    mut gain: f32,
    dsd_target_rate: Option<u32>,
    live_retry: Option<&LiveRetry>,
    command_rx: &Receiver<EngineCommand>,
    ctx: &ThreadContext,
) -> PcmOutcome {
    let format = decoder.format();
    let mut sink = match PcmSink::new(format, dsd_target_rate, ctx) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("failed to open PCM output: {e}");
            // Not a finished track: reading it as one would skip every
            // queued track in turn against the same unopenable output.
            ctx.report_failure(format!("Cannot open the audio output: {e}"));
            return PcmOutcome::Done;
        }
    };

    ctx.status.probing.store(false, Ordering::Release);
    ctx.status
        .duration_nanos
        .store(secs_to_nanos(decoder.duration()), Ordering::Release);

    let mut buffer = vec![0f32; BUFFER_SIZE];
    let mut total_samples: u64 = 0;
    let samples_per_second = format.sample_rate as u64 * format.channels.max(1) as u64;
    // Owned, reassignable copy of the caller's reconnect ingredients:
    // cleared the moment playback moves on to a different (pre-queued)
    // track within this same call, so a later hiccup on THAT track never
    // mistakenly retries the original live stream's URL instead.
    let mut live_retry: Option<LiveRetry> = live_retry.cloned();
    // Set once a crossfade was abandoned because the look-ahead is shorter
    // than the blend window; cleared when the current track changes.
    let mut crossfade_suppressed = false;
    let mut rebuilds = RebuildBudget::new();
    'buf: loop {
        if ctx.stop_flag.load(Ordering::Acquire) {
            sink.stop();
            return PcmOutcome::Done;
        }

        if sink.output.device_failed()
            && rebuild_sink(&mut sink, format, dsd_target_rate, &mut rebuilds, ctx)
        {
            continue 'buf;
        }
        if sink.device_lost(ctx) {
            sink.stop();
            return PcmOutcome::Done;
        }

        if let Ok(EngineCommand::Seek(pos)) = command_rx.try_recv() {
            if apply_seek(
                &mut decoder,
                pos,
                samples_per_second,
                &mut total_samples,
                ctx,
            ) {
                sink.flush();
            }
            sink.eq.reset_states();
        }

        start_pending_open(
            ctx,
            decoder
                .duration()
                .map(|d| d - total_samples as f64 / samples_per_second as f64),
        );

        if sink.poll_pause(ctx) {
            continue 'buf;
        }

        // Crossfade look-ahead (report §7). Dormant when crossfade_secs ==
        // 0 (the default): this whole block is skipped and behaviour is
        // identical to plain gapless.
        let crossfade_secs = f32::from_bits(ctx.crossfade_bits.load(Ordering::Acquire));
        if crossfade_secs > 0.0
            && let Some(duration) = decoder.duration()
        {
            let cf_start =
                ((duration - crossfade_secs as f64) * samples_per_second as f64).max(0.0) as u64;
            if total_samples >= cf_start
                && !crossfade_suppressed
                && let Some(pending) = claim_next(ctx)
            {
                match open_pending(pending, &ctx.stop_flag, ctx.gapless.load(Ordering::Acquire)) {
                    Ok((next_decoder, next_gain))
                        if !next_decoder.is_dsd() && next_decoder.format() == format =>
                    {
                        let window = crossfade::window_samples_secs(
                            format.sample_rate,
                            format.channels,
                            crossfade_secs,
                        ) as u64;
                        match run_crossfade(
                            &mut decoder,
                            next_decoder,
                            gain,
                            next_gain,
                            window,
                            &mut buffer,
                            &mut sink,
                            command_rx,
                            &mut total_samples,
                            samples_per_second,
                            ctx,
                        ) {
                            CrossfadeOutcome::Transitioned {
                                decoder: nd,
                                gain: ng,
                                samples_played,
                            } => {
                                ctx.status.track_finished.store(true, Ordering::Release);
                                live_retry = None;
                                crossfade_suppressed = false;
                                decoder = *nd;
                                gain = ng;
                                total_samples = samples_played;
                                sink.eq.reset_states();
                                ctx.status
                                    .duration_nanos
                                    .store(secs_to_nanos(decoder.duration()), Ordering::Release);
                                ctx.status.position_nanos.store(
                                    units_to_nanos(total_samples, samples_per_second),
                                    Ordering::Release,
                                );
                                continue 'buf;
                            }
                            CrossfadeOutcome::Abandoned { next_too_short } => {
                                // A look-ahead shorter than the window would
                                // be claimed and abandoned again on every
                                // pass; leave it for the gapless advance.
                                crossfade_suppressed = next_too_short;
                                continue 'buf;
                            }
                            CrossfadeOutcome::Stopped => {
                                // No-op unless the blend ended on a lost
                                // device, whose loss `finish` left unreported.
                                sink.device_lost(ctx);
                                sink.stop();
                                return PcmOutcome::Done;
                            }
                        }
                    }
                    Ok((next_decoder, next_gain)) => {
                        // Either side is DSD, or the format differs: never
                        // blend — hard-cut now instead of discarding an
                        // already-opened decoder and waiting for a literal
                        // EOS that would just hard-cut a few seconds later
                        // anyway.
                        ctx.status.track_finished.store(true, Ordering::Release);
                        sink.stop();
                        return PcmOutcome::Advance(Box::new(next_decoder), next_gain);
                    }
                    Err(e) => {
                        // The current track plays on. Leave the failure in
                        // the slot for the end of the track, where it is
                        // reported (a claim already counts as "playing next"
                        // on the controlling side), and do not claim again.
                        requeue_failure(&e, ctx);
                        crossfade_suppressed = true;
                    }
                }
            }
        }

        let samples_read = match decoder.read(&mut buffer) {
            Ok(n) => n,
            Err(e) => {
                tracing::error!("decode error: {e}");
                // A read error on an ordinary source is fatal. On a live
                // radio stream it's almost always a transient network
                // hiccup — reconnect (same URL, fresh connection) instead
                // of treating the whole track as finished.
                if let Some(outcome) = try_reconnect(live_retry.as_ref(), format, gain, ctx) {
                    match outcome {
                        ReconnectOutcome::SameFormat(nd) => {
                            decoder = nd;
                            total_samples = 0;
                            sink.eq.reset_states();
                            ctx.status.position_nanos.store(0, Ordering::Release);
                            ctx.status
                                .duration_nanos
                                .store(secs_to_nanos(decoder.duration()), Ordering::Release);
                            continue 'buf;
                        }
                        ReconnectOutcome::FormatChanged(nd, ng) => {
                            sink.stop();
                            return PcmOutcome::Advance(Box::new(nd), ng);
                        }
                    }
                }
                sink.stop();
                return PcmOutcome::Done;
            }
        };

        if samples_read == 0 {
            // EOS: claim a pre-fetched next track regardless of format/DSD
            // -ness — unlike rmpd, aulos rebuilds the output on a format
            // change instead of refusing the gapless advance outright.
            let gapless_next = claim_next(ctx)
                .map(|p| open_pending(p, &ctx.stop_flag, ctx.gapless.load(Ordering::Acquire)));

            match gapless_next {
                Some(Ok((next_decoder, next_gain)))
                    if !next_decoder.is_dsd() && next_decoder.format() == format =>
                {
                    ctx.status.track_finished.store(true, Ordering::Release);
                    live_retry = None;
                    crossfade_suppressed = false;
                    decoder = next_decoder;
                    gain = next_gain;
                    total_samples = 0;
                    sink.eq.reset_states();
                    ctx.status.position_nanos.store(0, Ordering::Release);
                    ctx.status
                        .duration_nanos
                        .store(secs_to_nanos(decoder.duration()), Ordering::Release);
                    continue 'buf;
                }
                Some(Ok((next_decoder, next_gain))) => {
                    ctx.status.track_finished.store(true, Ordering::Release);
                    sink.stop();
                    return PcmOutcome::Advance(Box::new(next_decoder), next_gain);
                }
                Some(Err(e)) => {
                    // Not a finished track: the controlling side would step
                    // to the next queue entry without any audio starting.
                    ctx.report_failure(next_track_failure(&e));
                    sink.stop();
                    return PcmOutcome::Done;
                }
                None => {
                    // No explicit next track queued. For an ordinary
                    // finite source this really is the end. For live
                    // radio, though, a bare EOS almost always means the
                    // connection dropped rather than the "track" having
                    // a natural end — internet radio has no such thing.
                    // Try to reconnect BEFORE ever setting
                    // `track_finished`: it's read by the UI thread's
                    // ~500ms poll (`Player::is_finished`), and a
                    // reconnect attempt (with backoff) can take longer
                    // than that poll interval, so setting the flag first
                    // — then clearing it again on success — would leave
                    // a window where the UI could see a spurious
                    // "finished" and advance/stop the queue anyway.
                    if let Some(outcome) = try_reconnect(live_retry.as_ref(), format, gain, ctx) {
                        match outcome {
                            ReconnectOutcome::SameFormat(nd) => {
                                decoder = nd;
                                total_samples = 0;
                                sink.eq.reset_states();
                                ctx.status.position_nanos.store(0, Ordering::Release);
                                ctx.status
                                    .duration_nanos
                                    .store(secs_to_nanos(decoder.duration()), Ordering::Release);
                                continue 'buf;
                            }
                            ReconnectOutcome::FormatChanged(nd, ng) => {
                                ctx.status.track_finished.store(true, Ordering::Release);
                                sink.stop();
                                return PcmOutcome::Advance(Box::new(nd), ng);
                            }
                        }
                    }
                    ctx.status.track_finished.store(true, Ordering::Release);
                    sink.stop();
                    return PcmOutcome::Done;
                }
            }
        }

        let chunk = &mut buffer[..samples_read];
        if let Err(e) = sink.process(chunk, gain, ctx) {
            if sink.output.device_failed() {
                // Dropping this chunk is fine: the top of the loop reopens
                // the output (or reports the loss once that is exhausted).
                continue 'buf;
            }
            tracing::warn!("output write failed: {e}");
            sink.stop();
            return PcmOutcome::Done;
        }

        total_samples += samples_read as u64;
        ctx.status.position_nanos.store(
            units_to_nanos(total_samples, samples_per_second),
            Ordering::Release,
        );
    }
}
