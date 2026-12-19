// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The playback thread: entry point and the per-track loop dispatch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;

use playcore::decoder::SymphoniaDecoder;
use playcore::dsd::{dsd_output_target_rate, select_dsd_pcm_rate};

use super::context::*;
use super::cpal_utils;
use super::dsd_loop::*;
use super::live::*;
use super::output::CpalOutput;
use super::pcm_loop::*;

// ---------------------------------------------------------------------------
// Playback thread
// ---------------------------------------------------------------------------

/// Entry point run on the dedicated playback thread. Owns the decoder(s) for
/// the whole remaining lifetime of the queue: `'song` loops once per track,
/// only exiting on `stop()` or true end-of-queue (no pending track at EOS).
pub(super) fn playback_thread_main(
    start: ThreadStart,
    replay_gain_db: Option<f32>,
    command_rx: Receiver<EngineCommand>,
    ctx: ThreadContext,
    prev: Vec<thread::JoinHandle<()>>,
) {
    // Captured before `resolve_start` consumes `start`: lets a network
    // hiccup on a live radio stream reconnect instead of the track being
    // treated as finished. Cleared the moment playback moves to a
    // genuinely different decoder (`Advance`, from either path below) —
    // see `run_pcm`'s own (finer-grained, in-place) handling for hiccups
    // that don't require leaving this function at all.
    let mut live_retry = live_retry_from_start(&start);

    let opened = resolve_start(start, &ctx.stop_flag, ctx.gapless.load(Ordering::Acquire));

    // Wait for the predecessor(s) that are fading out; only after they have
    // closed their stream is it safe to open ours and to reset the shared
    // status they may have touched while winding down.
    if !prev.is_empty() {
        for handle in prev {
            let _ = handle.join();
        }
        // A predecessor that was stopped without waiting may have reached
        // any of these (even `probing`) while winding down.
        ctx.status.probing.store(true, Ordering::Release);
        ctx.status.track_finished.store(false, Ordering::Release);
        ctx.status.queue_exhausted.store(false, Ordering::Release);
        ctx.status.position_nanos.store(0, Ordering::Release);
    }

    let mut decoder = match opened {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("failed to open audio source: {e}");
            // Reported like an output failure (the player stops and shows
            // the notice) instead of silently advancing; Next/Previous or
            // picking a track still moves on, so the queue is not stalled.
            ctx.report_failure(format!("failed to open audio source: {e}"));
            return;
        }
    };
    let mut gain = replay_gain_linear(replay_gain_db);

    'song: loop {
        if ctx.stop_flag.load(Ordering::Acquire) {
            break 'song;
        }

        // DSD/DoP decision tree (report §5): attempt DoP first; on failure,
        // fall back to DSD-to-PCM conversion and fall through to the PCM
        // path below. This check runs fresh for every decoder we advance
        // to, so a gapless/crossfade transition between a DSD and a PCM
        // track (in either direction) is handled correctly.
        let mut dsd_target_rate = None;
        if decoder.is_dsd() {
            match try_dop(&decoder) {
                Ok((encoder, output)) => match run_dsd(decoder, encoder, output, &command_rx, &ctx)
                {
                    DsdOutcome::Advance(next_decoder, next_gain) => {
                        decoder = *next_decoder;
                        gain = next_gain;
                        live_retry = None;
                        continue 'song;
                    }
                    DsdOutcome::Done => break 'song,
                },
                Err(e) => {
                    tracing::warn!("DoP unavailable ({e}); falling back to DSD-to-PCM conversion");
                    let device_rate = CpalOutput::default_output_rate().unwrap_or(48_000);
                    let decode_rate = select_dsd_pcm_rate(device_rate, CpalOutput::supports_rate);
                    if let Err(e) = decoder.enable_pcm_conversion(decode_rate) {
                        tracing::error!("DSD-to-PCM conversion fallback failed: {e}");
                        // `probing` only clears in the run loops and in
                        // `report_failure`: without this the player would
                        // sit in "playing" at position zero forever.
                        ctx.report_failure(format!("DSD-to-PCM conversion failed: {e}"));
                        break 'song;
                    }
                    let native_ok = cpal_utils::output_device_configured()
                        && CpalOutput::supports_rate(decode_rate);
                    dsd_target_rate = dsd_output_target_rate(decode_rate, device_rate, native_ok);
                }
            }
        }

        match run_pcm(
            decoder,
            gain,
            dsd_target_rate,
            live_retry.as_ref(),
            &command_rx,
            &ctx,
        ) {
            PcmOutcome::Advance(next_decoder, next_gain) => {
                decoder = *next_decoder;
                gain = next_gain;
                live_retry = None;
                continue 'song;
            }
            PcmOutcome::Done => break 'song,
        }
    }

    // A thread that was told to stop must not flag "queue exhausted" for
    // whatever `play()`/`stop()` set the shared status up for since. One
    // that died on an output failure did not run out of queue either: it
    // reports the failure (see `ThreadContext::report_failure`) instead of
    // letting the player skip on to the next track.
    if !ctx.stop_flag.load(Ordering::Acquire) && !ctx.status.failed.load(Ordering::Acquire) {
        ctx.status.queue_exhausted.store(true, Ordering::Release);
    }
}

pub(super) fn resolve_start(
    start: ThreadStart,
    stop: &Arc<AtomicBool>,
    gapless: bool,
) -> Result<SymphoniaDecoder> {
    match start {
        ThreadStart::Ready(decoder) => Ok(decoder),
        ThreadStart::Pending(source) => source.open_decoder(stop, gapless),
    }
}
