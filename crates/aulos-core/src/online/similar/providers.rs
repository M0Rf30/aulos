// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The network providers of similar artists: Last.fm and ListenBrainz Labs.

#[allow(clippy::wildcard_imports)]
use super::*;

// ---------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------

/// Enforces a minimum gap between requests to one host.
pub(super) struct Throttle {
    gap: Duration,
    last: Mutex<Option<Instant>>,
}

impl Throttle {
    const fn new(gap: Duration) -> Self {
        Self {
            gap,
            last: Mutex::new(None),
        }
    }

    fn wait(&self) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = *last {
            let since = t.elapsed();
            if since < self.gap {
                crate::online::block_for(self.gap - since);
            }
        }
        *last = Some(Instant::now());
    }
}

/// Last.fm allows ~5 requests/s per key: stay at 4.
pub(super) static LASTFM_THROTTLE: Throttle = Throttle::new(Duration::from_millis(250));

pub(super) fn get_json(url: &str) -> Result<Value, SimilarError> {
    tagcore::http::get_json(url, &[]).map_err(|e| match tagcore::http::status_code(&e) {
        // Rate limited or server trouble: try again another day.
        Some(429 | 500..=599) | None => SimilarError::Network(e.to_string()),
        // Lookup refused (unknown artist, bad request): no answer.
        Some(_) => SimilarError::Unavailable,
    })
}

/// Last.fm `artist.getSimilar`.
pub struct LastFmSimilar {
    api_key: String,
}

impl LastFmSimilar {
    pub fn new(api_key: &str) -> Self {
        Self {
            api_key: api_key.to_string(),
        }
    }
}

/// Artists of an `artist.getSimilar` response. A Last.fm error object (for
/// example "artist not found") means no answer, not a failure.
pub fn parse_lastfm_similar(v: &Value) -> Vec<SimilarArtist> {
    let artists = match v.get("similarartists").and_then(|s| s.get("artist")) {
        Some(Value::Array(a)) => a.clone(),
        Some(o @ Value::Object(_)) => vec![o.clone()],
        _ => return Vec::new(),
    };
    artists
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?.trim();
            if name.is_empty() {
                return None;
            }
            let text = |key: &str| {
                a.get(key)
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            Some(SimilarArtist {
                name: name.to_string(),
                mbid: text("mbid"),
                url: text("url"),
            })
        })
        .collect()
}

impl SimilarArtists for LastFmSimilar {
    fn id(&self) -> &'static str {
        "lastfm"
    }

    fn similar(&self, artist: &str, limit: usize) -> Result<Vec<SimilarArtist>, SimilarError> {
        LASTFM_THROTTLE.wait();
        let url = format!(
            "{LASTFM_URL}?method=artist.getsimilar&artist={}&api_key={}&format=json&autocorrect=1&limit={limit}",
            urlencoding::encode(artist),
            urlencoding::encode(&self.api_key),
        );
        let resp = crate::http::blocking_service()
            .get(&url)
            .send()
            .map_err(|e| SimilarError::Network(e.without_url().to_string()))?;
        let status = resp.status().as_u16();
        let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)
            .map_err(SimilarError::Network)?;
        use crate::online::scrobble::ScrobbleError;
        match crate::online::scrobble::audioscrobbler::parse_response(status, &body) {
            Ok(v) => Ok(parse_lastfm_similar(&v)),
            Err(ScrobbleError::Transient(e) | ScrobbleError::Throttled(e, _)) => {
                Err(SimilarError::Network(e))
            }
            // Invalid / suspended key: this provider is out of the game.
            Err(ScrobbleError::Auth(_)) => Err(SimilarError::Unavailable),
            // "Artist not found" and friends.
            Err(ScrobbleError::Rejected(_)) => Ok(Vec::new()),
        }
    }
}

/// ListenBrainz Labs `similar-artists` (keyless), after resolving the
/// artist's MusicBrainz id by name.
pub struct ListenBrainzSimilar;

/// MusicBrainz id of the artist search result that is `seed`.
pub fn parse_musicbrainz_artist(v: &Value, seed: &str) -> Option<String> {
    let want = cache_key(seed);
    v.get("artists")?
        .as_array()?
        .iter()
        .find(|a| {
            a.get("score").and_then(Value::as_i64).unwrap_or(0) >= 90
                && a.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| cache_key(n) == want)
        })
        .and_then(|a| a.get("id")?.as_str())
        .map(str::to_string)
}

/// Artists of a Labs `similar-artists` response (an array), without
/// duplicates.
pub fn parse_labs_similar(v: &Value, seed: &str) -> Vec<SimilarArtist> {
    let seed_key = cache_key(seed);
    let mut seen = HashSet::new();
    v.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = item.get("name")?.as_str()?.trim();
                    let mbid = item
                        .get("artist_mbid")
                        .and_then(Value::as_str)
                        .filter(|m| !m.is_empty())
                        .map(str::to_string);
                    let key = cache_key(name);
                    if key.is_empty() || key == seed_key || !seen.insert(key) {
                        return None;
                    }
                    Some(SimilarArtist {
                        name: name.to_string(),
                        url: mbid
                            .as_ref()
                            .map(|m| format!("https://musicbrainz.org/artist/{m}")),
                        mbid,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

impl SimilarArtists for ListenBrainzSimilar {
    fn id(&self) -> &'static str {
        "listenbrainz"
    }

    fn similar(&self, artist: &str, limit: usize) -> Result<Vec<SimilarArtist>, SimilarError> {
        tagcore::http::throttle_mb();
        let query = format!("artist:\"{}\"", tagcore::mb::escape_lucene(artist));
        let url = format!(
            "{MUSICBRAINZ_URL}?query={}&fmt=json&limit=5",
            urlencoding::encode(&query)
        );
        let Some(mbid) = parse_musicbrainz_artist(&get_json(&url)?, artist) else {
            return Ok(Vec::new());
        };
        let url = format!(
            "{LB_LABS_URL}?artist_mbids={}&algorithm={LB_ALGORITHM}",
            urlencoding::encode(&mbid)
        );
        let mut found = parse_labs_similar(&get_json(&url)?, artist);
        found.truncate(limit);
        Ok(found)
    }
}
