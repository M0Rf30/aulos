// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The DSD/DoP path.

use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use symphonia::core::codecs::audio::{BitOrder, ChannelDataLayout};

use playcore::decoder::SymphoniaDecoder;
use playcore::dsd::DopEncoder;

use super::context::*;
use super::dop_output::DopOutput;
use super::lookahead::*;
use super::output::{DEVICE_LOST_MESSAGE, DEVICE_STALLED_MESSAGE};

/// Build the DoP encoder + output from the decoder's own reported DSD
/// metadata. Building and starting the stream here means any failure (no
/// compatible hardware, device busy) surfaces as an `Err` so the caller can
/// cleanly fall back to DSD-to-PCM conversion. Mirrors rmpd's `setup_dop`.
pub(super) fn try_dop(decoder: &SymphoniaDecoder) -> Result<(DopEncoder, DopOutput)> {
    let dsd_sample_rate = decoder.sample_rate();
    let channels = decoder.channels();
    let channel_layout = decoder
        .channel_data_layout()
        .unwrap_or(ChannelDataLayout::Planar);
    let bit_order = decoder.bit_order().unwrap_or(BitOrder::LsbFirst);

    let encoder = DopEncoder::new(
        dsd_sample_rate,
        channels as usize,
        channel_layout,
        bit_order,
    )?;
    let mut output = DopOutput::new(encoder.pcm_sample_rate(), channels)?;
    output.start()?;
    Ok((encoder, output))
}

// ---------------------------------------------------------------------------
// DSD/DoP path — structurally isolated: never touches EQ/volume/resampling
// ---------------------------------------------------------------------------

pub(super) enum DsdOutcome {
    /// Advance to a freshly-opened decoder (the outer loop re-decides
    /// DSD-vs-PCM for it from scratch).
    Advance(Box<SymphoniaDecoder>, f32),
    Done,
}

/// DSD playback loop over an already-started DoP output. A single-track
/// loop by design (matching rmpd): DoP never crossfades (blending a DoP
/// bitstream would corrupt it) and never gapless-continues into another
/// *open* DoP stream — at EOS it just hands an already-opened next decoder
/// back to the outer loop, which pays the (small, unavoidable) cost of a
/// fresh DAC primer/reset sequence for the new stream. Never touches
/// [`EqFilter`], volume, gain, or [`super::resampler::StreamResampler`] —
/// that structural separation is what makes "DoP reaches the DAC
/// unprocessed" a guarantee rather than a runtime flag.
pub(super) fn run_dsd(
    mut decoder: SymphoniaDecoder,
    mut encoder: DopEncoder,
    mut output: DopOutput,
    command_rx: &Receiver<EngineCommand>,
    ctx: &ThreadContext,
) -> DsdOutcome {
    // DoP can't be gain-scaled: swallow any pending fade-in request so a
    // later PCM stream doesn't inherit it.
    let _ = ctx.fade.take_fade_in_pending();
    output.set_stop_flag(ctx.stop_flag.clone());
    let dsd_sample_rate = decoder.sample_rate();
    let channels = decoder.channels();
    let bytes_per_second = (dsd_sample_rate / 8) as u64 * channels.max(1) as u64;

    ctx.status.probing.store(false, Ordering::Release);
    ctx.status
        .duration_nanos
        .store(secs_to_nanos(decoder.duration()), Ordering::Release);

    let mut dsd_buf = Vec::new();
    let mut dop_buf = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut paused = false;
    let mut stalls = WriteStalls::default();

    loop {
        if ctx.stop_flag.load(Ordering::Acquire) {
            let _ = output.stop();
            return DsdOutcome::Done;
        }

        if output.device_failed() {
            tracing::error!("{DEVICE_LOST_MESSAGE}; stopping DoP playback");
            ctx.report_failure(DEVICE_LOST_MESSAGE);
            let _ = output.stop();
            return DsdOutcome::Done;
        }

        if let Ok(EngineCommand::Seek(pos)) = command_rx.try_recv() {
            match decoder.seek(pos.as_secs_f64()) {
                Ok(()) => {
                    total_bytes = (pos.as_secs_f64() * bytes_per_second as f64) as u64;
                    ctx.status
                        .position_nanos
                        .store(pos.as_nanos() as u64, Ordering::Release);
                    // No flush here, unlike PCM: dropping queued DoP frames
                    // breaks the 0x05/0xFA marker alternation the DAC locks
                    // onto, which some DACs answer with a click or a burst
                    // of noise. The old position plays out its ~0.5 s buffer.
                }
                Err(e) => tracing::error!("seek failed (DSD): {e}"),
            }
        }

        start_pending_open(
            ctx,
            decoder
                .duration()
                .map(|d| d - total_bytes as f64 / bytes_per_second as f64),
        );

        let is_paused = ctx.run_state.load(Ordering::Acquire) == RUN_PAUSED;
        if is_paused {
            if !paused {
                let _ = output.pause();
                paused = true;
            }
            thread::sleep(Duration::from_millis(100));
            continue;
        } else if paused {
            let _ = output.resume();
            paused = false;
        }

        let bytes_read = match decoder.read_dsd_raw(&mut dsd_buf) {
            Ok(n) => n,
            Err(e) => {
                tracing::error!("DSD read error: {e}");
                let _ = output.stop();
                return DsdOutcome::Done;
            }
        };

        if bytes_read == 0 {
            let next = claim_next(ctx)
                .map(|p| open_pending(p, &ctx.stop_flag, ctx.gapless.load(Ordering::Acquire)));
            let _ = output.stop();
            return match next {
                Some(Ok((next_decoder, next_gain))) => {
                    ctx.status.track_finished.store(true, Ordering::Release);
                    DsdOutcome::Advance(Box::new(next_decoder), next_gain)
                }
                Some(Err(e)) => {
                    // Not a finished track: the controlling side would step
                    // to the next queue entry without any audio starting.
                    ctx.report_failure(next_track_failure(&e));
                    DsdOutcome::Done
                }
                None => {
                    ctx.status.track_finished.store(true, Ordering::Release);
                    DsdOutcome::Done
                }
            };
        }

        encoder.encode(&dsd_buf, &mut dop_buf);
        match output.write(&dop_buf) {
            Ok(0) => {
                // The write gave up waiting for the device to take the
                // chunk (or the engine is stopping, which the top of the
                // loop sees). The chunk was dropped: the position does not
                // move, and a device that keeps not consuming ends playback
                // like the PCM output does.
                if !ctx.stop_flag.load(Ordering::Acquire) && stalls.record_timeout() {
                    tracing::warn!("DoP output stopped consuming samples");
                    ctx.report_failure(DEVICE_STALLED_MESSAGE);
                    let _ = output.stop();
                    return DsdOutcome::Done;
                }
                continue;
            }
            Ok(_) => stalls.reset(),
            Err(e) => {
                tracing::warn!("DoP output write failed: {e}");
                ctx.report_failure(e.to_string());
                let _ = output.stop();
                return DsdOutcome::Done;
            }
        }

        total_bytes += bytes_read as u64;
        ctx.status.position_nanos.store(
            units_to_nanos(total_bytes, bytes_per_second),
            Ordering::Release,
        );
    }
}

/// Consecutive timed-out DoP writes (each waits up to 500 ms for room in the
/// sample channel) after which the device counts as stalled: about the 5 s
/// the PCM output allows.
pub(super) const MAX_DOP_WRITE_TIMEOUTS: u32 = 10;

/// Counts consecutive timed-out DoP writes.
#[derive(Default)]
pub(super) struct WriteStalls(u32);

impl WriteStalls {
    /// Count one more timeout; `true` once the device counts as stalled.
    pub(super) fn record_timeout(&mut self) -> bool {
        self.0 += 1;
        self.0 >= MAX_DOP_WRITE_TIMEOUTS
    }

    pub(super) fn reset(&mut self) {
        self.0 = 0;
    }
}
