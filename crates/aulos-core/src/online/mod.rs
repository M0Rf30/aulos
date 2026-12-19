// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Online audio hub: podcast subscriptions (via `feed-rs`), internet
//! radio directory search/playback (Shoutcast/Icecast), and the tag
//! editor's MusicBrainz / AcoustID clients.

pub mod acoustid;
pub mod musicbrainz;
pub mod podcast;
pub mod radio;
pub mod scrobble;
pub mod similar;
pub mod store;
#[cfg(not(target_arch = "wasm32"))]
pub mod transport;

use std::time::Duration;

/// Blocks the calling thread for `d`, for rate limiting before a blocking
/// request. A browser has no thread to block (`std::thread::sleep` panics
/// there), and its blocking requests fail immediately, so it does not wait.
pub(crate) fn block_for(d: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::sleep(d);
    #[cfg(target_arch = "wasm32")]
    let _ = d;
}

/// What a failed request to `url` means to the user. Natively the error is
/// reported as it came (without its URL, which may carry a token), labeled
/// with `what`; in a browser a request that got no answer is mostly a CORS
/// refusal or a down server, which the page cannot tell apart, so it says
/// both (see [`crate::http::no_answer_message`]).
pub(crate) fn request_error(what: &str, url: &str, error: reqwest::Error) -> String {
    if cfg!(target_arch = "wasm32") && error.status().is_none() && !error.is_decode() {
        crate::http::no_answer_message(url)
    } else {
        format!("{what}: {}", error.without_url())
    }
}

/// Largest icon / artwork body [`fetch_icon`] accepts.
const ICON_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Fetches a podcast artwork / station favicon URL and decodes it into BGRA
/// pixels at most [`ONLINE_ICON_MAX_DIM`](crate::library::CoverArt::ONLINE_ICON_MAX_DIM)
/// on a side. The fetch is async; the decode is CPU work and runs on the
/// blocking pool, off the async reactor.
pub async fn fetch_icon(url: String) -> Option<(u32, u32, Vec<u8>)> {
    let response = crate::http::api().get(&url).send().await.ok()?;
    let bytes = read_capped_response(response, ICON_MAX_BYTES).await.ok()?;
    crate::task::spawn_blocking(move || {
        crate::library::CoverArt::decode_thumbnail_bgra(
            &bytes,
            crate::library::CoverArt::ONLINE_ICON_MAX_DIM,
        )
    })
    .await
    .ok()
    .flatten()
}

/// Why a typed-in feed or stream URL was rejected before any network use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlError {
    /// Nothing was entered.
    Empty,
    /// Not an `http://` or `https://` URL.
    NotHttp,
}

/// Maps the podcast-app schemes `feed://`, `itpc://` and `pcast://` (any
/// case) to `http://`, and `feed:https://…` to the URL it wraps; anything
/// else is returned unchanged.
#[must_use]
pub fn normalize_feed_url(url: &str) -> String {
    let strip = |prefix: &str| {
        url.get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .map(|_| &url[prefix.len()..])
    };
    if let Some(rest) = strip("feed:").filter(|r| {
        r.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("http:"))
            || r.get(..6).is_some_and(|h| h.eq_ignore_ascii_case("https:"))
    }) {
        return rest.to_owned();
    }
    for prefix in ["feed://", "itpc://", "pcast://"] {
        if let Some(rest) = strip(prefix) {
            return format!("http://{rest}");
        }
    }
    url.to_owned()
}

/// Checks that `url` (already trimmed) is a non-empty `http(s)` URL.
pub fn validate_http_url(url: &str) -> Result<(), UrlError> {
    if url.is_empty() {
        return Err(UrlError::Empty);
    }
    let scheme_is = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    };
    if !(scheme_is("http://") || scheme_is("https://")) {
        return Err(UrlError::NotHttp);
    }
    Ok(())
}

/// [`read_capped_body`] for an async response: natively it reads chunk by
/// chunk and stops as soon as `max_bytes` is exceeded, so a server that never
/// ends its body cannot fill memory. A browser's `fetch` hands over the body
/// whole, so there the size is checked afterwards.
pub(crate) async fn read_capped_response(
    #[cfg_attr(target_arch = "wasm32", allow(unused_mut))] mut response: reqwest::Response,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    let too_big = || format!("Response exceeded {max_bytes} byte limit");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut buf = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("Failed to read response body: {e}"))?
        {
            if (buf.len() + chunk.len()) as u64 > max_bytes {
                return Err(too_big());
            }
            buf.extend_from_slice(&chunk);
        }
        Ok(buf)
    }
    #[cfg(target_arch = "wasm32")]
    {
        if response.content_length().is_some_and(|n| n > max_bytes) {
            return Err(too_big());
        }
        let body = response
            .bytes()
            .await
            .map_err(|e| format!("Failed to read response body: {e}"))?;
        if body.len() as u64 > max_bytes {
            return Err(too_big());
        }
        Ok(body.to_vec())
    }
}

/// Largest JSON/text API response read by [`read_capped_text`] callers.
pub(crate) const API_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// How long reading a JSON/text API body may take in total. The blocking
/// client's timeout restarts at every `read`, so a server dribbling a byte
/// every few seconds would otherwise hold a worker thread for the whole cap.
const API_BODY_DEADLINE: Duration = Duration::from_secs(30);
/// The same for larger bodies (artist images, cover art).
const BODY_DEADLINE: Duration = Duration::from_secs(120);

/// [`read_capped_body`] decoded as (lossy) UTF-8 text, within
/// [`API_BODY_DEADLINE`].
pub(crate) fn read_capped_text(
    response: crate::http::blocking::Response,
    max_bytes: u64,
) -> Result<String, String> {
    let bytes = read_capped(response, max_bytes, API_BODY_DEADLINE)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads a blocking HTTP response body into memory, capped at `max_bytes`
/// and [`BODY_DEADLINE`]. Every response in this module comes from an
/// untrusted remote server (radio directories, podcast feeds, ICY streams);
/// without a cap a hostile or merely broken server can hand back an
/// unbounded body and exhaust memory. Returns an error instead of the body
/// once the cap is exceeded. Not for downloads, which stream to a file.
pub(crate) fn read_capped_body(
    response: crate::http::blocking::Response,
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    read_capped(response, max_bytes, BODY_DEADLINE)
}

fn read_capped(
    reader: impl std::io::Read,
    max_bytes: u64,
    deadline: Duration,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = Vec::new();
    DeadlineReader {
        inner: reader.take(max_bytes + 1),
        until: web_time::Instant::now() + deadline,
    }
    .read_to_end(&mut buf)
    .map_err(|e| format!("Failed to read response body: {e}"))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!("Response exceeded {max_bytes} byte limit"));
    }
    Ok(buf)
}

/// A reader that fails with `TimedOut` once `until` has passed, checked
/// between reads.
struct DeadlineReader<R> {
    inner: R,
    until: web_time::Instant,
}

impl<R: std::io::Read> std::io::Read for DeadlineReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if web_time::Instant::now() >= self.until {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the server is sending too slowly",
            ));
        }
        self.inner.read(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podcast_app_schemes_become_http_and_schemes_are_case_insensitive() {
        assert_eq!(normalize_feed_url("FEED://h/rss"), "http://h/rss");
        assert_eq!(normalize_feed_url("itpc://h/rss"), "http://h/rss");
        assert_eq!(normalize_feed_url("pcast://h/rss"), "http://h/rss");
        assert_eq!(normalize_feed_url("feed:https://h/rss"), "https://h/rss");
        assert_eq!(normalize_feed_url("https://h/rss"), "https://h/rss");
        assert!(validate_http_url("HTTPS://h/rss").is_ok());
        assert!(validate_http_url("ftp://h/rss").is_err());
        assert!(validate_http_url("htt").is_err());
    }

    /// Yields one byte per read, pausing between them.
    struct Dribble(u8);

    impl std::io::Read for Dribble {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_millis(20));
            buf[0] = self.0;
            Ok(1)
        }
    }

    #[test]
    fn a_slow_drip_body_is_cut_off_by_the_deadline() {
        let started = web_time::Instant::now();
        let err = read_capped(Dribble(b'x'), 1_000_000, Duration::from_millis(100)).unwrap_err();
        assert!(err.contains("too slowly"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn the_cap_stops_an_endless_body() {
        let err = read_capped(std::io::repeat(7), 10, Duration::from_secs(5)).unwrap_err();
        assert!(err.contains("exceeded 10 byte"), "{err}");
        assert_eq!(
            read_capped(&b"hello"[..], 10, Duration::from_secs(5)).unwrap(),
            b"hello"
        );
    }
}
