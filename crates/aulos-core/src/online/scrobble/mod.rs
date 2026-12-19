// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Scrobbling to ListenBrainz, Last.fm and Libre.fm.
//!
//! Layout:
//! - this file: shared types (`Service`, `ScrobbleTrack`, `ScrobbleError`),
//!   the [`Scrobbler`] backend trait and the pure scrobble-eligibility rules;
//! - [`sign`]: Audioscrobbler `api_sig` signing;
//! - [`audioscrobbler`] / [`listenbrainz`]: the HTTP backends;
//! - [`queue`]: persistent offline queue (JSON in the data dir);
//! - [`tracker`]: per-track play-time accounting (now-playing / scrobble
//!   triggers);
//! - [`worker`]: background thread owning the queue, backends and retry
//!   backoff;
//! - [`loved`]: matching of Aulos favorites against Last.fm's loved tracks;
//! - [`import`]: listening-history import (ListenBrainz / Last.fm → play history);
//! - [`controller`]: settings state and async connect flows (the settings
//!   UI section is the UI crate's `views::scrobble`).
//!
//! # Last.fm API key
//!
//! Last.fm requires every application to use its own registered API key and
//! shared secret (<https://www.last.fm/api/account/create>). Aulos does not
//! ship one: enter yours under Settings → Scrobbling → Last.fm. The key is
//! stored in the settings file, the secret in the system keyring. Libre.fm
//! accepts any key, so a fixed placeholder is used.

pub mod audioscrobbler;
pub mod controller;
#[cfg(not(target_arch = "wasm32"))]
mod ids;
pub mod import;
pub mod listenbrainz;
pub mod loved;
pub mod queue;
pub mod sign;
pub mod tracker;
pub mod worker;

use serde::{Deserialize, Serialize};
use std::time::Duration;

pub use controller::{ScrobbleController, ScrobbleMessage};

/// Tracks shorter than this are never scrobbled (Last.fm rule).
pub const MIN_TRACK_LENGTH: Duration = Duration::from_secs(30);
/// A track is scrobbled once this much of it has been played, at the latest.
pub const MAX_SCROBBLE_THRESHOLD: Duration = Duration::from_secs(240);
/// Play time after which a stream of unknown duration (radio/podcast, only
/// when the user opted in) counts as a listen.
pub const STREAM_SCROBBLE_THRESHOLD: Duration = Duration::from_secs(60);

/// Application name sent as the submission client / media player.
pub const CLIENT_NAME: &str = "Aulos";

/// A scrobbling service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    ListenBrainz,
    LastFm,
    LibreFm,
}

impl Service {
    pub const ALL: [Service; 3] = [Service::ListenBrainz, Service::LastFm, Service::LibreFm];

    /// Stable identifier used in file names and keyring entries.
    pub fn id(self) -> &'static str {
        match self {
            Service::ListenBrainz => "listenbrainz",
            Service::LastFm => "lastfm",
            Service::LibreFm => "librefm",
        }
    }

    /// Whether the service has a "love" for tracks (ListenBrainz has
    /// feedback too, but not through this backend).
    pub fn supports_love(self) -> bool {
        matches!(self, Service::LastFm | Service::LibreFm)
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Service::ListenBrainz => "ListenBrainz",
            Service::LastFm => "Last.fm",
            Service::LibreFm => "Libre.fm",
        }
    }
}

/// One listen, in service-neutral form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScrobbleTrack {
    pub artist: String,
    pub title: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    /// Track length in seconds (0 = unknown).
    #[serde(default)]
    pub duration_secs: u32,
    #[serde(default)]
    pub track_number: u32,
    /// Unix time (seconds) at which playback of the track started.
    #[serde(default)]
    pub timestamp: i64,
    /// MusicBrainz recording id from the file's tags (empty when unknown).
    /// Lets the service match the listen exactly instead of by name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recording_mbid: String,
    /// MusicBrainz release id (empty when unknown).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub release_mbid: String,
    /// MusicBrainz ids of the track's artists.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_mbids: Vec<String>,
}

/// Why a submission failed; drives the queue's retry policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScrobbleError {
    /// Network error or server trouble: keep queued, retry with backoff.
    Transient(String),
    /// The service asked to wait (HTTP 429, `Retry-After`, rate-limit
    /// headers): keep queued, retry after that long.
    Throttled(String, Duration),
    /// Credentials missing/invalid/expired: keep queued, ask to reconnect.
    Auth(String),
    /// The service refused the data itself: retrying cannot help, drop it.
    Rejected(String),
}

impl std::fmt::Display for ScrobbleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScrobbleError::Transient(m)
            | ScrobbleError::Throttled(m, _)
            | ScrobbleError::Auth(m)
            | ScrobbleError::Rejected(m) => f.write_str(m),
        }
    }
}

/// A scrobbling backend. All calls block; the worker thread runs them.
pub trait Scrobbler: Send {
    fn service(&self) -> Service;

    /// Announce what is playing right now.
    fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError>;

    /// Submit finished listens. `tracks.len()` never exceeds [`Scrobbler::max_batch`].
    fn submit(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError>;

    /// Largest batch accepted by one [`Scrobbler::submit`] call.
    fn max_batch(&self) -> usize;

    /// Whether [`Scrobbler::set_loved`] does anything for this service.
    fn supports_love(&self) -> bool {
        false
    }

    /// Love / unlove a track. Default: unsupported, silently succeeds.
    fn set_loved(&self, _artist: &str, _title: &str, _loved: bool) -> Result<(), ScrobbleError> {
        Ok(())
    }
}

/// Map a transport-level failure to a [`ScrobbleError`].
pub(crate) fn net_error(e: crate::http::Error) -> ScrobbleError {
    // reqwest's Display appends the request URL, which carries api_key/user.
    ScrobbleError::Transient(format!("network error: {}", e.without_url()))
}

/// The longest wait a service can ask for that is honored; anything beyond
/// is retried at this pace so a bad header cannot silence scrobbling.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(3600);

/// The wait a response asks for: `Retry-After` or the rate-limit reset
/// header (`X-RateLimit-Reset-In`, ListenBrainz), in seconds. HTTP dates are
/// not understood and count as no request.
pub(crate) fn requested_wait(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let seconds = |name: &str| {
        headers
            .get(name)?
            .to_str()
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
            .map(Duration::from_secs)
    };
    seconds("retry-after")
        .or_else(|| seconds("x-ratelimit-reset-in"))
        .map(|wait| wait.min(MAX_RETRY_AFTER))
}

/// `error` as the service's own request to wait when the response asked for
/// one: only a failure that retrying can fix is turned into one.
pub(crate) fn with_requested_wait(error: ScrobbleError, wait: Option<Duration>) -> ScrobbleError {
    match (error, wait) {
        (ScrobbleError::Transient(message), Some(wait)) => ScrobbleError::Throttled(message, wait),
        (error, _) => error,
    }
}

/// Whether `provider_id` identifies a stream source (radio / podcast) that
/// is only scrobbled when the user opted in.
pub fn is_stream_provider(provider_id: &str) -> bool {
    matches!(provider_id, "radio" | "podcast")
}

/// Whether tracks from `provider_id` may be scrobbled at all.
pub fn source_allowed(provider_id: &str, allow_streams: bool) -> bool {
    !is_stream_provider(provider_id) || allow_streams
}

/// Play time required before a track of `duration` counts as a listen, or
/// `None` if it can never be scrobbled (shorter than 30 s).
///
/// Standard rule: at least half the track or 4 minutes, whichever comes
/// first, for tracks of at least 30 s. `unknown_duration` is the threshold
/// used for streams with no known length (`None` = never scrobble those).
pub fn scrobble_threshold(duration: Duration, allow_unknown: bool) -> Option<Duration> {
    if duration.is_zero() {
        return allow_unknown.then_some(STREAM_SCROBBLE_THRESHOLD);
    }
    if duration < MIN_TRACK_LENGTH {
        return None;
    }
    Some((duration / 2).min(MAX_SCROBBLE_THRESHOLD))
}

/// Whether `played` of a track of `duration` is enough to scrobble it.
pub fn is_scrobble_eligible(duration: Duration, played: Duration, allow_unknown: bool) -> bool {
    scrobble_threshold(duration, allow_unknown).is_some_and(|t| played >= t)
}

impl ScrobbleTrack {
    /// Build from a library track. Returns `None` when artist or title is
    /// missing (services reject such listens; the library's "Unknown
    /// Artist" placeholder counts as missing) or the source is a stream and
    /// `allow_streams` is off.
    pub fn from_track(track: &crate::library::Track, allow_streams: bool) -> Option<Self> {
        if !source_allowed(&track.provider_id, allow_streams) {
            return None;
        }
        let mut artist = real_name(&track.artist);
        let mut title = track.title.trim().to_string();
        if &*track.provider_id == "radio"
            && let Some((a, t)) = split_icy_title(&title)
        {
            artist = a;
            title = t;
        }
        if artist.is_empty() {
            artist = real_name(&track.album_artist);
        }
        if artist.is_empty() || title.is_empty() {
            return None;
        }
        Some(Self {
            artist,
            title,
            album: real_name(&track.album),
            album_artist: real_name(&track.album_artist),
            duration_secs: track.duration.as_secs().min(u32::MAX as u64) as u32,
            track_number: track.track_number,
            ..Self::default()
        })
    }
}

/// The names a library falls back to for a missing tag; sent to a service
/// they would be a listen of the artist "Unknown Artist".
fn is_placeholder(name: &str) -> bool {
    name.eq_ignore_ascii_case("Unknown Artist") || name.eq_ignore_ascii_case("Unknown Album")
}

/// `name` trimmed, or empty when it is a placeholder.
fn real_name(name: &str) -> String {
    let name = name.trim();
    if is_placeholder(name) {
        String::new()
    } else {
        name.to_string()
    }
}

/// Split an ICY stream title of the form `Artist - Title`.
pub fn split_icy_title(title: &str) -> Option<(String, String)> {
    let (artist, song) = title.split_once(" - ")?;
    let (artist, song) = (artist.trim(), song.trim());
    (!artist.is_empty() && !song.is_empty()).then(|| (artist.to_string(), song.to_string()))
}

/// Keyring entry ids (see `crate::credentials`).
pub mod keys {
    use super::Service;

    /// ListenBrainz user token.
    pub fn listenbrainz_token() -> String {
        "scrobble-listenbrainz-token".to_string()
    }

    /// Audioscrobbler session key for Last.fm / Libre.fm.
    pub fn session_key(service: Service) -> String {
        format!("scrobble-{}-session", service.id())
    }

    /// The user's Last.fm API shared secret.
    pub fn lastfm_secret() -> String {
        "scrobble-lastfm-secret".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn threshold_is_half_up_to_four_minutes() {
        assert_eq!(scrobble_threshold(S(200), false), Some(S(100)));
        assert_eq!(scrobble_threshold(S(480), false), Some(S(240)));
        assert_eq!(scrobble_threshold(S(1800), false), Some(S(240)));
        assert_eq!(scrobble_threshold(S(30), false), Some(S(15)));
    }

    #[test]
    fn short_tracks_never_scrobble() {
        assert_eq!(scrobble_threshold(S(29), false), None);
        assert!(!is_scrobble_eligible(S(29), S(29), false));
    }

    #[test]
    fn unknown_duration_requires_opt_in() {
        assert_eq!(scrobble_threshold(S(0), false), None);
        assert_eq!(
            scrobble_threshold(S(0), true),
            Some(STREAM_SCROBBLE_THRESHOLD)
        );
    }

    #[test]
    fn eligibility_boundaries() {
        assert!(!is_scrobble_eligible(S(200), S(99), false));
        assert!(is_scrobble_eligible(S(200), S(100), false));
        assert!(!is_scrobble_eligible(S(600), S(239), false));
        assert!(is_scrobble_eligible(S(600), S(240), false));
    }

    #[test]
    fn stream_sources_need_opt_in() {
        assert!(source_allowed("local", false));
        assert!(source_allowed("navidrome", false));
        assert!(!source_allowed("radio", false));
        assert!(!source_allowed("podcast", false));
        assert!(source_allowed("radio", true));
        assert!(source_allowed("podcast", true));
    }

    #[test]
    fn icy_titles_split_on_dash() {
        assert_eq!(
            split_icy_title("Daft Punk - One More Time"),
            Some(("Daft Punk".into(), "One More Time".into()))
        );
        assert_eq!(split_icy_title("Just a title"), None);
        assert_eq!(split_icy_title(" - x"), None);
    }

    fn library_track(artist: &str, album: &str, album_artist: &str) -> crate::library::Track {
        let mut t = crate::session::test_support::track(1);
        t.title = "Song".into();
        t.artist = artist.into();
        t.album = album.into();
        t.album_artist = album_artist.into();
        t
    }

    #[test]
    fn placeholder_names_are_never_sent_to_a_service() {
        let t = ScrobbleTrack::from_track(
            &library_track("Real", "Unknown Album", "unknown artist"),
            false,
        )
        .unwrap();
        assert_eq!(
            (t.artist.as_str(), t.album.as_str(), t.album_artist.as_str()),
            ("Real", "", "")
        );

        // The album artist stands in for a missing artist, unless it is a
        // placeholder too.
        let t = ScrobbleTrack::from_track(&library_track("Unknown Artist", "A", "Band"), false)
            .unwrap();
        assert_eq!(t.artist, "Band");
        assert!(
            ScrobbleTrack::from_track(
                &library_track("Unknown Artist", "A", "Unknown Artist"),
                false
            )
            .is_none()
        );
    }

    #[test]
    fn a_requested_wait_turns_a_transient_failure_into_a_throttle() {
        use reqwest::header::{HeaderMap, HeaderValue};
        let mut h = HeaderMap::new();
        assert_eq!(requested_wait(&h), None);
        h.insert("x-ratelimit-reset-in", HeaderValue::from_static("12"));
        assert_eq!(requested_wait(&h), Some(S(12)));
        h.insert("retry-after", HeaderValue::from_static(" 90 "));
        assert_eq!(requested_wait(&h), Some(S(90)));
        h.insert("retry-after", HeaderValue::from_static("999999"));
        assert_eq!(requested_wait(&h), Some(MAX_RETRY_AFTER));
        // An HTTP date is not understood: fall back to the other header.
        h.insert(
            "retry-after",
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(requested_wait(&h), Some(S(12)));

        assert_eq!(
            with_requested_wait(ScrobbleError::Transient("slow down".into()), Some(S(5))),
            ScrobbleError::Throttled("slow down".into(), S(5))
        );
        // A refusal stays a refusal whatever the headers say.
        assert_eq!(
            with_requested_wait(ScrobbleError::Rejected("no".into()), Some(S(5))),
            ScrobbleError::Rejected("no".into())
        );
    }
}
