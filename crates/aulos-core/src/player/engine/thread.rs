// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The playback thread: entry point and the per-track loop dispatch.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use playcore::decoder::SymphoniaDecoder;
use playcore::dsd::{dsd_output_target_rate, select_dsd_pcm_rate};

use super::context::*;
use super::cpal_utils;
use super::dsd_loop::*;
use super::lookahead::*;
use super::output::CpalOutput;
use super::pcm_loop::*;
use super::playback_engine::*;
use super::source::*;

// ---------------------------------------------------------------------------
// Playback thread
// ---------------------------------------------------------------------------

/// How long a new playback thread waits for the threads it replaces to let
/// go of the audio device. A predecessor stuck in a network read cannot
/// react to its stop flag; it is left behind rather than holding the new
/// track up (the device is shared on every common sound server).
pub(super) const PREDECESSOR_JOIN_TIMEOUT: Duration = Duration::from_secs(3);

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
    // hiccup reconnect (a live stream) or resume (a streamed track) instead
    // of the track being treated as finished. Replaced whenever playback
    // moves on to another decoder, with that track's own ingredients.
    let mut retry = start_retry(&start);

    let opened = resolve_start(start, &ctx.stop_flag, ctx.gapless.load(Ordering::Acquire));

    // Give the predecessor(s) that are fading out a moment to close their
    // stream before ours opens, and reset the shared status they may have
    // touched while winding down.
    if !prev.is_empty() {
        join_bounded(prev, PREDECESSOR_JOIN_TIMEOUT);
        // A predecessor that was stopped without waiting may have reached
        // any of these (even `probing`) while winding down.
        ctx.status.probing.store(true, Ordering::Release);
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
                Ok((encoder, output)) => {
                    match run_dsd(decoder, encoder, output, retry.as_ref(), &command_rx, &ctx) {
                        DsdOutcome::Advance(next) => {
                            let Claimed {
                                decoder: d,
                                gain: g,
                                retry: r,
                                ..
                            } = *next;
                            decoder = d;
                            gain = g;
                            retry = r;
                            continue 'song;
                        }
                        DsdOutcome::Done => break 'song,
                    }
                }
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
            retry.as_ref(),
            &command_rx,
            &ctx,
        ) {
            PcmOutcome::Advance(next) => {
                let Claimed {
                    decoder: d,
                    gain: g,
                    retry: r,
                    ..
                } = *next;
                decoder = d;
                gain = g;
                retry = r;
                continue 'song;
            }
            PcmOutcome::Done => break 'song,
        }
    }

    // A thread that was told to stop reports nothing. One that ended
    // without saying why simply ran out of tracks; one that died on a
    // failure already reported it (see `ThreadContext::report_failure`), so
    // the player does not skip on to a track that would hit the same fault.
    if !ctx.events.is_terminal() {
        ctx.events.ended();
    }
}

/// The reconnect ingredients of the source a thread starts with.
fn start_retry(start: &ThreadStart) -> Option<PlaySource> {
    match start {
        ThreadStart::Pending(source) => source.reopenable(),
        // A local file never needs reconnect ingredients.
        ThreadStart::Ready(_) => None,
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
