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
//! Mirrors the hot-loop *shape* of `~/M0Rf30/rmpd`'s
//! `rmpd-player/src/engine.rs` — see `local://rmpd_player_report.md`
//! (sections 2, 5, 6, 7) for the full architecture this is based on — with
//! one deliberate simplification per that report's §9: rmpd's decode
//! thread → `MultiOutput` worker → `CpalOutput`-internal-channel double hop
//! collapses to a single hop here, since aulos only ever has one output.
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

use std::num::NonZero;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;
use web_time::Instant;

use parking_lot::Mutex;
use symphonia::core::codecs::audio::{BitOrder, ChannelDataLayout};

use playcore::convert::db_to_linear;
use playcore::crossfade;
use playcore::decoder::{AudioFormat as DecoderFormat, DecoderOptions, Hint, SymphoniaDecoder};
use playcore::dsd::{DopEncoder, dsd_output_target_rate, select_dsd_pcm_rate};
use playcore::fade::{FadeControl, MAX_FADE_SECS};
use playcore::filter::AudioFilter;
use playcore::range::{Options as RangeOptions, RangeReader};
use playcore::resample::ResamplerQuality;
use playcore::source::ReadSeekSource;

use super::cpal_utils;
use super::dop_output::DopOutput;
use super::output::{
    AudioFormat as OutputFormat, CpalOutput, DEVICE_LOST_MESSAGE, DEVICE_STALLED_MESSAGE,
    sleep_unless_stopped,
};
use crate::player::backend::PlayerError;
use crate::player::eq_source::{EqFilter, SharedCoeffs};
use crate::player::icy_reader::IcyStrippingReader;
#[cfg(feature = "visualizer")]
use crate::player::pcm::PcmBuffer;
use crate::player::range_fetch::ClientFetch;

pub type Result<T, E = PlayerError> = std::result::Result<T, E>;

/// Interleaved `f32` samples decoded per chunk (matches rmpd's `BUFFER_SIZE`).
const BUFFER_SIZE: usize = 4096;

/// Default output ring-buffer depth in milliseconds (matches rmpd's default;
/// see `CpalOutput::start`'s channel-depth sizing).
const DEFAULT_BUFFER_TIME_MS: u32 = 500;

/// Bytes of a streamed track buffered before it is probed and played, so the
/// first seconds are not at the mercy of the first network hiccup.
const STREAM_PREBUFFER_BYTES: u64 = 128 * 1024;

/// How long that wait may take: a server that sends less in this time (a
/// transcoder slower than real time) plays with what it has.
const STREAM_PREBUFFER_WAIT: Duration = Duration::from_secs(3);

/// Lock-free playback run-state values stored in `Arc<AtomicU8>`.
const RUN_STOPPED: u8 = 0;
const RUN_PLAYING: u8 = 1;
const RUN_PAUSED: u8 = 2;

/// A playable source. `LocalFile` is opened synchronously (a fast header
/// probe) by [`PlaybackEngine::play`] so a bad/missing file surfaces
/// immediately through its `Result`. `Reader` and `LiveStream` carry the
/// *ingredients* for an HTTP connection rather than an already-connected
/// one: constructing a [`RangeReader`]/live response performs a real
/// blocking `GET`, so that connect — and the subsequent format probe —
/// happens on the dedicated playback thread instead of the caller's thread.
/// This is the one deliberate deviation from the shape sketched in the
/// assignment: a pre-built `reader` field would have reintroduced the exact
/// blocking-the-caller problem the old background-thread dance existed to
/// avoid.
pub enum PlaySource {
    LocalFile(PathBuf),
    Reader {
        url: String,
        client: crate::http::blocking::Client,
        hint_extension: Option<String>,
        /// The server sends the body in order while it is still being
        /// produced (an orfd stream): see [`playcore::range::Options`].
        progressive: bool,
    },
    /// An internet radio / Shoutcast-Icecast live stream. `icy_title` is
    /// updated in place from any embedded ICY `StreamTitle` metadata so the
    /// UI can read it back without threading a message through the engine.
    LiveStream {
        url: String,
        client: crate::http::blocking::Client,
        hint_extension: Option<String>,
        icy_title: Arc<Mutex<Option<String>>>,
    },
}

impl PlaySource {
    /// Open the decoder for this source. For `Reader`/`LiveStream`, this is
    /// where the (potentially slow) HTTP connect + probe actually happens.
    fn open_decoder(self, stop: &Arc<AtomicBool>, gapless: bool) -> Result<SymphoniaDecoder> {
        let options = DecoderOptions { gapless };
        match self {
            PlaySource::LocalFile(path) => Ok(SymphoniaDecoder::open(&path, options)?),
            PlaySource::Reader {
                url,
                client,
                hint_extension,
                progressive,
            } => {
                let began = Instant::now();
                let reader = RangeReader::open(
                    url,
                    Arc::new(ClientFetch(client)),
                    Arc::clone(stop),
                    RangeOptions { progressive },
                )
                .map_err(PlayerError)?;
                reader.prebuffer(STREAM_PREBUFFER_BYTES, STREAM_PREBUFFER_WAIT);
                let buffered = began.elapsed();
                let timings = reader.timings();
                let byte_len = reader.probe_length();
                // The caller's extension (the transcoding format, the song's
                // suffix) and the response's own type: with either the probe
                // tries the matching format first instead of every one.
                let mut hint = Hint::new();
                if let Some(extension) = hint_extension.as_deref() {
                    hint.with_extension(extension);
                }
                if let Some(mime) = reader.content_type() {
                    hint.mime_type(&mime);
                }
                let probing = Instant::now();
                let decoder = SymphoniaDecoder::open_source(
                    Box::new(ReadSeekSource::new(reader, byte_len)),
                    hint,
                    options,
                )?;
                tracing::info!(
                    headers_ms = timings.headers.map(|d| d.as_millis()),
                    first_byte_ms = timings.first_byte.map(|d| d.as_millis()),
                    prebuffer_ms = buffered.as_millis(),
                    probe_ms = probing.elapsed().as_millis(),
                    "opened a streamed track"
                );
                Ok(decoder)
            }
            PlaySource::LiveStream {
                url,
                client,
                hint_extension,
                icy_title,
            } => {
                if url
                    .split(['?', '#'])
                    .next()
                    .is_some_and(|p| p.to_ascii_lowercase().ends_with(".m3u8"))
                {
                    let (reader, hint) =
                        crate::player::hls::HlsReader::open(client, &url, Arc::clone(stop))
                            .map_err(PlayerError)?;
                    return Ok(SymphoniaDecoder::open_stream(
                        reader,
                        hint.as_deref(),
                        None,
                        options,
                    )?);
                }
                let response = client
                    .get(&url)
                    .header("Icy-MetaData", "1")
                    .send()
                    .map_err(|e| {
                        PlayerError(format!("Failed to connect to stream: {}", e.without_url()))
                    })?;
                let mime = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .map(|v| v.split(';').next().unwrap_or(v).trim().to_owned());
                let metadata_interval =
                    icy_metadata::IcyHeaders::parse_from_headers(response.headers())
                        .metadata_interval();
                match metadata_interval {
                    Some(interval) => {
                        // `icy_metadata::IcyMetadataReader` (crate 0.6.0) panics
                        // whenever `icy-metaint` exceeds the caller's read-buffer
                        // size — which Symphonia's `MediaSourceStream` (~32 KiB
                        // internal buffer) triggers for any station whose
                        // metaint is bigger than that (e.g. SomaFM's 45000),
                        // a few seconds into playback. See `icy_reader`'s module
                        // docs for the full explanation; this is the direct fix
                        // for "radio streams play for a few seconds and stop".
                        let reader =
                            IcyStrippingReader::new(response, interval.get(), move |metadata| {
                                record_icy_title(&icy_title, metadata.as_ref());
                            });
                        Ok(SymphoniaDecoder::open_stream(
                            reader,
                            hint_extension.as_deref(),
                            mime.as_deref(),
                            options,
                        )?)
                    }
                    None => Ok(SymphoniaDecoder::open_stream(
                        response,
                        hint_extension.as_deref(),
                        mime.as_deref(),
                        options,
                    )?),
                }
            }
        }
    }
}

/// Remember the `StreamTitle` of an ICY metadata block. A block without one
/// leaves the title alone: servers send an empty block (`None`) at every
/// metadata interval and the title only when it changes, so overwriting on
/// each block would wipe the title about a second after it arrived.
fn record_icy_title(slot: &Mutex<Option<String>>, metadata: Option<&icy_metadata::IcyMetadata>) {
    if let Some(title) = metadata.and_then(|m| m.stream_title()) {
        *slot.lock() = Some(title.to_owned());
    }
}

/// Maximum consecutive reconnect attempts for a live radio stream hiccup
/// (transient network drop, server-side reset) before giving up and
/// letting the track be treated as genuinely finished — see `LiveRetry`
/// and `reconnect_live`.
const MAX_LIVE_RECONNECT_ATTEMPTS: u32 = 5;

/// Reconnect ingredients captured from a `PlaySource::LiveStream` before it
/// is consumed opening the initial connection. Internet radio has no
/// concept of "the track ended" — a bare EOS or IO error almost always
/// means the TCP connection dropped, not that playback should stop, so
/// `run_pcm` uses this to transparently re-`GET` the same URL instead of
/// surfacing the drop as "finished" (see `try_reconnect`). Cheap to clone:
/// `client` is a `crate::http::blocking::Client`, itself just a handle to a
/// shared connection pool.
#[derive(Clone)]
struct LiveRetry {
    url: String,
    client: crate::http::blocking::Client,
    hint_extension: Option<String>,
    icy_title: Arc<Mutex<Option<String>>>,
}

fn live_retry_from_source(source: &PlaySource) -> Option<LiveRetry> {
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
fn live_retry_from_start(start: &ThreadStart) -> Option<LiveRetry> {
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
fn reconnect_live(retry: &LiveRetry, ctx: &ThreadContext) -> Option<SymphoniaDecoder> {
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
enum ReconnectOutcome {
    SameFormat(SymphoniaDecoder),
    FormatChanged(SymphoniaDecoder, f32),
}

/// Attempts a live-stream reconnect via `reconnect_live`, if `live_retry`
/// carries any (i.e. the current source actually is a live stream).
/// Returns `None` when there's nothing to reconnect (not a live stream) or
/// every attempt failed — either way, the caller should fall back to its
/// original "really done" behavior.
fn try_reconnect(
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

/// Out-of-band commands sent to the playback thread (mirrors rmpd's
/// `PlaybackCommand`, minus everything but seek — aulos has no CUE ranges).
enum EngineCommand {
    Seek(Duration),
}

/// A track queued via [`PlaybackEngine::queue_next`] for gapless/crossfade
/// look-ahead — mirrors rmpd's `next_song` slot (see the report's §7).
struct PendingTrack {
    source: PendingSource,
    replay_gain_db: Option<f32>,
}

/// How a queued track becomes a decoder at the track boundary.
enum PendingSource {
    /// Not opened yet. A local file is opened on the playback thread when
    /// claimed: a header probe takes milliseconds, which the output buffer
    /// covers, and opening it early would only hold a file handle. A network
    /// source is moved on to [`Self::Opening`] by [`start_pending_open`] once
    /// the current track nears its end, and is opened on the spot only if it
    /// is claimed before that (a skip, a short track).
    Lazy(PlaySource),
    /// Being opened on a helper thread, so the boundary only claims the
    /// result instead of waiting on an HTTP connect + probe. Dropping the
    /// receiver (slot cleared, replaced, stop, engine drop) makes the
    /// helper's `send` fail once its open returns, which drops the decoder
    /// and with it the connection; nothing waits on the helper.
    Opening(std::sync::mpsc::Receiver<Result<SymphoniaDecoder>>),
    /// Already open and rewound to the start: a look-ahead that a
    /// crossfade claimed and then abandoned, handed back so the gapless
    /// advance at end-of-stream still finds it.
    Opened(Box<SymphoniaDecoder>),
    /// A look-ahead a crossfade claimed but could not open, left in the
    /// slot so the end-of-stream claim reports it (and so a re-queue from
    /// the controlling side replaces it like any other look-ahead).
    Failed(String),
}

impl PendingSource {
    /// Whether this is a network source whose open [`Self::start_opening`]
    /// can begin ahead of the boundary.
    fn is_remote(&self) -> bool {
        matches!(self, Self::Lazy(source) if !matches!(source, PlaySource::LocalFile(_)))
    }

    /// Begin opening a network source on a helper thread; anything else is
    /// returned unchanged. A failed open stays in the channel and reaches
    /// the claim as an `Err`, like a failed open at the boundary.
    fn start_opening(self, stop: &Arc<AtomicBool>, gapless: bool) -> Self {
        if !self.is_remote() {
            return self;
        }
        let Self::Lazy(source) = self else {
            unreachable!("is_remote holds only for Lazy")
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("aulos-next-open".into())
            .spawn({
                let tx = tx.clone();
                let stop = Arc::clone(stop);
                move || {
                    let began = Instant::now();
                    let result = source.open_decoder(&stop, gapless);
                    tracing::debug!(
                        elapsed_ms = began.elapsed().as_millis(),
                        ok = result.is_ok(),
                        "pre-opened the next streamed track"
                    );
                    let _ = tx.send(result);
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("cannot spawn next-track opener: {e}");
            drop(tx);
            // The receiver reports a disconnect, i.e. a failed open.
        }
        Self::Opening(rx)
    }

    fn open(self, stop: &Arc<AtomicBool>, gapless: bool) -> Result<SymphoniaDecoder> {
        match self {
            Self::Lazy(source) => {
                if !matches!(source, PlaySource::LocalFile(_)) {
                    tracing::info!("the next streamed track was not pre-opened; opening it now");
                }
                source.open_decoder(stop, gapless)
            }
            Self::Opened(decoder) => Ok(*decoder),
            Self::Failed(message) => Err(PlayerError(message)),
            Self::Opening(rx) => {
                let began = Instant::now();
                let result = loop {
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(result) => break result,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if stop.load(Ordering::Acquire) {
                                break Err(PlayerError("next-track open cancelled".into()));
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                            break Err(PlayerError(
                                "next-track opener ended without a result".into(),
                            ));
                        }
                    }
                };
                let waited = began.elapsed();
                if waited >= SLOW_CLAIM {
                    tracing::info!(
                        waited_ms = waited.as_millis(),
                        "the pre-opened next track was not ready at the boundary"
                    );
                }
                result
            }
        }
    }
}

/// How long before the end of the current track a streamed look-ahead track
/// starts opening (connect, first bytes, format probe), so it is decoded and
/// buffered by the boundary. Covers the 10 s connect timeout, the prebuffer
/// wait and the probe, with room to spare; opening much earlier would only
/// hold a connection and buffered bytes for a track the user may yet skip.
const PRE_OPEN_LEAD_SECS: f64 = 25.0;

/// The crossfade claims the look-ahead this early, so the opening starts
/// that much before the crossfade does.
const PRE_OPEN_CROSSFADE_MARGIN_SECS: f64 = 10.0;

/// A claim that had to wait this long for the opening look-ahead is logged
/// as a gap.
const SLOW_CLAIM: Duration = Duration::from_millis(50);

/// How long before the end of the current track a look-ahead network source
/// starts opening: [`PRE_OPEN_LEAD_SECS`], or earlier when the crossfade
/// claims the look-ahead earlier than that.
fn pre_open_lead_secs(crossfade_secs: f32) -> f64 {
    PRE_OPEN_LEAD_SECS.max(f64::from(crossfade_secs) + PRE_OPEN_CROSSFADE_MARGIN_SECS)
}

/// Whether the look-ahead should start opening: `remaining` seconds are left
/// of the current track, `None` when its length is unknown (then there is no
/// telling when the end comes, so open at once).
fn pre_open_due(remaining_secs: Option<f64>, crossfade_secs: f32) -> bool {
    remaining_secs.is_none_or(|remaining| remaining <= pre_open_lead_secs(crossfade_secs))
}

/// Start opening a queued network look-ahead if the current track is near
/// enough to its end. Called from the playback loops once per iteration: a
/// single atomic load unless a network look-ahead is waiting.
fn start_pending_open(ctx: &ThreadContext, remaining_secs: Option<f64>) {
    if !ctx.status.preopen_waiting.load(Ordering::Acquire) {
        return;
    }
    if !pre_open_due(
        remaining_secs,
        f32::from_bits(ctx.crossfade_bits.load(Ordering::Acquire)),
    ) {
        return;
    }
    let mut slot = ctx.next_track.lock();
    // Under the slot's lock, like the flag's other writer (`queue_next`).
    ctx.status.preopen_waiting.store(false, Ordering::Release);
    if let Some(pending) = slot.take() {
        let PendingTrack {
            source,
            replay_gain_db,
        } = pending;
        let source = source.start_opening(&ctx.stop_flag, ctx.gapless.load(Ordering::Acquire));
        *slot = Some(PendingTrack {
            source,
            replay_gain_db,
        });
    }
}

/// What to run on the freshly spawned playback thread.
enum ThreadStart {
    /// Already open (local files — opened synchronously by `play()`).
    Ready(SymphoniaDecoder),
    /// Opened lazily on the playback thread (HTTP streams).
    Pending(PlaySource),
}

/// Lock-free playback status, readable by the controlling side
/// (`LocalBackend`) without ever touching the hot loop.
#[derive(Default)]
struct SharedStatus {
    /// Nanoseconds of the current track played so far.
    position_nanos: AtomicU64,
    /// Nanoseconds total duration of the current track (0 = unknown).
    duration_nanos: AtomicU64,
    /// `true` between `play()` returning and the playback thread finishing
    /// its open/probe — generalizes the pre-engine backend's HTTP-only
    /// `loading` flag to both source kinds (for local files this window is
    /// a header-probe's worth of time; for HTTP it is a real network RTT).
    probing: AtomicBool,
    /// Set by the playback thread whenever it crosses a track boundary
    /// (gapless/crossfade-advanced, or truly exhausted) — mirrors the old
    /// `TrackBoundarySource`'s shared flag. A pulse: consumed by
    /// `is_finished()`, and cleared by `play()`/`stop()`.
    track_finished: AtomicBool,
    /// Set once the playback thread has permanently stopped because the
    /// whole queue is exhausted (no pending track at the final EOS).
    /// Fallback for `is_finished()`, analogous to the old backend's
    /// `sink.empty()` check. An output failure does NOT set it: see
    /// [`Self::failed`].
    queue_exhausted: AtomicBool,
    /// Set when the playback thread stopped because the output failed (the
    /// device was lost, or no output could be opened). Not end-of-queue:
    /// `is_finished()` stays `false` so the player does not advance to a
    /// track that would hit the same dead output. Sticky until
    /// `play()`/`stop()`; the message is handed out once by
    /// [`PlaybackEngine::take_failure`].
    failed: AtomicBool,
    failure: Mutex<Option<String>>,
    /// A network look-ahead is queued and not yet opening: the playback
    /// loops watch for the moment to start it (see [`start_pending_open`]).
    /// Written under the look-ahead slot's lock, by `queue_next` and by the
    /// playback thread, so neither overwrites the other's news.
    preopen_waiting: AtomicBool,
}

impl SharedStatus {
    fn reset_for_play(&self) {
        self.probing.store(true, Ordering::Release);
        self.preopen_waiting.store(false, Ordering::Release);
        self.track_finished.store(false, Ordering::Release);
        self.queue_exhausted.store(false, Ordering::Release);
        self.clear_failure();
        self.position_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    fn reset_for_stop(&self) {
        self.probing.store(false, Ordering::Release);
        self.preopen_waiting.store(false, Ordering::Release);
        self.track_finished.store(false, Ordering::Release);
        self.queue_exhausted.store(false, Ordering::Release);
        self.clear_failure();
        self.position_nanos.store(0, Ordering::Release);
        self.duration_nanos.store(0, Ordering::Release);
    }

    fn clear_failure(&self) {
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
struct ThreadContext {
    run_state: Arc<AtomicU8>,
    stop_flag: Arc<AtomicBool>,
    volume: Arc<AtomicU8>,
    eq_coeffs: SharedCoeffs,
    eq_bypass: Arc<AtomicBool>,
    /// `f32` crossfade seconds, bit-packed for lock-free reads.
    crossfade_bits: Arc<AtomicU32>,
    /// Whether decoders trim encoder delay/padding (the user's gapless
    /// setting); read when a decoder is opened.
    gapless: Arc<AtomicBool>,
    next_track: Arc<Mutex<Option<PendingTrack>>>,
    status: Arc<SharedStatus>,
    /// Fade in/out ramp control shared with the output's device callback.
    fade: Arc<FadeControl>,
    /// Set (together with `stop_flag`) when this thread should fade out
    /// before closing its stream — see `PlaybackEngine::retire`.
    graceful_stop: Arc<AtomicBool>,
    #[cfg(feature = "visualizer")]
    pcm_buffer: Arc<Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>,
}

impl ThreadContext {
    /// Record that this thread is stopping because the output failed. The
    /// end of the thread then leaves `queue_exhausted` unset, so the player
    /// reports `message` instead of advancing to the next track. Ignored
    /// once this thread was told to stop: a write that failed during a
    /// teardown is not a failure. The flag is checked under the status lock
    /// that `play()`/`stop()` also take when clearing, so a thread being
    /// replaced can never leave its failure behind for the next one.
    fn report_failure(&self, message: impl Into<String>) {
        let mut slot = self.status.failure.lock();
        if self.stop_flag.load(Ordering::Acquire) {
            return;
        }
        *slot = Some(message.into());
        self.status.failed.store(true, Ordering::Release);
        self.status.probing.store(false, Ordering::Release);
    }
}

/// Playback engine: owns the dedicated decode/output thread and the shared
/// state the controlling side (`LocalBackend`) reads/writes without ever
/// blocking the hot loop.
pub struct PlaybackEngine {
    run_state: Arc<AtomicU8>,
    stop_flag: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    command_tx: Option<mpsc::Sender<EngineCommand>>,
    volume: Arc<AtomicU8>,
    eq_coeffs: SharedCoeffs,
    eq_bypass: Arc<AtomicBool>,
    crossfade_bits: Arc<AtomicU32>,
    /// Whether decoders trim encoder delay/padding (the user's gapless
    /// setting); read when a decoder is opened.
    gapless: Arc<AtomicBool>,
    next_track: Arc<Mutex<Option<PendingTrack>>>,
    status: Arc<SharedStatus>,
    fade: Arc<FadeControl>,
    graceful_stop: Arc<AtomicBool>,
    /// Threads told to stop (some fading out) that may still be running;
    /// joined by the next playback thread (or, bounded, on drop) so
    /// `stop()`/`play()` never block the UI thread for the duration of a
    /// fade or a stalled network read.
    retiring: Vec<thread::JoinHandle<()>>,
    #[cfg(feature = "visualizer")]
    pcm_buffer: Arc<Mutex<Option<Arc<std::sync::Mutex<PcmBuffer>>>>>,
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
            #[cfg(feature = "visualizer")]
            pcm_buffer: Arc::new(Mutex::new(None)),
        }
    }

    fn context(&self) -> ThreadContext {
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
    fn retire(&mut self, graceful: bool) -> Vec<thread::JoinHandle<()>> {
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
        self.run_state.store(RUN_STOPPED, Ordering::Release);
        *self.next_track.lock() = None;
        self.status.reset_for_stop();
    }

    /// Seek to `position` in the current track. Fire-and-forget: the
    /// playback thread applies it within one decode chunk, mirroring rmpd's
    /// non-blocking `PlaybackCommand::Seek`.
    pub fn seek(&self, position: Duration) -> Result<()> {
        match &self.command_tx {
            Some(tx) => tx
                .send(EngineCommand::Seek(position))
                .map_err(|_| PlayerError("playback thread is not running".to_owned())),
            None => Err(PlayerError("no active playback".to_owned())),
        }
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
    pub fn queue_next(&self, source: PlaySource, replay_gain_db: Option<f32>) {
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
        });
        // `track_finished` is deliberately left alone: queuing a look-ahead
        // does not invalidate a boundary the playback thread just crossed,
        // and clearing it here would swallow that advance (the caller
        // queues the next look-ahead precisely while handling it). The flag
        // is consumed by [`Self::is_finished`] instead.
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

    /// Current playback position within the current track. Zero while the
    /// playback thread is still opening/probing the source.
    pub fn position(&self) -> Duration {
        if self.status.probing.load(Ordering::Acquire) {
            return Duration::ZERO;
        }
        Duration::from_nanos(self.status.position_nanos.load(Ordering::Acquire))
    }

    /// Duration of the current track. Zero while unknown (still probing, or
    /// a stream with no reported length, e.g. internet radio).
    pub fn duration(&self) -> Duration {
        Duration::from_nanos(self.status.duration_nanos.load(Ordering::Acquire))
    }

    /// Whether the current track has finished — a boundary was crossed
    /// (gapless/crossfade-advanced or truly ended) since the last `play()`.
    /// Always `false` while still probing.
    ///
    /// A gapless/crossfade boundary is a pulse: reading it clears it, so the
    /// caller advances once per boundary. A truly exhausted queue stays
    /// reported until the next `play()`/`stop()`.
    pub fn is_finished(&self) -> bool {
        if self.status.probing.load(Ordering::Acquire) {
            return false;
        }
        self.status.track_finished.swap(false, Ordering::AcqRel)
            || self.status.queue_exhausted.load(Ordering::Acquire)
    }

    /// Why the playback thread stopped on an output failure (device lost,
    /// no output could be opened), once. Such a stop is deliberately not
    /// reported by [`Self::is_finished`]: the queue did not run out, and
    /// advancing would only hit the same dead output on every track. The
    /// caller reports the message and stops the engine.
    pub fn take_failure(&self) -> Option<String> {
        self.status.failure.lock().take()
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
fn join_bounded(handles: Vec<thread::JoinHandle<()>>, timeout: Duration) {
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

// ---------------------------------------------------------------------------
// Playback thread
// ---------------------------------------------------------------------------

/// Entry point run on the dedicated playback thread. Owns the decoder(s) for
/// the whole remaining lifetime of the queue: `'song` loops once per track,
/// only exiting on `stop()` or true end-of-queue (no pending track at EOS).
fn playback_thread_main(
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

fn resolve_start(
    start: ThreadStart,
    stop: &Arc<AtomicBool>,
    gapless: bool,
) -> Result<SymphoniaDecoder> {
    match start {
        ThreadStart::Ready(decoder) => Ok(decoder),
        ThreadStart::Pending(source) => source.open_decoder(stop, gapless),
    }
}

/// Take the look-ahead track out of its slot. A function of its own so the
/// slot's lock is released before the caller opens the track (an HTTP
/// connect + probe, blocking the controlling side's `queue_next` and
/// `clear_next` meanwhile) or runs a crossfade, and so that
/// [`requeue_next`], which locks the slot again, cannot self-deadlock: a
/// guard held in a `let` chain or an `if let` scrutinee lives for the whole
/// block.
fn claim_next(ctx: &ThreadContext) -> Option<PendingTrack> {
    ctx.next_track.lock().take()
}

/// Open a claimed look-ahead track's decoder, computing its linear gain.
/// The caller decides what a failed open means: the track was claimed, so
/// the controlling side already counts it as the one playing next.
fn open_pending(
    pending: PendingTrack,
    stop: &Arc<AtomicBool>,
    gapless: bool,
) -> Result<(SymphoniaDecoder, f32)> {
    let gain = replay_gain_linear(pending.replay_gain_db);
    match pending.source.open(stop, gapless) {
        Ok(decoder) => Ok((decoder, gain)),
        Err(e) => {
            tracing::warn!("failed to open pre-queued next track: {e}");
            Err(e)
        }
    }
}

/// The message for a pre-queued track that could not be opened.
fn next_track_failure(e: &PlayerError) -> String {
    format!("Cannot play the next track: {e}")
}

/// Build the DoP encoder + output from the decoder's own reported DSD
/// metadata. Building and starting the stream here means any failure (no
/// compatible hardware, device busy) surfaces as an `Err` so the caller can
/// cleanly fall back to DSD-to-PCM conversion. Mirrors rmpd's `setup_dop`.
fn try_dop(decoder: &SymphoniaDecoder) -> Result<(DopEncoder, DopOutput)> {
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

enum DsdOutcome {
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
fn run_dsd(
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
const MAX_DOP_WRITE_TIMEOUTS: u32 = 10;

/// Counts consecutive timed-out DoP writes.
#[derive(Default)]
struct WriteStalls(u32);

impl WriteStalls {
    /// Count one more timeout; `true` once the device counts as stalled.
    fn record_timeout(&mut self) -> bool {
        self.0 += 1;
        self.0 >= MAX_DOP_WRITE_TIMEOUTS
    }

    fn reset(&mut self) {
        self.0 = 0;
    }
}

// ---------------------------------------------------------------------------
// PCM path — ReplayGain → EQ → output (volume in the callback), with gapless/crossfade
// ---------------------------------------------------------------------------

enum PcmOutcome {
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
struct PcmSink {
    eq: EqFilter,
    output: CpalOutput,
    paused: bool,
    fade: Arc<FadeControl>,
    stop_flag: Arc<AtomicBool>,
    graceful_stop: Arc<AtomicBool>,
    /// While a fade-out ahead of a pause is running: when the stream is
    /// really paused (the fade has reached silence).
    pause_fade_until: Option<Instant>,
}

impl PcmSink {
    fn new(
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
    fn finish(&mut self, buf: &mut [f32], ctx: &ThreadContext) -> Result<()> {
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
    fn device_lost(&self, ctx: &ThreadContext) -> bool {
        if !self.output.device_failed() {
            return false;
        }
        tracing::error!("{DEVICE_LOST_MESSAGE}; stopping playback");
        ctx.report_failure(DEVICE_LOST_MESSAGE);
        true
    }

    /// Discard the buffered output audio so a seek is audible at once.
    fn flush(&mut self) {
        self.output.flush();
    }

    /// Apply ReplayGain, then EQ/write via [`Self::finish`].
    fn process(&mut self, buf: &mut [f32], gain: f32, ctx: &ThreadContext) -> Result<()> {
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
    fn poll_pause(&mut self, ctx: &ThreadContext) -> bool {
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
    fn stop(&mut self) {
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
const MAX_OUTPUT_REBUILDS: u32 = 3;

/// A reopen budget that refills once this long passes without a rebuild.
const REBUILD_WINDOW: Duration = Duration::from_secs(60);

/// Pause between dropping a failed output and opening its replacement, so
/// the sound server can finish tearing the dead stream down.
const REBUILD_SETTLE: Duration = Duration::from_millis(250);

/// Bounds how often a failing output is reopened: a stream that dies once
/// (a PipeWire/Pulse ALSA plugin stream erroring on a track change) is
/// replaced and playback goes on; one that keeps dying is given up on.
struct RebuildBudget {
    used: u32,
    last: Option<Instant>,
}

impl RebuildBudget {
    fn new() -> Self {
        Self {
            used: 0,
            last: None,
        }
    }

    /// Spend one rebuild; `false` once the budget is exhausted.
    fn take(&mut self) -> bool {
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
fn rebuild_sink(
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
fn run_pcm(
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

enum CrossfadeOutcome {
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
fn run_crossfade(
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
fn blend_chunk(cur: &mut [f32], next: &[f32], cur_gain: f32, next_gain: f32, tail_gain: f32) {
    let (blended, tail) = cur.split_at_mut(next.len());
    crossfade::mix_into(blended, next, cur_gain, next_gain);
    for s in tail {
        *s *= tail_gain;
    }
}

/// Count `samples` more played samples of the current track and publish the
/// position.
fn advance_position(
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

/// Leave a failed look-ahead open in the slot (see [`PendingSource::Failed`]),
/// unless the controlling side already queued something else.
fn requeue_failure(error: &PlayerError, ctx: &ThreadContext) {
    let mut slot = ctx.next_track.lock();
    if slot.is_none() {
        *slot = Some(PendingTrack {
            source: PendingSource::Failed(error.0.clone()),
            replay_gain_db: None,
        });
    }
}

/// Hand an incoming crossfade decoder back to the look-ahead slot after the
/// blend was abandoned, rewound to its start, so the gapless advance at
/// end-of-stream still finds it. Skipped when the decoder cannot be rewound
/// or the controlling side already queued something else.
fn requeue_next(mut next_decoder: SymphoniaDecoder, next_gain: f32, ctx: &ThreadContext) {
    if let Err(e) = next_decoder.seek(0.0) {
        tracing::warn!("cannot rewind abandoned crossfade track; dropping it: {e}");
        return;
    }
    let mut slot = ctx.next_track.lock();
    if slot.is_none() {
        *slot = Some(PendingTrack {
            source: PendingSource::Opened(Box::new(next_decoder)),
            replay_gain_db: Some(20.0 * next_gain.max(f32::MIN_POSITIVE).log10()),
        });
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Seek the decoder and move the reported position; `false` (and no position
/// change) when the decoder cannot seek, so callers keep the buffered audio.
fn apply_seek(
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
fn units_to_nanos(units: u64, units_per_second: u64) -> u64 {
    if units_per_second == 0 {
        return 0;
    }
    (u128::from(units) * 1_000_000_000u128 / u128::from(units_per_second)) as u64
}

/// The largest ReplayGain adjustment (either way, dB) the engine applies.
/// Tags are untrusted input: without a bound a malformed value would be a
/// full-scale blast.
const MAX_REPLAY_GAIN_DB: f32 = 30.0;

/// The linear multiplier for a ReplayGain adjustment in dB: none or a
/// non-finite value (a `nan`/`inf` tag) means 0 dB, anything else is clamped
/// to ±[`MAX_REPLAY_GAIN_DB`].
fn replay_gain_linear(db: Option<f32>) -> f32 {
    match db {
        Some(db) if db.is_finite() => {
            db_to_linear(db.clamp(-MAX_REPLAY_GAIN_DB, MAX_REPLAY_GAIN_DB))
        }
        _ => 1.0,
    }
}

fn secs_to_nanos(secs: Option<f64>) -> u64 {
    secs.map(|s| (s.max(0.0) * 1_000_000_000.0) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::eq_source::new_shared_coeffs;

    fn idle_engine() -> PlaybackEngine {
        PlaybackEngine::new(new_shared_coeffs(), Arc::new(AtomicBool::new(true)))
    }

    /// A short mono 16-bit WAV in the temp dir; unique per `name` and process.
    fn test_wav(name: &str, frames: u32) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("aulos-engine-{}-{name}.wav", std::process::id()));
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for n in 0..frames {
            writer.write_sample((n % 100) as i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    /// Plays the FLAC of the loopback Soulseek fixture (`scripts/stream-fixture.sh` of orf)
    /// through orfd: the Soulseek provider lists the peer's share, the track's stream is
    /// opened, and the decoder yields frames, also after a seek past what has arrived.
    ///
    /// Needs `ORF_FIXTURE_URL`, `ORF_FIXTURE_KEY`, `ORF_FIXTURE_USER` and `ORF_FIXTURE_FILE`.
    #[test]
    #[ignore = "needs the orf stream fixture (ORF_FIXTURE_*)"]
    fn a_soulseek_stream_through_orfd_decodes_and_seeks() {
        use crate::config::SoulseekConfigEntry;
        use crate::library::TrackSource;
        use crate::provider::MusicProvider as _;
        use crate::provider::soulseek::SoulseekProvider;

        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let file = var("ORF_FIXTURE_FILE");
        let provider = SoulseekProvider::new(SoulseekConfigEntry {
            id: "soulseek-fixture".into(),
            name: "fixture".into(),
            url: var("ORF_FIXTURE_URL"),
            api_key: Some(var("ORF_FIXTURE_KEY")),
            api_key_in_keyring: false,
            users: vec![var("ORF_FIXTURE_USER")],
        });
        let tracks = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(provider.browse_tracks())
            .expect("the peer's share is listed");
        let track = tracks
            .iter()
            .find(|t| t.source_uri.contains(&file))
            .unwrap_or_else(|| panic!("{file} is not shared: {tracks:?}"));

        let TrackSource::HttpStream {
            url,
            format_hint,
            progressive,
            ..
        } = crate::player::resolve_track_source(track)
        else {
            panic!("a Soulseek track plays as an HTTP stream");
        };
        assert!(url.contains("/stream"), "{url}");
        let source = PlaySource::Reader {
            url,
            client: crate::http::blocking_client(),
            hint_extension: format_hint,
            progressive,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut decoder = source.open_decoder(&stop, false).expect("the stream opens");
        let rate = decoder.sample_rate() as usize * usize::from(decoder.channels());
        assert!(rate > 0);

        let mut buffer = vec![0.0_f32; 8192];
        let mut decoded = 0;
        while decoded < rate {
            let n = decoder.read(&mut buffer).expect("decodes");
            assert!(n > 0, "the stream ended after {decoded} samples");
            decoded += n;
        }
        // The fixture is a 440 Hz sine, so the audio is not silence.
        assert!(buffer.iter().any(|s| s.abs() > 0.01));

        decoder.seek(10.0).expect("seeks past the start");
        let n = decoder.read(&mut buffer).expect("decodes after the seek");
        assert!(n > 0);
    }

    #[test]
    fn a_claimed_look_ahead_can_be_handed_back_without_deadlock() {
        // The crossfade abandons by calling `requeue_next`, which locks the
        // slot `claim_next` just emptied; that must work on the same thread.
        let path = test_wav("requeue", 800);
        let engine = idle_engine();
        let ctx = engine.context();
        *ctx.next_track.lock() = Some(PendingTrack {
            source: PendingSource::Lazy(PlaySource::LocalFile(path.clone())),
            replay_gain_db: Some(-6.0),
        });

        let pending = claim_next(&ctx).expect("slot holds the track");
        assert!(ctx.next_track.try_lock().is_some_and(|slot| slot.is_none()));
        let (decoder, gain) = open_pending(pending, &ctx.stop_flag, true).expect("opens");
        requeue_next(decoder, gain, &ctx);

        let slot = ctx.next_track.lock();
        let requeued = slot.as_ref().expect("handed back");
        assert!(matches!(requeued.source, PendingSource::Opened(_)));
        let db = requeued.replay_gain_db.expect("gain kept");
        assert!((db + 6.0).abs() < 0.01, "{db}");
        drop(slot);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_failed_look_ahead_open_is_left_for_the_track_end_to_report() {
        let engine = idle_engine();
        let ctx = engine.context();
        let error = PlayerError("file vanished".into());

        requeue_failure(&error, &ctx);
        let pending = claim_next(&ctx).expect("failure left in the slot");
        let reported = open_pending(pending, &ctx.stop_flag, true)
            .err()
            .expect("fails again");
        assert_eq!(
            next_track_failure(&reported),
            "Cannot play the next track: file vanished"
        );

        // A look-ahead the controlling side queued meanwhile wins.
        let queued = test_wav("kept", 80);
        *ctx.next_track.lock() = Some(PendingTrack {
            source: PendingSource::Lazy(PlaySource::LocalFile(queued.clone())),
            replay_gain_db: None,
        });
        requeue_failure(&error, &ctx);
        let slot = ctx.next_track.lock();
        assert!(matches!(
            slot.as_ref().map(|p| &p.source),
            Some(PendingSource::Lazy(_))
        ));
        drop(slot);
        let _ = std::fs::remove_file(queued);
    }

    #[test]
    fn opening_a_missing_look_ahead_file_fails() {
        let engine = idle_engine();
        let ctx = engine.context();
        let pending = PendingTrack {
            source: PendingSource::Lazy(PlaySource::LocalFile(
                std::env::temp_dir().join("aulos-engine-does-not-exist.wav"),
            )),
            replay_gain_db: None,
        };
        assert!(open_pending(pending, &ctx.stop_flag, true).is_err());
    }

    /// Serves `body` once per connection as `200 OK`, on a loopback port.
    fn serve_bytes(body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/rest/stream?id=1", listener.local_addr().unwrap());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 2048];
                let _ = stream.read(&mut request);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: audio/wav\r\n\
                     Content-Length: {}\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        url
    }

    fn reader_source(url: String) -> PlaySource {
        PlaySource::Reader {
            url,
            client: crate::http::blocking_client(),
            hint_extension: None,
            progressive: false,
        }
    }

    fn slot_source(engine: &PlaybackEngine) -> Option<&'static str> {
        engine.next_track.lock().as_ref().map(|p| match p.source {
            PendingSource::Lazy(_) => "lazy",
            PendingSource::Opening(_) => "opening",
            PendingSource::Opened(_) => "opened",
            PendingSource::Failed(_) => "failed",
        })
    }

    #[test]
    fn the_pre_open_starts_a_fixed_lead_before_the_end() {
        assert!(!pre_open_due(Some(PRE_OPEN_LEAD_SECS + 1.0), 0.0));
        assert!(pre_open_due(Some(PRE_OPEN_LEAD_SECS), 0.0));
        assert!(pre_open_due(Some(3.0), 0.0));
        assert!(pre_open_due(Some(-1.0), 0.0), "past the reported length");
        // A track of unknown length has no telling end: open now.
        assert!(pre_open_due(None, 0.0));
    }

    #[test]
    fn a_long_crossfade_moves_the_pre_open_earlier() {
        // The crossfade claims the look-ahead 30 s out; the open needs room.
        let lead = pre_open_lead_secs(30.0);
        assert_eq!(lead, 30.0 + PRE_OPEN_CROSSFADE_MARGIN_SECS);
        assert!(!pre_open_due(Some(lead + 1.0), 30.0));
        assert!(pre_open_due(Some(lead), 30.0));
        // A short one changes nothing.
        assert_eq!(pre_open_lead_secs(2.0), PRE_OPEN_LEAD_SECS);
    }

    #[test]
    fn a_streamed_look_ahead_opens_when_the_current_track_nears_its_end() {
        let path = test_wav("preopen", 8_000);
        let body = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let engine = idle_engine();
        let ctx = engine.context();

        engine.queue_next(reader_source(serve_bytes(body)), Some(-3.0));
        assert_eq!(slot_source(&engine), Some("lazy"), "no idle connection yet");
        assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

        start_pending_open(&ctx, Some(PRE_OPEN_LEAD_SECS + 60.0));
        assert_eq!(slot_source(&engine), Some("lazy"));
        assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

        start_pending_open(&ctx, Some(PRE_OPEN_LEAD_SECS - 1.0));
        assert_eq!(slot_source(&engine), Some("opening"));
        assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));

        // The claim hands over the decoder the helper opened, whole.
        let pending = claim_next(&ctx).expect("still queued");
        let (decoder, gain) = open_pending(pending, &ctx.stop_flag, true).expect("opens");
        assert_eq!(decoder.duration(), Some(1.0));
        assert!((gain - replay_gain_linear(Some(-3.0))).abs() < 1e-6);
    }

    #[test]
    fn a_failed_early_open_is_reported_at_the_claim() {
        let engine = idle_engine();
        let ctx = engine.context();
        // Nothing listens on port 1: the connect is refused at once.
        engine.queue_next(reader_source("http://127.0.0.1:1/rest/stream".into()), None);
        start_pending_open(&ctx, None);
        assert_eq!(slot_source(&engine), Some("opening"));

        let pending = claim_next(&ctx).expect("still queued");
        let error = open_pending(pending, &ctx.stop_flag, true)
            .err()
            .expect("the open failed");
        assert!(!next_track_failure(&error).is_empty());
        assert!(next_track_failure(&error).starts_with("Cannot play the next track: "));
    }

    #[test]
    fn a_local_look_ahead_is_never_opened_early() {
        let path = test_wav("local-lazy", 800);
        let engine = idle_engine();
        let ctx = engine.context();
        engine.queue_next(PlaySource::LocalFile(path.clone()), None);
        assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));
        start_pending_open(&ctx, None);
        assert_eq!(slot_source(&engine), Some("lazy"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn requeueing_or_clearing_discards_a_pending_early_open() {
        let engine = idle_engine();
        let ctx = engine.context();
        engine.queue_next(reader_source("http://127.0.0.1:1/a".into()), None);
        start_pending_open(&ctx, None);
        assert_eq!(slot_source(&engine), Some("opening"));

        // A new prediction replaces it, and the waiting flag follows it.
        engine.queue_next(reader_source("http://127.0.0.1:1/b".into()), None);
        assert_eq!(slot_source(&engine), Some("lazy"));
        assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

        engine.clear_next();
        assert_eq!(slot_source(&engine), None);
        assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));
        start_pending_open(&ctx, None);
        assert_eq!(slot_source(&engine), None);
    }

    #[test]
    fn replay_gain_is_validated_and_clamped() {
        assert_eq!(replay_gain_linear(None), 1.0);
        assert_eq!(replay_gain_linear(Some(f32::NAN)), 1.0);
        assert_eq!(replay_gain_linear(Some(f32::INFINITY)), 1.0);
        assert_eq!(replay_gain_linear(Some(f32::NEG_INFINITY)), 1.0);
        assert!((replay_gain_linear(Some(-6.0206)) - 0.5).abs() < 1e-3);
        let max = db_to_linear(MAX_REPLAY_GAIN_DB);
        assert_eq!(replay_gain_linear(Some(1.0e30)), max);
        assert_eq!(
            replay_gain_linear(Some(-1.0e30)),
            db_to_linear(-MAX_REPLAY_GAIN_DB)
        );
        assert!(replay_gain_linear(Some(MAX_REPLAY_GAIN_DB)) <= max);
    }

    #[test]
    fn icy_title_survives_empty_metadata_blocks() {
        let slot = Mutex::new(None);
        let title = |raw: &str| raw.parse::<icy_metadata::IcyMetadata>().unwrap();

        record_icy_title(&slot, Some(&title("StreamTitle='Artist - Song';")));
        assert_eq!(slot.lock().as_deref(), Some("Artist - Song"));

        record_icy_title(&slot, None);
        record_icy_title(&slot, Some(&title("StreamUrl='http://x';")));
        assert_eq!(slot.lock().as_deref(), Some("Artist - Song"));

        record_icy_title(&slot, Some(&title("StreamTitle='Next';")));
        assert_eq!(slot.lock().as_deref(), Some("Next"));
    }

    /// A thread standing in for a playback thread stuck on a network read
    /// until `release` fires.
    fn stalled_thread() -> (thread::JoinHandle<()>, mpsc::Sender<()>) {
        let (release, blocked) = mpsc::channel::<()>();
        let handle = thread::spawn(move || {
            let _ = blocked.recv();
        });
        (handle, release)
    }

    #[test]
    fn stop_does_not_wait_for_a_stalled_playback_thread() {
        let mut engine = idle_engine();
        let (handle, release) = stalled_thread();
        engine.thread = Some(handle);

        let started = Instant::now();
        engine.stop();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(engine.retiring.len(), 1, "left to be joined later");
        assert!(engine.thread.is_none());

        // A later stop keeps tracking it until it ends, then forgets it.
        engine.stop();
        assert_eq!(engine.retiring.len(), 1);
        release.send(()).unwrap();
        while !engine.retiring[0].is_finished() {
            thread::sleep(Duration::from_millis(5));
        }
        engine.stop();
        assert!(engine.retiring.is_empty());
    }

    #[test]
    fn join_bounded_gives_up_on_a_stalled_thread() {
        let (stalled, release) = stalled_thread();
        let finished = thread::spawn(|| {});
        let started = Instant::now();
        join_bounded(vec![finished, stalled], Duration::from_millis(100));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(100), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
        release.send(()).unwrap();
    }

    #[test]
    fn blend_chunk_keeps_the_outgoing_samples_the_incoming_track_cannot_cover() {
        let mut cur = [1.0, 1.0, 1.0, 1.0, 1.0];
        blend_chunk(&mut cur, &[2.0, 2.0], 0.5, 0.25, 0.75);
        assert_eq!(cur, [1.0, 1.0, 0.75, 0.75, 0.75]);

        let mut cur = [1.0, 1.0];
        blend_chunk(&mut cur, &[2.0, 4.0], 0.5, 0.25, 0.75);
        assert_eq!(cur, [1.0, 1.5]);
    }

    #[test]
    fn dop_write_stalls_must_be_consecutive() {
        let mut stalls = WriteStalls::default();
        for _ in 0..MAX_DOP_WRITE_TIMEOUTS - 1 {
            assert!(!stalls.record_timeout());
        }
        stalls.reset();
        for _ in 0..MAX_DOP_WRITE_TIMEOUTS - 1 {
            assert!(!stalls.record_timeout());
        }
        assert!(stalls.record_timeout());
    }

    #[test]
    fn output_failure_is_reported_and_is_not_a_finished_track() {
        let engine = idle_engine();
        engine.status.probing.store(true, Ordering::Release);
        engine.context().report_failure("device lost");

        assert!(!engine.is_finished(), "a failure must not auto-advance");
        assert!(!engine.status.queue_exhausted.load(Ordering::Acquire));
        assert!(
            !engine.status.probing.load(Ordering::Acquire),
            "a failed open must not read as still opening"
        );
        assert_eq!(engine.take_failure().as_deref(), Some("device lost"));
        assert_eq!(
            engine.take_failure(),
            None,
            "the message is handed out once"
        );
        assert!(
            engine.status.failed.load(Ordering::Acquire),
            "the thread end still sees the failure after it was taken"
        );
    }

    #[test]
    fn rebuild_budget_allows_a_few_reopens_in_a_row() {
        let mut budget = RebuildBudget::new();
        for _ in 0..MAX_OUTPUT_REBUILDS {
            assert!(budget.take());
        }
        assert!(!budget.take());
    }

    #[test]
    fn a_thread_told_to_stop_reports_no_failure() {
        let engine = idle_engine();
        let ctx = engine.context();
        ctx.stop_flag.store(true, Ordering::Release);
        ctx.report_failure("write failed during teardown");

        assert_eq!(engine.take_failure(), None);
        assert!(!engine.status.failed.load(Ordering::Acquire));
    }

    #[test]
    fn stop_and_play_reset_clear_a_failure() {
        let mut engine = idle_engine();
        engine.context().report_failure("device lost");
        assert!(engine.status.failed.load(Ordering::Acquire));
        engine.stop();
        assert_eq!(engine.take_failure(), None);
        assert!(!engine.status.failed.load(Ordering::Acquire));

        // `stop` raised this thread's stop flag; `play` hands out a fresh one.
        engine.stop_flag = Arc::new(AtomicBool::new(false));
        engine.context().report_failure("device lost");
        assert!(engine.status.failed.load(Ordering::Acquire));
        engine.status.reset_for_play();
        assert_eq!(engine.take_failure(), None);
        assert!(!engine.status.failed.load(Ordering::Acquire));
    }
}
