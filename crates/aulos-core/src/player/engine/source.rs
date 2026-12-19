// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! What the engine plays: [`PlaySource`] and how each kind is opened.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use web_time::Instant;

use parking_lot::Mutex;

use playcore::decoder::{DecoderOptions, Hint, SymphoniaDecoder};
use playcore::range::{Options as RangeOptions, RangeReader};
use playcore::source::ReadSeekSource;

use super::context::*;
use crate::player::backend::PlayerError;
use crate::player::icy_reader::IcyStrippingReader;
use crate::player::range_fetch::ClientFetch;

/// Bytes of a streamed track buffered before it is probed and played, so the
/// first seconds are not at the mercy of the first network hiccup.
pub(super) const STREAM_PREBUFFER_BYTES: u64 = 128 * 1024;

/// How long that wait may take: a server that sends less in this time (a
/// transcoder slower than real time) plays with what it has.
pub(super) const STREAM_PREBUFFER_WAIT: Duration = Duration::from_secs(3);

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
#[derive(Clone)]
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
    /// What to reopen after a network drop: a copy of a streamed source, or
    /// `None` for a local file (nothing to reconnect).
    pub(super) fn reopenable(&self) -> Option<Self> {
        match self {
            Self::LocalFile(_) => None,
            Self::Reader { .. } | Self::LiveStream { .. } => Some(self.clone()),
        }
    }

    /// Open the decoder for this source. For `Reader`/`LiveStream`, this is
    /// where the (potentially slow) HTTP connect + probe actually happens.
    pub(super) fn open_decoder(
        self,
        stop: &Arc<AtomicBool>,
        gapless: bool,
    ) -> Result<SymphoniaDecoder> {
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
                    return open_hls(client, &url, stop, options);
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
                // A playlist served without the `.m3u8` extension.
                if response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(crate::player::hls::is_hls_content_type)
                {
                    drop(response);
                    return open_hls(client, &url, stop, options);
                }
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

/// Opens an HLS stream: the playlist is followed and its segments decoded as
/// one continuous stream.
fn open_hls(
    client: crate::http::blocking::Client,
    url: &str,
    stop: &Arc<AtomicBool>,
    options: DecoderOptions,
) -> Result<SymphoniaDecoder> {
    let (reader, hint) =
        crate::player::hls::HlsReader::open(client, url, Arc::clone(stop)).map_err(PlayerError)?;
    Ok(SymphoniaDecoder::open_stream(
        reader,
        hint.as_deref(),
        None,
        options,
    )?)
}

/// Remember the `StreamTitle` of an ICY metadata block. A block without one
/// leaves the title alone: servers send an empty block (`None`) at every
/// metadata interval and the title only when it changes, so overwriting on
/// each block would wipe the title about a second after it arrived.
pub(super) fn record_icy_title(
    slot: &Mutex<Option<String>>,
    metadata: Option<&icy_metadata::IcyMetadata>,
) {
    if let Some(title) = metadata.and_then(|m| m.stream_title()) {
        *slot.lock() = Some(title.to_owned());
    }
}
