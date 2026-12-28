// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! HLS (`.m3u8`) live radio: a blocking [`Read`] that follows the playlist
//! and yields the concatenated segment bytes, which the symphonia decoder
//! then probes like any other stream (MPEG-TS or raw ADTS/MP3 segments).
//!
//! A master playlist is reduced to its best variant: an audio-only one
//! (no `RESOLUTION`) if there is any, the highest bandwidth among those. A
//! live media playlist is polled
//! every half target duration; segments are fetched in order, each once.
//! Encrypted playlists and fragmented MP4 are not supported.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::Url;
use web_time::Instant;

/// Segments of a live playlist skipped over at start, so playback begins
/// near the live edge (RFC 8216 asks for three target durations back).
const LIVE_START_SEGMENTS: usize = 2;

/// Playlist fetches without anything new before the stream counts as ended.
const MAX_IDLE_POLLS: u32 = 20;

/// Master playlists followed to reach a media playlist. One is the norm; the
/// bound stops a playlist naming itself from being fetched forever.
const MAX_MASTERS: usize = 3;

/// Largest media segment read into memory: seconds of audio (or video, for a
/// station that only offers that) is far below this.
const MAX_SEGMENT_BYTES: u64 = 64 * 1024 * 1024;

/// One rendition of a master playlist.
#[derive(Debug, PartialEq)]
pub(super) struct Variant {
    /// Advertised bits per second (0 when the playlist gives none).
    bandwidth: u64,
    /// The rendition carries no video (it declares no `RESOLUTION`).
    audio_only: bool,
    url: Url,
}

/// Whether a `Content-Type` names an HLS playlist (Apple's and the common
/// `x-mpegurl` spelling; `audio/mpegurl` is a plain M3U list, not HLS).
pub(super) fn is_hls_content_type(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or("").trim();
    essence.eq_ignore_ascii_case("application/vnd.apple.mpegurl")
        || essence.eq_ignore_ascii_case("application/x-mpegurl")
}

/// A parsed playlist.
#[derive(Debug, PartialEq)]
pub(super) enum Playlist {
    Master(Vec<Variant>),
    Media {
        media_sequence: u64,
        target_secs: f64,
        ended: bool,
        segments: Vec<Url>,
    },
}

/// Parses an HLS playlist, resolving every URI against `base`.
pub(super) fn parse(body: &str, base: &Url) -> Result<Playlist, String> {
    if !body.trim_start().starts_with("#EXTM3U") {
        return Err("Not an HLS playlist".into());
    }
    let mut variants = Vec::new();
    let mut segments = Vec::new();
    let (mut media_sequence, mut target_secs, mut ended) = (0, 6.0, false);
    let mut pending: Option<(u64, bool)> = None;
    for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = attrs
                .split(',')
                .find_map(|a| a.trim().strip_prefix("BANDWIDTH="))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let video = attrs
                .split(',')
                .any(|a| a.trim().starts_with("RESOLUTION="));
            pending = Some((bandwidth, !video));
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            media_sequence = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            // `nan` parses too, and no `Duration` can be made of it.
            target_secs = v
                .trim()
                .parse()
                .ok()
                .filter(|secs: &f64| secs.is_finite())
                .unwrap_or(6.0);
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-KEY:")
            && !attrs.contains("METHOD=NONE")
        {
            return Err("Encrypted HLS streams are not supported".into());
        } else if line.starts_with("#EXT-X-MAP:") {
            return Err("Fragmented MP4 HLS streams are not supported".into());
        } else if !line.starts_with('#') {
            let url = base
                .join(line)
                .map_err(|e| format!("Bad HLS URI {line}: {e}"))?;
            match pending.take() {
                Some((bandwidth, audio_only)) => variants.push(Variant {
                    bandwidth,
                    audio_only,
                    url,
                }),
                None => segments.push(url),
            }
        }
    }
    if !variants.is_empty() {
        return Ok(Playlist::Master(variants));
    }
    Ok(Playlist::Media {
        media_sequence,
        target_secs,
        ended,
        segments,
    })
}

/// Streams an HLS playlist as one continuous byte stream.
pub(super) struct HlsReader {
    client: crate::http::blocking::Client,
    playlist: Url,
    /// Where the playlist actually is (after redirects): its segments are
    /// relative to this, not to the URL it was asked at.
    base: Url,
    /// Sequence number of the next segment to fetch.
    next_seq: Option<u64>,
    queue: VecDeque<Url>,
    current: io::Cursor<Vec<u8>>,
    ended: bool,
    poll_every: Duration,
    last_poll: Option<Instant>,
    idle_polls: u32,
    stop: Arc<AtomicBool>,
}

impl HlsReader {
    /// Opens the playlist at `url` (following a master playlist down to a
    /// media one) and returns the reader with the segment extension to hint
    /// the decoder with.
    pub(super) fn open(
        client: crate::http::blocking::Client,
        url: &str,
        stop: Arc<AtomicBool>,
    ) -> Result<(Self, Option<String>), String> {
        let mut playlist = Url::parse(url).map_err(|e| format!("Bad stream URL: {e}"))?;
        let mut masters = 0;
        let mut reader = loop {
            let (body, base) = fetch_text(&client, &playlist)?;
            match parse(&body, &base)? {
                Playlist::Master(variants) => {
                    masters += 1;
                    if masters > MAX_MASTERS {
                        return Err("The HLS playlist only leads to further playlists".into());
                    }
                    playlist = best_variant(variants)
                        .ok_or("The HLS master playlist lists no stream")?
                        .url;
                }
                Playlist::Media { .. } => {
                    break Self {
                        client,
                        playlist,
                        base,
                        next_seq: None,
                        queue: VecDeque::new(),
                        current: io::Cursor::new(Vec::new()),
                        ended: false,
                        poll_every: Duration::from_secs(3),
                        last_poll: None,
                        idle_polls: 0,
                        stop,
                    };
                }
            }
        };
        reader.poll()?;
        let hint = reader
            .queue
            .front()
            .and_then(|u| super::backend::extension_hint(u.as_str()).filter(|e| e != "m3u8"));
        Ok((reader, hint))
    }

    /// Re-reads the media playlist and queues segments not seen yet.
    fn poll(&mut self) -> Result<(), String> {
        self.last_poll = Some(Instant::now());
        let (body, base) = fetch_text(&self.client, &self.playlist)?;
        self.base = base;
        let Playlist::Media {
            media_sequence,
            target_secs,
            ended,
            segments,
        } = parse(&body, &self.base)?
        else {
            return Err("Unexpected master playlist".into());
        };
        self.poll_every = Duration::from_secs_f64((target_secs / 2.0).clamp(1.0, 10.0));
        self.ended = ended;
        let first_new = match self.next_seq {
            None if ended => 0,
            None => segments.len().saturating_sub(LIVE_START_SEGMENTS),
            Some(next) => usize::try_from(next.saturating_sub(media_sequence)).unwrap_or(0),
        };
        let before = self.queue.len();
        let base_seq = media_sequence.saturating_add(first_new as u64);
        self.queue.extend(segments.into_iter().skip(first_new));
        self.next_seq = Some(base_seq.saturating_add((self.queue.len() - before) as u64));
        self.idle_polls = if self.queue.len() > before {
            0
        } else {
            self.idle_polls + 1
        };
        Ok(())
    }
}

/// The variant to play: audio-only renditions first, then the best quality.
fn best_variant(variants: Vec<Variant>) -> Option<Variant> {
    variants
        .into_iter()
        .max_by_key(|v| (v.audio_only, v.bandwidth))
}

/// The playlist text and the URL it was served from (after redirects).
fn fetch_text(client: &crate::http::blocking::Client, url: &Url) -> Result<(String, Url), String> {
    let response = client
        .get(url.as_str())
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| format!("Failed to fetch HLS playlist: {}", e.without_url()))?;
    let served_from = response.url().clone();
    let body = crate::online::read_capped_text(response, crate::online::API_MAX_BYTES)
        .map_err(|e| format!("Failed to fetch HLS playlist: {e}"))?;
    Ok((body, served_from))
}

fn io_err(message: String) -> io::Error {
    io::Error::other(message)
}

impl Read for HlsReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.current.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            if let Some(url) = self.queue.pop_front() {
                let segment = self
                    .client
                    .get(url.as_str())
                    .send()
                    .and_then(reqwest::blocking::Response::error_for_status)
                    .map_err(|e| e.without_url().to_string())
                    .and_then(|response| {
                        crate::online::read_capped_body(response, MAX_SEGMENT_BYTES)
                    })
                    .map_err(|e| io_err(format!("Failed to fetch HLS segment: {e}")))?;
                self.current = io::Cursor::new(segment);
                continue;
            }
            if self.ended || self.idle_polls >= MAX_IDLE_POLLS {
                return Ok(0);
            }
            if let Some(at) = self.last_poll {
                let deadline = at + self.poll_every;
                while Instant::now() < deadline {
                    if self.stop.load(Ordering::Acquire) {
                        return Ok(0);
                    }
                    std::thread::sleep(
                        Duration::from_millis(50)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                }
            }
            if self.stop.load(Ordering::Acquire) {
                return Ok(0);
            }
            self.poll().map_err(io_err)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://x.example/live/master.m3u8?t=1").unwrap()
    }

    #[test]
    fn master_variants_resolve_relative_uris() {
        let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=128000\nhi/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=64000\nlo/index.m3u8\n";
        let Playlist::Master(v) = parse(body, &base()).unwrap() else {
            panic!("master expected")
        };
        assert_eq!(
            v[1],
            Variant {
                bandwidth: 64000,
                audio_only: true,
                url: Url::parse("https://x.example/live/lo/index.m3u8").unwrap(),
            }
        );
    }

    #[test]
    fn the_best_audio_only_variant_is_chosen() {
        let body = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=64000\nlo.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=320000\nhi.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720\nvideo.m3u8\n";
        let Playlist::Master(v) = parse(body, &base()).unwrap() else {
            panic!("master expected")
        };
        let best = best_variant(v).unwrap();
        assert_eq!(best.url.path(), "/live/hi.m3u8", "no video, highest rate");

        // With nothing audio-only the highest rate it is.
        let body = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=1x1\na.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=9,RESOLUTION=1x1\nb.m3u8\n";
        let Playlist::Master(v) = parse(body, &base()).unwrap() else {
            panic!("master expected")
        };
        assert_eq!(best_variant(v).unwrap().url.path(), "/live/b.m3u8");
    }

    #[test]
    fn hls_is_recognized_by_content_type() {
        assert!(is_hls_content_type("application/vnd.apple.mpegurl"));
        assert!(is_hls_content_type("Application/X-MPEGURL; charset=utf-8"));
        assert!(!is_hls_content_type("audio/mpegurl"));
        assert!(!is_hls_content_type("audio/mpeg"));
    }

    #[test]
    fn media_playlist_lists_segments_and_sequence() {
        let body = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:7\n#EXTINF:4,\na.aac\n#EXTINF:4,\nhttps://y.example/b.aac\n";
        let Playlist::Media {
            media_sequence,
            target_secs,
            ended,
            segments,
        } = parse(body, &base()).unwrap()
        else {
            panic!("media expected")
        };
        assert_eq!((media_sequence, target_secs, ended), (7, 4.0, false));
        assert_eq!(segments[0].as_str(), "https://x.example/live/a.aac");
        assert_eq!(segments[1].as_str(), "https://y.example/b.aac");
    }

    #[test]
    fn a_target_duration_that_is_no_number_falls_back() {
        let body = "#EXTM3U\n#EXT-X-TARGETDURATION:nan\n#EXTINF:4,\na.aac\n";
        let Playlist::Media { target_secs, .. } = parse(body, &base()).unwrap() else {
            panic!("media expected")
        };
        assert_eq!(target_secs, 6.0);
    }

    #[test]
    fn encrypted_streams_are_rejected() {
        let body = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.ts\n";
        assert!(parse(body, &base()).is_err());
    }
}
