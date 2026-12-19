// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reconnecting a live radio stream that dropped.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;

use playcore::decoder::{AudioFormat as DecoderFormat, SymphoniaDecoder};

use super::context::*;
use super::source::*;

/// Maximum consecutive reconnect attempts for a live radio stream hiccup
/// (transient network drop, server-side reset) before giving up and
/// letting the track be treated as genuinely finished — see `LiveRetry`
/// and `reconnect_live`.
pub(super) const MAX_LIVE_RECONNECT_ATTEMPTS: u32 = 5;

/// Reconnect ingredients captured from a `PlaySource::LiveStream` before it
/// is consumed opening the initial connection. Internet radio has no
/// concept of "the track ended" — a bare EOS or IO error almost always
/// means the TCP connection dropped, not that playback should stop, so
/// `run_pcm` uses this to transparently re-`GET` the same URL instead of
/// surfacing the drop as "finished" (see `try_reconnect`). Cheap to clone:
/// `client` is a `crate::http::blocking::Client`, itself just a handle to a
/// shared connection pool.
#[derive(Clone)]
pub(super) struct LiveRetry {
    pub(super) url: String,
    pub(super) client: crate::http::blocking::Client,
    pub(super) hint_extension: Option<String>,
    pub(super) icy_title: Arc<Mutex<Option<String>>>,
}

pub(super) fn live_retry_from_source(source: &PlaySource) -> Option<LiveRetry> {
    match source {
        PlaySource::LiveStream {
            url,
            client,
            hint_extension,
            icy_title,
        } => Some(LiveRetry {
            url: url.clone(),
            client: client.clone(),
            hint_extension: hint_extension.clone(),
            icy_title: Arc::clone(icy_title),
        }),
        PlaySource::LocalFile(_) | PlaySource::Reader { .. } => None,
    }
}

/// Mirrors `live_retry_from_source`, but for the value the playback thread
/// is actually started with (a `ThreadStart::Ready` local file never needs
/// reconnect ingredients — it can't be a live stream).
pub(super) fn live_retry_from_start(start: &ThreadStart) -> Option<LiveRetry> {
    match start {
        ThreadStart::Pending(source) => live_retry_from_source(source),
        ThreadStart::Ready(_) => None,
    }
}

/// Re-establish a live stream's HTTP connection after a hiccup, retrying
/// with a short, capped backoff up to `MAX_LIVE_RECONNECT_ATTEMPTS` times.
/// Bails out immediately (returning `None`) if `stop()` is requested
/// mid-retry — including mid-backoff-sleep — so the user's Stop is never
/// delayed by a reconnect loop. Also returns `None` once every attempt is
/// exhausted, at which point the caller falls back to treating the stream
/// as genuinely finished.
pub(super) fn reconnect_live(retry: &LiveRetry, ctx: &ThreadContext) -> Option<SymphoniaDecoder> {
    for attempt in 1..=MAX_LIVE_RECONNECT_ATTEMPTS {
        if ctx.stop_flag.load(Ordering::Acquire) {
            return None;
        }
        let source = PlaySource::LiveStream {
            url: retry.url.clone(),
            client: retry.client.clone(),
            hint_extension: retry.hint_extension.clone(),
            icy_title: Arc::clone(&retry.icy_title),
        };
        match source.open_decoder(&ctx.stop_flag, ctx.gapless.load(Ordering::Acquire)) {
            Ok(decoder) => {
                tracing::info!("live stream reconnected after a hiccup (attempt {attempt})");
                return Some(decoder);
            }
            Err(e) => {
                tracing::warn!(
                    "live stream reconnect attempt {attempt}/{MAX_LIVE_RECONNECT_ATTEMPTS} failed: {e}"
                );
                if attempt == MAX_LIVE_RECONNECT_ATTEMPTS {
                    break;
                }
                // Capped linear backoff, polled in small steps so a
                // `stop()` fired mid-wait still takes effect promptly.
                let backoff =
                    Duration::from_millis(300 * u64::from(attempt)).min(Duration::from_secs(3));
                let deadline = web_time::Instant::now() + backoff;
                while web_time::Instant::now() < deadline {
                    if ctx.stop_flag.load(Ordering::Acquire) {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    }
    tracing::error!(
        "live stream reconnect exhausted {MAX_LIVE_RECONNECT_ATTEMPTS} attempts, giving up"
    );
    None
}

/// What `try_reconnect` found on success — mirrors the two shapes
/// `run_pcm`'s existing gapless-advance handling already knows how to deal
/// with: continue in place when the reconnected stream's format matches
/// the currently-open output, or hand back a decoder for the caller to
/// rebuild the output around when it doesn't.
pub(super) enum ReconnectOutcome {
    SameFormat(SymphoniaDecoder),
    FormatChanged(SymphoniaDecoder, f32),
}

/// Attempts a live-stream reconnect via `reconnect_live`, if `live_retry`
/// carries any (i.e. the current source actually is a live stream).
/// Returns `None` when there's nothing to reconnect (not a live stream) or
/// every attempt failed — either way, the caller should fall back to its
/// original "really done" behavior.
pub(super) fn try_reconnect(
    live_retry: Option<&LiveRetry>,
    format: DecoderFormat,
    gain: f32,
    ctx: &ThreadContext,
) -> Option<ReconnectOutcome> {
    let retry = live_retry?;
    let decoder = reconnect_live(retry, ctx)?;
    if !decoder.is_dsd() && decoder.format() == format {
        Some(ReconnectOutcome::SameFormat(decoder))
    } else {
        Some(ReconnectOutcome::FormatChanged(decoder, gain))
    }
}
