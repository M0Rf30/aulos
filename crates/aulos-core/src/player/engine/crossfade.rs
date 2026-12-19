// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The crossfade blend between two tracks.

use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;

use playcore::crossfade;
use playcore::decoder::SymphoniaDecoder;

use super::context::*;
use super::lookahead::*;
use super::pcm_loop::*;

pub(super) enum CrossfadeOutcome {
    /// The blend completed (window exhausted, or the outgoing track ended
    /// inside it) — caller should switch to `decoder`.
    Transitioned {
        decoder: Box<SymphoniaDecoder>,
        gain: f32,
        samples_played: u64,
    },
    /// A seek (or the incoming track being shorter than the window)
    /// aborted the blend; the incoming decoder was handed back to the
    /// look-ahead slot (rewound; dropped if it cannot be rewound) and the
    /// caller continues with the current decoder.
    Abandoned {
        /// The incoming track ran out inside the window, so a retry would
        /// abandon again.
        next_too_short: bool,
    },
    /// The output disconnected; caller should stop entirely.
    Stopped,
}

/// Equal-power crossfade blend loop (report §7): reads matched-length
/// chunks from both decoders, mixes with
/// [`crossfade::equal_power_gains`]/[`crossfade::mix_into`], and writes the
/// blended chunk to `sink`. PCM-only by construction — the caller only
/// invokes this once it has already confirmed neither side is DSD and both
/// share a format.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_crossfade(
    decoder: &mut SymphoniaDecoder,
    mut next_decoder: SymphoniaDecoder,
    gain: f32,
    next_gain: f32,
    window: u64,
    cur_buf: &mut [f32],
    sink: &mut PcmSink,
    command_rx: &Receiver<EngineCommand>,
    total_samples: &mut u64,
    samples_per_second: u64,
    ctx: &ThreadContext,
) -> CrossfadeOutcome {
    let mut next_buf = vec![0f32; cur_buf.len()];
    let mut overlap_done: u64 = 0;
    let mut next_played: u64 = 0;

    loop {
        if ctx.stop_flag.load(Ordering::Acquire) || sink.device_lost(ctx) {
            return CrossfadeOutcome::Stopped;
        }

        if let Ok(EngineCommand::Seek(pos)) = command_rx.try_recv() {
            // Also moves the caller's `total_samples`, which it keeps using
            // after the blend is abandoned.
            if apply_seek(decoder, pos, samples_per_second, total_samples, ctx) {
                sink.flush();
            }
            sink.eq.reset_states();
            requeue_next(next_decoder, next_gain, ctx);
            return CrossfadeOutcome::Abandoned {
                next_too_short: false,
            };
        }

        if sink.poll_pause(ctx) {
            continue;
        }

        if overlap_done >= window {
            return CrossfadeOutcome::Transitioned {
                decoder: Box::new(next_decoder),
                gain: next_gain,
                samples_played: next_played,
            };
        }

        let n_cur = match decoder.read(cur_buf) {
            Ok(n) => n,
            Err(e) => {
                tracing::error!("decode error during crossfade: {e}");
                0
            }
        };
        if n_cur == 0 {
            // Outgoing ended inside the window — switch fully now.
            return CrossfadeOutcome::Transitioned {
                decoder: Box::new(next_decoder),
                gain: next_gain,
                samples_played: next_played,
            };
        }

        let n_next = match next_decoder.read(&mut next_buf[..n_cur]) {
            Ok(n) => n,
            Err(e) => {
                tracing::error!("decode error on incoming crossfade track: {e}");
                0
            }
        };
        if n_next == 0 {
            // Incoming track shorter than the crossfade window: play the
            // remaining outgoing tail unmodified and abandon the blend.
            let tail = &mut cur_buf[..n_cur];
            if sink.process(tail, gain, ctx).is_err() {
                return CrossfadeOutcome::Stopped;
            }
            advance_position(total_samples, n_cur, samples_per_second, ctx);
            requeue_next(next_decoder, next_gain, ctx);
            return CrossfadeOutcome::Abandoned {
                next_too_short: true,
            };
        }

        let progress = (overlap_done as f32 / window.max(1) as f32).clamp(0.0, 1.0);
        let (g_out, g_in) = crossfade::equal_power_gains(progress);

        // An incoming track that ends mid-chunk leaves `n_cur - n_next`
        // outgoing samples with nothing to blend: they still play.
        let chunk = &mut cur_buf[..n_cur];
        blend_chunk(
            chunk,
            &next_buf[..n_next],
            gain * g_out,
            next_gain * g_in,
            gain,
        );
        if sink.finish(chunk, ctx).is_err() {
            return CrossfadeOutcome::Stopped;
        }

        overlap_done += n_next as u64;
        next_played += n_next as u64;
        // Position keeps tracking the OUTGOING track's sample count during
        // the blend — the UI's "current track" identity only switches once
        // `Transitioned` is returned, matching where `track_finished` flips.
        // The outgoing decoder consumed `n_cur` samples this pass.
        advance_position(total_samples, n_cur, samples_per_second, ctx);
    }
}

/// Blend one chunk of the outgoing track (`cur`) with the incoming one
/// (`next`, never longer than `cur`): the overlapping prefix is mixed with
/// the two fade gains, any remainder of `cur` is the outgoing track alone
/// at `tail_gain`.
pub(super) fn blend_chunk(
    cur: &mut [f32],
    next: &[f32],
    cur_gain: f32,
    next_gain: f32,
    tail_gain: f32,
) {
    let (blended, tail) = cur.split_at_mut(next.len());
    crossfade::mix_into(blended, next, cur_gain, next_gain);
    for s in tail {
        *s *= tail_gain;
    }
}
