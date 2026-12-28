// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! OpenSubsonic/Navidrome music provider.
//!
//! Connects to a Subsonic-compatible server using the `opensubsonic` crate,
//! browses the library via the ID3-based API, and streams audio via HTTP URLs
//! decoded locally by the `LocalBackend`.

mod lyrics;
mod scrobble;
mod stream;
mod sync;
mod tech_info;

use super::{MusicProvider, ProviderError, ProviderType};
use crate::library::scan_progress::ScanProgress;
use crate::library::{Album, Artist, CoverSource, Lyrics, Playlist, Track};
use opensubsonic::{Auth, Client};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

pub use stream::stream_source;
pub use sync::{AlbumPage, KnownAlbums};

/// How long the artist name index is reused.
const ARTIST_INDEX_TTL: Duration = Duration::from_secs(300);

/// Songs a search asks the server for.
const SEARCH_SONGS: i32 = 100;
/// Albums a search asks the server for, and how many of the best matches get
/// their songs added to the results.
const SEARCH_ALBUMS: i32 = 5;
const SEARCH_ALBUMS_EXPANDED: usize = 3;

/// Concurrent `getAlbum` requests per page.
const ALBUM_FETCH_CONCURRENCY: usize = 8;

/// Request timeout of the Subsonic HTTP clients, so a hung server fails the
/// sync instead of leaving it running forever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// What a failed Subsonic request means to the user, in one place for the
/// provider, the connection test and the browser's stream fetch.
///
/// The server's own words are kept for API errors (wrong credentials, ...)
/// and HTTP statuses. A request that got no answer at all is, in a browser,
/// mostly a CORS refusal or a down server, which the page cannot tell apart,
/// so it says both ([`crate::http::no_answer_message`], which also catches
/// mixed content); natively it is reported as it came, labeled with the
/// operation.
fn describe_error(url: &str, op: &str, error: &opensubsonic::Error) -> String {
    use opensubsonic::Error;
    match error {
        Error::Api(api) => format!("{api}"),
        Error::Http(e) => match e.status() {
            Some(status) => crate::http::status_message(
                &crate::http::host_of(url),
                status.as_u16(),
                status.canonical_reason().unwrap_or_default(),
            ),
            None if cfg!(target_arch = "wasm32") && !e.is_decode() && !e.is_body() => {
                crate::http::no_answer_message(url)
            }
            // reqwest's Display appends the request URL (u, t, s).
            None => {
                let text = e.to_string();
                let text = text.split(" for url (").next().unwrap_or(&text);
                format!("Subsonic {op}: {text}")
            }
        },
        Error::Parse(body) => {
            let head: String = body.chars().take(PARSE_ERROR_CHARS).collect();
            let ellipsis = if head.len() < body.len() { "…" } else { "" };
            format!("Subsonic {op}: Parse error: {head}{ellipsis}")
        }
        other => format!("Subsonic {op}: {other}"),
    }
}

/// Most pages a paged listing reads (500 entries each): a server that ignores
/// `offset` and answers every page in full would otherwise never end it.
const MAX_LIST_PAGES: usize = 400;

/// Largest cover or artist image read from a server: a hostile or broken
/// server must not be able to fill memory with one body.
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

/// Characters of a response body kept in a parse error shown to the user.
const PARSE_ERROR_CHARS: usize = 80;

/// Whether the server turned the credentials down: a Subsonic API error 40
/// (wrong username or password), 41 (token auth unsupported), 42/43 (auth
/// mechanism) or 44 (invalid API key), or an HTTP 401/403 from a proxy or
/// the server in front of it.
fn is_auth_rejection(error: &opensubsonic::Error) -> bool {
    use opensubsonic::Error;
    match error {
        Error::Api(api) => (40..=44).contains(&api.code),
        Error::Http(e) => e.status().is_some_and(|s| matches!(s.as_u16(), 401 | 403)),
        _ => false,
    }
}

/// The user-facing message of `error` (see [`describe_error`]) as the
/// typed failure: [`ProviderError::Unauthorized`] for a credential
/// rejection, `other` of the message for everything else.
fn classify(
    url: &str,
    op: &str,
    error: &opensubsonic::Error,
    other: fn(String) -> ProviderError,
) -> ProviderError {
    let message = describe_error(url, op, error);
    if is_auth_rejection(error) {
        ProviderError::Unauthorized(message)
    } else {
        other(message)
    }
}

/// Checks that a server answers `ping` with the given credentials: the
/// settings card's "Test connection".
///
/// # Errors
/// [`ProviderError::Unauthorized`] when the server rejects the credentials;
/// otherwise [`ProviderError::Other`] carrying the classified message (see
/// [`describe_error`]).
pub async fn test_connection(
    url: &str,
    username: &str,
    password: &str,
    accept_invalid_certs: bool,
) -> Result<(), ProviderError> {
    crate::http::check_mixed_content(url).map_err(ProviderError::Other)?;
    let client = build_client(url, username, password, accept_invalid_certs)
        .map_err(|e| ProviderError::Other(format!("Client: {e}")))?;
    client
        .ping()
        .await
        .map_err(|e| classify(url, "ping", &e, ProviderError::Other))
}

/// The HTTP client of the API and cover requests, with a request timeout.
/// `accept_invalid_certs` only exists natively: a browser decides on
/// certificates itself and the setting cannot apply.
fn http_client(accept_invalid_certs: bool) -> reqwest::Client {
    #[cfg(not(target_arch = "wasm32"))]
    if accept_invalid_certs {
        return crate::http::async_builder()
            .timeout(REQUEST_TIMEOUT)
            .danger_accept_invalid_certs(true)
            .build()
            .unwrap_or_else(|_| crate::http::async_client());
    }
    #[cfg(target_arch = "wasm32")]
    if accept_invalid_certs {
        tracing::warn!("accept_invalid_certs has no effect in the browser");
    }
    crate::http::client(REQUEST_TIMEOUT).unwrap_or_else(|_| crate::http::async_client())
}

/// The API client for a server.
fn build_client(
    url: &str,
    username: &str,
    password: &str,
    accept_invalid_certs: bool,
) -> Result<Client, opensubsonic::Error> {
    Ok(Client::new(url, Auth::token(username, password))?
        .with_client_name("aulos")
        .with_http_client(http_client(accept_invalid_certs)))
}

/// The album's OpenSubsonic release types (`"Album"`, `"EP"`, `"Live"`, ...)
/// plus `"Compilation"` when the server flags it, in the `; `-separated form
/// the library's release-type tag uses. Empty when the server reports none.
fn release_type_tag(album: &opensubsonic::data::AlbumWithSongsId3) -> String {
    let mut types = album.release_types.clone().unwrap_or_default();
    if album.is_compilation == Some(true)
        && !types.iter().any(|t| t.eq_ignore_ascii_case("compilation"))
    {
        types.push("Compilation".to_owned());
    }
    types.join("; ")
}

/// The audio suffix of a Subsonic song (`"flac"`, `"m4a"`), lowercase without
/// the dot: the server's `suffix`, else the suffix of its file `path`, else
/// the one a well-known `contentType` implies; empty when none says.
fn remote_suffix(child: &opensubsonic::data::Child) -> String {
    let stated = child
        .suffix
        .as_deref()
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    stated
        .or_else(|| {
            child
                .path
                .as_deref()
                .map(crate::library::suffix_of)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            let mime = child.content_type.as_deref()?.to_ascii_lowercase();
            let suffix = match mime.split(';').next()?.trim() {
                "audio/flac" | "audio/x-flac" => "flac",
                "audio/mpeg" | "audio/mp3" => "mp3",
                "audio/mp4" | "audio/x-m4a" | "audio/m4a" => "m4a",
                "audio/aac" | "audio/aacp" => "aac",
                "audio/ogg" | "application/ogg" => "ogg",
                "audio/opus" => "opus",
                "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
                "audio/aiff" | "audio/x-aiff" => "aiff",
                "audio/x-ms-wma" => "wma",
                "audio/x-ape" => "ape",
                "audio/x-wavpack" => "wv",
                _ => return None,
            };
            Some(suffix.to_owned())
        })
        .unwrap_or_default()
}

/// Unix seconds of a server timestamp (ISO 8601, e.g. `created` and
/// `starred`); `0` when absent or unparseable.
fn iso_secs(iso: Option<&str>) -> i64 {
    iso.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map_or(0, |dt| dt.timestamp())
}

/// Configuration for connecting to a Subsonic-compatible server.
#[derive(Clone)]
pub struct SubsonicConfig {
    /// Unique provider ID (e.g., "subsonic-home").
    pub id: String,
    /// Human-readable name (e.g., "Navidrome").
    pub name: String,
    /// Server base URL (e.g., "https://music.example.com").
    pub url: String,
    /// Subsonic username.
    pub username: String,
    /// Password for authentication.
    pub password: String,
    /// Accept invalid TLS certificates (self-signed, Tailscale, etc.).
    pub accept_invalid_certs: bool,
    /// Maximum bitrate for transcoding (None = original quality).
    pub transcoding_max_bitrate: Option<u32>,
    /// Transcoding format (None = original format, e.g., "mp3", "ogg", "opus").
    pub transcoding_format: Option<String>,
}

impl fmt::Debug for SubsonicConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubsonicConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("url", &self.url)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .field("transcoding_max_bitrate", &self.transcoding_max_bitrate)
            .field("transcoding_format", &self.transcoding_format)
            .finish()
    }
}

impl Default for SubsonicConfig {
    fn default() -> Self {
        Self {
            id: "subsonic".to_string(),
            name: "Subsonic Server".to_string(),
            url: "https://music.example.com".to_string(),
            username: String::new(),
            password: String::new(),
            accept_invalid_certs: false,
            transcoding_max_bitrate: None,
            transcoding_format: None,
        }
    }
}

impl SubsonicConfig {
    /// From a config entry; the password is `keyring` when the entry says it
    /// lives in the keyring (empty when it could not be read).
    #[must_use]
    pub fn from_entry(
        entry: crate::config::SubsonicConfigEntry,
        keyring: &crate::credentials::KeyringPasswords,
    ) -> Self {
        let password = if entry.password_in_keyring {
            keyring.get(&entry.id).unwrap_or_default().to_owned()
        } else {
            entry.password.unwrap_or_default()
        };

        Self {
            id: entry.id,
            name: entry.name,
            url: entry.url,
            username: entry.username,
            password,
            accept_invalid_certs: entry.accept_invalid_certs,
            transcoding_max_bitrate: entry.transcoding_max_bitrate,
            transcoding_format: entry.transcoding_format,
        }
    }
}

/// A server's star rating: `None` when unrated (0) or out of range.
fn rating_from_server(rating: i32) -> Option<u8> {
    u8::try_from(rating).ok().filter(|&r| r > 0)
}

/// The `source_uri` of a Subsonic track: a stable identity for the song that
/// holds no credential (the player signs the real URL, see [`stream_source`]).
fn track_locator(provider_id: &str, song_id: &str) -> String {
    format!("subsonic://{provider_id}/{song_id}")
}

/// When the artist-name index was fetched, and the index (lower-cased name -> id).
type ArtistIndex = (Instant, Arc<HashMap<String, String>>);

/// Subsonic music provider backed by the `opensubsonic` crate.
///
/// All API calls are async (via the opensubsonic `Client`), on whatever
/// executor polls them: tokio natively, the browser's event loop on wasm.
pub struct SubsonicProvider {
    config: SubsonicConfig,
    /// Shared provider ID for zero-copy assignment to tracks.
    provider_id: Arc<str>,
    client: Client,
    /// Registered under the provider id for [`stream_source`].
    _signer: Arc<stream::StreamSigner>,
    /// Finished listens the server has not accepted yet.
    pending: Arc<Mutex<scrobble::PendingListens>>,
    /// Artist name (lowercased) to id, read once per [`ARTIST_INDEX_TTL`].
    artist_index: Mutex<Option<ArtistIndex>>,
    /// Shared HTTP client for cover art fetches (avoids creating a new
    /// connection pool per request).
    http_client: reqwest::Client,
}

impl SubsonicProvider {
    /// Create a new Subsonic provider. The client is constructed immediately
    /// but no network call is made until `ping()` or a browse method is called.
    pub fn new(config: SubsonicConfig) -> Result<Self, ProviderError> {
        let client = build_client(
            &config.url,
            &config.username,
            &config.password,
            config.accept_invalid_certs,
        )
        .map_err(|e| ProviderError::NotConnected(format!("Invalid Subsonic URL: {e}")))?;

        let provider_id: Arc<str> = Arc::from(config.id.as_str());
        let http_client = http_client(config.accept_invalid_certs);
        let signer = stream::register(&config, &client);
        Ok(Self {
            config,
            provider_id,
            client,
            _signer: signer,
            pending: scrobble::shared(),
            artist_index: Mutex::new(None),
            http_client,
        })
    }

    /// The id of the artist called `name` (case-insensitive, any script).
    /// The name index is read once per [`ARTIST_INDEX_TTL`], not once per
    /// artist page opened.
    async fn artist_id(&self, name: &str) -> Result<Option<String>, ProviderError> {
        let cached = self
            .artist_index
            .lock()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < ARTIST_INDEX_TTL)
            .map(|(_, index)| Arc::clone(index));
        let index = match cached {
            Some(index) => index,
            None => {
                let indexes = self
                    .client
                    .get_artists(None)
                    .await
                    .map_err(self.err("getArtists"))?;
                let index: Arc<HashMap<String, String>> = Arc::new(
                    indexes
                        .index
                        .iter()
                        .flat_map(|idx| idx.artist.iter())
                        .map(|a| (a.name.to_lowercase(), a.id.clone()))
                        .collect(),
                );
                *self.artist_index.lock() = Some((Instant::now(), Arc::clone(&index)));
                index
            }
        };
        Ok(index.get(&name.to_lowercase()).cloned())
    }

    /// Maps a failed request of operation `op` to the error shown to the
    /// user.
    fn err(&self, op: &'static str) -> impl FnOnce(opensubsonic::Error) -> ProviderError + '_ {
        move |e| classify(&self.config.url, op, &e, ProviderError::Io)
    }

    /// Validate connectivity by sending a `ping` request.
    pub async fn ping(&self) -> Result<(), ProviderError> {
        crate::http::check_mixed_content(&self.config.url).map_err(ProviderError::NotConnected)?;
        self.client
            .ping()
            .await
            .map_err(|e| classify(&self.config.url, "ping", &e, ProviderError::NotConnected))
    }

    /// Convert an opensubsonic `Child` (song) to our `Track` model.
    ///
    /// The song id goes in `path`; `source_uri` is a credential-free locator.
    /// The player asks [`stream_url`] for the signed URL when it plays the
    /// track.
    fn child_to_track(&self, child: &opensubsonic::data::Child) -> Track {
        let title = child.title.clone();
        let artist = child
            .artist
            .clone()
            .unwrap_or_else(|| "Unknown Artist".to_string());
        let album_artist = child
            .display_album_artist
            .clone()
            .or_else(|| {
                child
                    .album_artists
                    .as_ref()
                    .and_then(|a| a.first())
                    .map(|a| a.name.clone())
            })
            .unwrap_or_else(|| artist.clone());
        let album = child
            .album
            .clone()
            .unwrap_or_else(|| "Unknown Album".to_string());
        // Servers that only fill the OpenSubsonic `genres` list leave `genre` unset.
        let genre = child
            .genre
            .clone()
            .filter(|g| !g.is_empty())
            .or_else(|| {
                child
                    .genres
                    .as_ref()
                    .and_then(|g| g.first())
                    .map(|g| g.name.clone())
            })
            .unwrap_or_default();
        let track_number = super::non_negative(child.track.unwrap_or(0));
        let disc_number = super::non_negative(child.disc_number.unwrap_or(1));
        let year = super::non_negative(child.year.unwrap_or(0));
        let duration = Duration::from_secs(super::non_negative(child.duration.unwrap_or(0)));
        let bitrate = super::non_negative(child.bit_rate.unwrap_or(0));
        let sample_rate = super::non_negative(child.sampling_rate.unwrap_or(0));
        let suffix = remote_suffix(child);
        let bit_depth =
            super::server_bit_depth(&suffix, child.bit_depth, child.bit_rate).unwrap_or(0);

        let source_uri = track_locator(&self.provider_id, &child.id);

        let is_favorite = child.starred.is_some();
        let rating = child.user_rating.and_then(rating_from_server);

        let rg_track_gain = child
            .replay_gain
            .as_ref()
            .and_then(|rg| rg.track_gain.map(|g| g as f32));
        let rg_album_gain = child
            .replay_gain
            .as_ref()
            .and_then(|rg| rg.album_gain.map(|g| g as f32));

        Track {
            id: 0,
            path: PathBuf::from(&child.id),
            title,
            artist,
            album_artist,
            album,
            genre,
            track_number,
            disc_number,
            year,
            duration,
            bitrate,
            sample_rate,
            bit_depth,
            provider_id: Arc::clone(&self.provider_id),
            source_uri,
            is_favorite,
            rating,
            rg_track_gain,
            rg_album_gain,
            release_type: String::new(),
            suffix,
            added_at: iso_secs(child.created.as_deref()),
            favorited_at: iso_secs(child.starred.as_deref()),
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl MusicProvider for SubsonicProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn name(&self) -> &str {
        &self.config.name
    }

    fn provider_type(&self) -> ProviderType {
        ProviderType::Subsonic
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
        self.albums().await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError> {
        self.artists().await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        self.tracks().await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn search(&self, query: &str) -> Result<Vec<Track>, ProviderError> {
        let results = self
            .client
            .search3(
                query,
                &opensubsonic::Search3Options::new()
                    .artist_count(0)
                    .album_count(SEARCH_ALBUMS)
                    .song_count(SEARCH_SONGS),
            )
            .await
            .map_err(self.err("search3"))?;

        let mut tracks: Vec<Track> = results
            .song
            .iter()
            .map(|s| self.child_to_track(s))
            .collect();
        // A query that names an album or an artist matches the album row,
        // not its songs: add the songs of the best matches.
        let mut seen: std::collections::HashSet<String> =
            results.song.iter().map(|s| s.id.clone()).collect();
        for album in results.album.iter().take(SEARCH_ALBUMS_EXPANDED) {
            match self.client.get_album(&album.id).await {
                Ok(detail) => {
                    for song in detail.song.iter().filter(|s| seen.insert(s.id.clone())) {
                        tracks.push(self.child_to_track(song));
                    }
                }
                Err(e) => tracing::debug!(
                    "Subsonic search: album '{}' not expanded: {}",
                    album.name,
                    describe_error(&self.config.url, "getAlbum", &e)
                ),
            }
        }
        Ok(tracks)
    }

    #[tracing::instrument(skip(self, album), level = "debug")]
    async fn get_cover_art(&self, album: &Album) -> Result<Option<Vec<u8>>, ProviderError> {
        // The cover_source should already contain a Url from browse_albums().
        // Fetch the image bytes for display.
        match &album.cover_source {
            Some(CoverSource::Url(url)) => {
                let resp = self
                    .http_client
                    .get(url)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(|e| self.err("cover art fetch")(e.without_url().into()))?;
                let bytes = crate::online::read_capped_response(resp, MAX_IMAGE_BYTES)
                    .await
                    .map_err(|e| ProviderError::Io(format!("Subsonic cover art read: {e}")))?;
                Ok(Some(bytes))
            }
            _ => {
                // Try to get cover art from the first track's album ID.
                if let Some(first_track) = album.tracks.first() {
                    // A Subsonic song id is stored in `path`; it doubles as a cover art id.
                    match self
                        .client
                        .get_cover_art(&first_track.path.to_string_lossy(), Some(300))
                        .await
                    {
                        Ok(bytes) => Ok(Some(bytes.to_vec())),
                        Err(e) => {
                            tracing::warn!(
                                "Subsonic cover art for '{}': {}",
                                album.name,
                                describe_error(&self.config.url, "getCoverArt", &e)
                            );
                            Ok(None)
                        }
                    }
                } else {
                    Ok(None)
                }
            }
        }
    }

    async fn get_lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        // The Subsonic song id lives in `path` (see `child_to_track`).
        let song_id = track.path.to_string_lossy();
        // Try getLyricsBySongId first (OpenSubsonic extension).
        match self.client.get_lyrics_by_song_id(&song_id, None).await {
            Ok(list) => {
                if let Some(lyrics) = lyrics::choose(&list) {
                    return Ok(Some(lyrics));
                }
            }
            Err(e) => {
                tracing::debug!(
                    "getLyricsBySongId not available: {}",
                    describe_error(&self.config.url, "getLyricsBySongId", &e)
                );
            }
        }

        // Fallback: legacy getLyrics with artist + title.
        match self
            .client
            .get_lyrics(Some(&track.artist), Some(&track.title))
            .await
        {
            Ok(lyrics) => {
                if let Some(text) = lyrics.value
                    && !text.trim().is_empty()
                {
                    return Ok(Some(Lyrics::Unsynced(text)));
                }
            }
            Err(e) => {
                tracing::debug!(
                    "getLyrics not available: {}",
                    describe_error(&self.config.url, "getLyrics", &e)
                );
            }
        }

        Ok(None)
    }

    /// Does nothing: the catalogue is read from the server on demand, and a
    /// server rescan is [`SubsonicProvider::start_scan`], an explicit action.
    async fn sync_library(&self, _progress: Arc<ScanProgress>) -> Result<usize, ProviderError> {
        Ok(0)
    }

    // --- Playlists ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_playlists(&self) -> Result<Vec<Playlist>, ProviderError> {
        let playlists = self
            .client
            .get_playlists(None)
            .await
            .map_err(self.err("getPlaylists"))?;

        Ok(playlists
            .into_iter()
            .map(|p| Playlist {
                id: p.id,
                name: p.name,
                tracks: Vec::new(),
                track_count: super::non_negative(p.song_count.unwrap_or(0)),
                total_duration: Duration::from_secs(super::non_negative(p.duration.unwrap_or(0))),
            })
            .collect())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_playlist(&self, id: &str) -> Result<Playlist, ProviderError> {
        let id_owned = id.to_string();
        let p = self
            .client
            .get_playlist(&id_owned)
            .await
            .map_err(self.err("getPlaylist"))?;

        let tracks: Vec<Track> = p.entry.iter().map(|s| self.child_to_track(s)).collect();
        let total_duration = tracks.iter().map(|t| t.duration).sum();

        Ok(Playlist {
            id: p.id,
            name: p.name,
            track_count: tracks.len() as u32,
            total_duration,
            tracks,
        })
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn create_playlist(&self, name: &str) -> Result<Playlist, ProviderError> {
        let name_owned = name.to_string();
        let p = self
            .client
            .create_playlist(None, Some(&name_owned), &[])
            .await
            .map_err(self.err("createPlaylist"))?;

        Ok(Playlist {
            id: p.id,
            name: p.name,
            tracks: Vec::new(),
            track_count: 0,
            total_duration: Duration::ZERO,
        })
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn delete_playlist(&self, id: &str) -> Result<(), ProviderError> {
        let id_owned = id.to_string();
        self.client
            .delete_playlist(&id_owned)
            .await
            .map_err(self.err("deletePlaylist"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn rename_playlist(&self, id: &str, new_name: &str) -> Result<(), ProviderError> {
        let id_owned = id.to_string();
        let name_owned = new_name.to_string();
        self.client
            .update_playlist(
                &id_owned,
                &opensubsonic::UpdatePlaylistOptions::new().name(name_owned.as_str()),
            )
            .await
            .map_err(self.err("updatePlaylist"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), ProviderError> {
        // The ids travel in the URL, and proxies in front of a server refuse
        // request lines over 8 KiB.
        for chunk in track_ids.chunks(100) {
            self.client
                .update_playlist(
                    playlist_id,
                    &opensubsonic::UpdatePlaylistOptions::new().add_songs(chunk.iter().cloned()),
                )
                .await
                .map_err(self.err("updatePlaylist"))?;
        }
        Ok(())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        index: usize,
    ) -> Result<(), ProviderError> {
        let pid = playlist_id.to_string();
        let index = i32::try_from(index)
            .map_err(|_| ProviderError::Other(format!("Playlist index {index} out of range")))?;
        self.client
            .update_playlist(
                &pid,
                &opensubsonic::UpdatePlaylistOptions::new().remove_index(index),
            )
            .await
            .map_err(self.err("updatePlaylist"))
    }

    // --- Favorites and ratings ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn toggle_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        let id = track_id.to_string();
        // Check if already starred by fetching the song.
        let song = self
            .client
            .get_song(&id)
            .await
            .map_err(self.err("getSong"))?;

        if song.starred.is_some() {
            // Currently starred → unstar.
            self.client
                .unstar(&[id.as_str()], &[], &[])
                .await
                .map_err(self.err("unstar"))?;
            Ok(false)
        } else {
            // Not starred → star.
            self.client
                .star(&[id.as_str()], &[], &[])
                .await
                .map_err(self.err("star"))?;
            Ok(true)
        }
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn is_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        let id = track_id.to_string();
        let song = self
            .client
            .get_song(&id)
            .await
            .map_err(self.err("getSong"))?;
        Ok(song.starred.is_some())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn set_rating(&self, track_id: &str, rating: u8) -> Result<(), ProviderError> {
        let id = track_id.to_string();
        self.client
            .set_rating(&id, rating as i32)
            .await
            .map_err(self.err("setRating"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_rating(&self, track_id: &str) -> Result<Option<u8>, ProviderError> {
        let id = track_id.to_string();
        let song = self
            .client
            .get_song(&id)
            .await
            .map_err(self.err("getSong"))?;
        Ok(song.user_rating.and_then(rating_from_server))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_favorites(&self) -> Result<Vec<Track>, ProviderError> {
        let starred = self
            .client
            .get_starred2(None)
            .await
            .map_err(self.err("getStarred2"))?;

        let tracks: Vec<Track> = starred
            .song
            .iter()
            .map(|s| self.child_to_track(s))
            .collect();
        Ok(tracks)
    }

    // --- Genres ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_genres(&self) -> Result<Vec<String>, ProviderError> {
        let genres = self
            .client
            .get_genres()
            .await
            .map_err(self.err("getGenres"))?;

        let mut names: Vec<String> = genres.into_iter().map(|g| g.name).collect();
        names.sort();
        Ok(names)
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_tracks_by_genre(&self, genre: &str) -> Result<Vec<Track>, ProviderError> {
        /// The most songs `getSongsByGenre` returns per request.
        const PAGE: i32 = 500;
        let genre_owned = genre.to_string();
        let mut tracks = Vec::new();
        let mut offset = 0;
        for _ in 0..MAX_LIST_PAGES {
            let songs = self
                .client
                .get_songs_by_genre(
                    &genre_owned,
                    &opensubsonic::SongsByGenreOptions::new()
                        .count(PAGE)
                        .offset(offset),
                )
                .await
                .map_err(self.err("getSongsByGenre"))?;
            tracks.extend(songs.iter().map(|s| self.child_to_track(s)));
            if songs.len() < PAGE as usize {
                break;
            }
            offset += PAGE;
        }
        Ok(tracks)
    }

    // --- Artist metadata ---

    /// Serves the server's own artist bio/image (`getArtistInfo2` and the
    /// artist's cover art / `artistImageUrl`) regardless of Aulos's
    /// "fetch artist images and info online" setting — that toggle only
    /// gates Aulos's own Deezer/Wikipedia lookup for Local/MPD, which
    /// would be redundant (and pointlessly slower) next to data the
    /// Subsonic/Navidrome server already curates.
    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_artist_info(
        &self,
        name: &str,
    ) -> Result<Option<crate::library::ArtistInfoResult>, ProviderError> {
        let Some(artist_id) = self.artist_id(name).await? else {
            return Ok(None);
        };

        let detail = self
            .client
            .get_artist(&artist_id)
            .await
            .map_err(self.err("getArtist"))?;

        let bio = self
            .client
            .get_artist_info2(&artist_id, None, None)
            .await
            .ok()
            .and_then(|info| info.biography)
            .map(|b| b.trim().to_string())
            .filter(|b| !b.is_empty());

        // Prefer the server's own cover art (an authenticated URL,
        // already signed by the client, matching `get_cover_art`'s
        // `CoverSource::Url` handling above) over the external
        // `artistImageUrl`, which may be stale or absent on servers
        // that don't scrape one.
        let server_cover = self
            .cover_source_from_id(&detail.cover_art)
            .and_then(|src| match src {
                CoverSource::Url(u) => Some(u),
                CoverSource::LocalFile(_) | CoverSource::MpdAlbumArt(_) => None,
            });
        // The server's own URL is fetched with the provider client (which may
        // accept the server's invalid certificate); `artistImageUrl` points
        // anywhere on the internet, so it gets a verifying client.
        let (image_url, client) = match server_cover {
            Some(url) => (Some(url), self.http_client.clone()),
            None => (
                detail.artist_image_url.clone(),
                crate::http::client(REQUEST_TIMEOUT)
                    .unwrap_or_else(|_| crate::http::async_client()),
            ),
        };

        // The URL may come from the server's own metadata (`artistImageUrl`):
        // fetch only http(s), and never more than an image's worth of bytes.
        let image_bytes = match image_url.filter(|u| crate::online::validate_http_url(u).is_ok()) {
            Some(url) => match client.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    crate::online::read_capped_response(resp, MAX_IMAGE_BYTES)
                        .await
                        .ok()
                }
                _ => None,
            },
            None => None,
        };

        if bio.is_none() && image_bytes.is_none() {
            return Ok(None);
        }

        Ok(Some(crate::library::ArtistInfoResult { bio, image_bytes }))
    }

    #[tracing::instrument(skip(self, track), level = "debug")]
    async fn track_tech_info(
        &self,
        track: &Track,
    ) -> Result<Option<crate::library::tech_info::TechInfo>, ProviderError> {
        // The song ID lives in `track.path` (see `child_to_track`);
        // `source_uri` is only an identity locator, not the song id.
        let song_id = track.path.to_string_lossy().to_string();
        let song = self
            .client
            .get_song(&song_id)
            .await
            .map_err(self.err("getSong"))?;
        Ok(Some(tech_info::song_to_tech_info(&song)))
    }
}

#[cfg(test)]
mod release_type_tests {
    use super::release_type_tag;
    use opensubsonic::data::AlbumWithSongsId3;

    fn album(extra: &str) -> AlbumWithSongsId3 {
        serde_json::from_str(&format!(
            r#"{{"id":"a","name":"n","songCount":0,"duration":0,"created":"2020-01-01T00:00:00Z"{extra}}}"#
        ))
        .expect("valid album JSON")
    }

    #[test]
    fn release_types_and_compilation_flag_become_the_tag() {
        assert_eq!(release_type_tag(&album("")), "");
        assert_eq!(
            release_type_tag(&album(r#","releaseTypes":["Album","Live"]"#)),
            "Album; Live"
        );
        assert_eq!(
            release_type_tag(&album(r#","releaseTypes":["Album"],"isCompilation":true"#)),
            "Album; Compilation"
        );
        assert_eq!(
            release_type_tag(&album(
                r#","releaseTypes":["compilation"],"isCompilation":true"#
            )),
            "compilation"
        );
    }
}

#[cfg(test)]
mod suffix_tests {
    use super::remote_suffix;
    use opensubsonic::data::Child;

    fn song(extra: &str) -> Child {
        serde_json::from_str(&format!(r#"{{"id":"1","title":"t"{extra}}}"#)).expect("valid Child")
    }

    #[test]
    fn suffix_comes_from_the_server_then_the_path_then_the_content_type() {
        assert_eq!(remote_suffix(&song(r#","suffix":".FLAC""#)), "flac");
        assert_eq!(
            remote_suffix(&song(r#","suffix":"","path":"A/B/c.M4a""#)),
            "m4a"
        );
        assert_eq!(
            remote_suffix(&song(r#","contentType":"audio/mpeg; charset=x""#)),
            "mp3"
        );
        assert_eq!(remote_suffix(&song(r#","contentType":"video/x""#)), "");
        assert_eq!(remote_suffix(&song("")), "");
    }
}

#[cfg(test)]
mod timestamp_tests {
    use super::iso_secs;

    #[test]
    fn server_timestamps_become_unix_seconds() {
        assert_eq!(iso_secs(Some("2024-05-01T12:00:00.000Z")), 1_714_564_800);
        assert_eq!(iso_secs(Some("2024-05-01T14:00:00+02:00")), 1_714_564_800);
        assert_eq!(iso_secs(Some("garbage")), 0);
        assert_eq!(iso_secs(None), 0);
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use opensubsonic::{Error, SubsonicApiError};

    fn api(code: i32) -> Error {
        Error::Api(SubsonicApiError {
            code,
            message: "nope".into(),
            help_url: None,
        })
    }

    #[test]
    fn credential_api_codes_map_to_unauthorized() {
        for code in [40, 41, 42, 43, 44] {
            let error = classify("http://h", "ping", &api(code), ProviderError::Io);
            assert!(matches!(error, ProviderError::Unauthorized(_)), "{code}");
        }
    }

    #[test]
    fn other_api_codes_keep_the_callers_error() {
        for code in [0, 10, 20, 30, 50, 60, 70] {
            let error = classify("http://h", "ping", &api(code), ProviderError::Io);
            assert!(matches!(error, ProviderError::Io(_)), "{code}");
        }
        let parse = Error::Parse("x".into());
        let error = classify("http://h", "ping", &parse, ProviderError::NotConnected);
        assert!(matches!(error, ProviderError::NotConnected(_)));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod connection_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serves `answers` (status line, JSON body) to successive requests.
    async fn serve(answers: Vec<(&'static str, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    const PONG: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;
    const WRONG_PASSWORD: &str = r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#;

    #[tokio::test]
    async fn a_server_that_answers_ping_connects() {
        let url = serve(vec![("200 OK", PONG)]).await;
        assert_eq!(test_connection(&url, "u", "p", false).await, Ok(()));
    }

    #[tokio::test]
    async fn api_errors_keep_the_servers_own_message() {
        let url = serve(vec![("200 OK", WRONG_PASSWORD)]).await;
        let error = test_connection(&url, "u", "bad", false)
            .await
            .expect_err("rejected");
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error:?}");
        assert!(
            error.to_string().contains("Wrong username or password"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn an_http_401_is_a_credential_rejection() {
        let url = serve(vec![("401 Unauthorized", "")]).await;
        let error = test_connection(&url, "u", "p", false)
            .await
            .expect_err("unauthorized");
        assert!(matches!(error, ProviderError::Unauthorized(_)), "{error:?}");
    }

    #[tokio::test]
    async fn http_status_errors_name_the_host_and_status() {
        let url = serve(vec![("503 Service Unavailable", "")]).await;
        let error = test_connection(&url, "u", "p", false)
            .await
            .expect_err("unavailable");
        assert!(matches!(error, ProviderError::Other(_)), "{error:?}");
        let error = error.to_string();
        assert!(error.contains("503"), "{error}");
        assert!(error.contains("127.0.0.1"), "{error}");
    }

    #[tokio::test]
    async fn transport_errors_do_not_leak_the_request_credentials() {
        // A scheme reqwest rejects fails the request without any network.
        let failure = reqwest::Client::new()
            .get("ftp://127.0.0.1/rest/ping?u=alice&t=secret&s=salt")
            .send()
            .await
            .expect_err("unsupported scheme");
        let message = describe_error(
            "http://127.0.0.1",
            "ping",
            &opensubsonic::Error::Http(failure),
        );
        assert!(!message.contains("secret"), "{message}");
        assert!(!message.contains("salt"), "{message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rating_from_server_drops_unrated_and_out_of_range() {
        assert_eq!(rating_from_server(0), None);
        assert_eq!(rating_from_server(-3), None);
        assert_eq!(rating_from_server(4), Some(4));
        assert_eq!(rating_from_server(300), None);
    }
}
