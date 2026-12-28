// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Soulseek through an orfd daemon.
//!
//! The Soulseek network has no catalogue to list: the library of this provider is the shares
//! of the peers the entry names (each shared folder is an album), and everything else is
//! found with a live search. A track's audio is streamed: playing it asks the daemon for a
//! stream (`POST /streams`) and plays its URL, which serves the file while it is still being
//! fetched from the peer.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use orf_api::client::{Auth, Client};
use orf_api::v1::{API_PREFIX, SearchRequest, SearchStatus, StreamInfo, StreamRequest};
use orf_api::{SharedFile, SharedListing};

use super::{MusicProvider, ProviderError, ProviderType, container_from_suffix};
use crate::config::SoulseekConfigEntry;
use crate::library::scan_progress::ScanProgress;
use crate::library::{Album, Artist, Lyrics, Track, TrackSource, suffix_of};

/// How long a live search runs.
const SEARCH_SECS: u32 = 6;
/// How many peers' answers end a search early.
const SEARCH_RESPONSES: u32 = 60;
/// How long opening a stream may take: the daemon answers at once when it is up.
const STREAM_OPEN_TIMEOUT: Duration = Duration::from_secs(5);

/// Suffixes of files worth listing: what the player decodes.
const AUDIO: &[&str] = &[
    "flac", "mp3", "ogg", "oga", "opus", "m4a", "aac", "wav", "aif", "aiff", "wv", "ape", "dsf",
    "dff",
];

/// Where and how to ask a daemon for streams, by provider id: a track holds no credential.
struct Endpoint {
    base: String,
    api_key: Option<String>,
}

static ENDPOINTS: LazyLock<Mutex<std::collections::HashMap<String, Weak<Endpoint>>>> =
    LazyLock::new(Mutex::default);

/// What the player plays for a Soulseek `track`: asks the daemon for a stream now, and returns
/// its URL. Blocking: it runs where the track source is resolved, and the daemon answers at
/// once (the transfer proceeds behind the stream).
#[must_use]
pub fn stream_source(track: &Track) -> TrackSource {
    let unplayable = || TrackSource::HttpStream {
        url: track.source_uri.clone(),
        accept_invalid_certs: false,
        format_hint: None,
        progressive: false,
    };
    let endpoint = ENDPOINTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&*track.provider_id)
        .and_then(Weak::upgrade);
    let Some(endpoint) = endpoint else {
        return unplayable();
    };
    let Some((user, path, size)) = parse_uri(&track.source_uri) else {
        return unplayable();
    };
    let request = StreamRequest {
        user,
        path,
        size,
        free_slot: false,
        next: Vec::new(),
    };
    match open_stream(&endpoint, &request) {
        Ok(info) => TrackSource::HttpStream {
            url: format!("{}{}", endpoint.base, info.url),
            accept_invalid_certs: false,
            format_hint: Some(track.suffix.clone()).filter(|s| !s.is_empty()),
            progressive: info.progressive,
        },
        Err(e) => {
            tracing::warn!("Cannot stream {}: {e}", track.source_uri);
            unplayable()
        }
    }
}

fn open_stream(endpoint: &Endpoint, request: &StreamRequest) -> Result<StreamInfo, String> {
    let mut call = crate::http::blocking_stream()
        .post(format!("{}{API_PREFIX}/streams", endpoint.base))
        // Runs on the player's thread: an unreachable daemon must not stall playback.
        .timeout(STREAM_OPEN_TIMEOUT)
        .json(request);
    if let Some(key) = &endpoint.api_key {
        call = call.header("X-API-Key", key);
    }
    let response = call.send().map_err(|e| e.without_url().to_string())?;
    if !response.status().is_success() {
        return Err(format!("the daemon answered {}", response.status()));
    }
    response.json().map_err(|e| e.without_url().to_string())
}

/// `slsk://user/peer\path?size=N`.
fn uri(user: &str, file: &SharedFile) -> String {
    format!("slsk://{user}/{}?size={}", file.path, file.size)
}

fn parse_uri(uri: &str) -> Option<(String, String, Option<u64>)> {
    let rest = uri.strip_prefix("slsk://")?;
    let (user, rest) = rest.split_once('/')?;
    let (path, size) = match rest.rsplit_once("?size=") {
        Some((path, size)) => (path, size.parse().ok()),
        None => (rest, None),
    };
    Some((user.to_owned(), path.to_owned(), size))
}

/// The file name and the folder of a peer-side path.
fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once(['\\', '/'])
        .map_or(("", path), |(d, f)| (d, f))
}

fn is_audio(path: &str) -> bool {
    AUDIO.contains(&suffix_of(path).as_str())
}

/// `"07 - Title.flac"` → `(7, "Title")`.
fn title_of(file_name: &str) -> (u32, String) {
    let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
    let digits = stem.chars().take_while(char::is_ascii_digit).count();
    let number = stem.get(..digits).and_then(|d| d.parse().ok()).unwrap_or(0);
    let rest = stem
        .get(digits..)
        .unwrap_or(stem)
        .trim_start_matches([' ', '-', '.', '_'])
        .trim();
    let title = if rest.is_empty() { stem } else { rest };
    (number, title.to_owned())
}

/// A folder's name and the artist it suggests: `Artist - Album (1999)` names both; otherwise
/// the artist is the folder above.
fn album_of(folder: &str, user: &str) -> (String, String, u32) {
    let mut parts = folder.rsplit(['\\', '/']).filter(|p| !p.is_empty());
    let name = parts.next().unwrap_or(user);
    let parent = parts.next();
    let (artist, album) = match name.split_once(" - ") {
        Some((artist, album)) => (artist.trim(), album.trim()),
        None => (parent.unwrap_or(user), name),
    };
    let year = album
        .rsplit_once('(')
        .and_then(|(_, y)| y.strip_suffix(')'))
        .and_then(|y| y.parse::<u32>().ok())
        .filter(|y| (1900..2100).contains(y))
        .unwrap_or(0);
    (artist.to_owned(), album.to_owned(), year)
}

/// Soulseek provider backed by an orfd daemon.
pub struct SoulseekProvider {
    id: String,
    name: String,
    provider_id: Arc<str>,
    client: Client,
    users: Vec<String>,
    _endpoint: Arc<Endpoint>,
}

impl SoulseekProvider {
    #[must_use]
    pub fn new(entry: SoulseekConfigEntry) -> Self {
        let base = entry.url.trim_end_matches('/').to_owned();
        let api_key = entry.api_key.filter(|k| !k.is_empty());
        let auth = api_key.clone().map_or(Auth::None, Auth::ApiKey);
        let endpoint = Arc::new(Endpoint {
            base: base.clone(),
            api_key,
        });
        ENDPOINTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(entry.id.clone(), Arc::downgrade(&endpoint));
        Self {
            provider_id: Arc::from(entry.id.as_str()),
            id: entry.id,
            name: entry.name,
            client: Client::new(&base, auth),
            users: entry.users,
            _endpoint: endpoint,
        }
    }

    /// Waits for search `id` to finish (or its deadline), then returns the peers' answers.
    async fn collect_search(
        &self,
        id: &str,
    ) -> Result<Vec<orf_api::SearchResponse>, ProviderError> {
        let deadline = Instant::now() + Duration::from_secs(u64::from(SEARCH_SECS) + 4);
        loop {
            let info = self
                .client
                .search(id)
                .await
                .map_err(|e| unauthorized(&e, "search"))?;
            if info.status != SearchStatus::Running || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        self.client
            .search_responses(id)
            .await
            .map_err(|e| unauthorized(&e, "search"))
    }

    fn track(&self, user: &str, file: &SharedFile, artist: &str, album: &str, year: u32) -> Track {
        let (_, name) = split_path(&file.path);
        let (track_number, title) = title_of(name);
        let suffix = suffix_of(name);
        let lossless = super::lossless_from_suffix(&suffix) == Some(true);
        Track {
            id: 0,
            path: PathBuf::from(&file.path),
            title,
            artist: artist.to_owned(),
            album_artist: artist.to_owned(),
            album: album.to_owned(),
            genre: String::new(),
            track_number,
            disc_number: 0,
            year,
            duration: Duration::from_secs(u64::from(file.duration.unwrap_or(0))),
            bitrate: file.bitrate.unwrap_or(0),
            sample_rate: file.sample_rate.unwrap_or(0),
            bit_depth: if lossless {
                file.bit_depth.unwrap_or(0)
            } else {
                0
            },
            provider_id: Arc::clone(&self.provider_id),
            source_uri: uri(user, file),
            is_favorite: false,
            rating: None,
            rg_track_gain: None,
            rg_album_gain: None,
            release_type: String::new(),
            added_at: 0,
            favorited_at: 0,
            suffix: container_from_suffix(&suffix)
                .map(|_| suffix)
                .unwrap_or_default(),
        }
    }

    /// The folders of a peer's share, as albums.
    fn albums_of(&self, user: &str, files: &[SharedFile]) -> Vec<Album> {
        let mut folders: BTreeMap<&str, Vec<&SharedFile>> = BTreeMap::new();
        for file in files.iter().filter(|f| is_audio(&f.path)) {
            folders
                .entry(split_path(&file.path).0)
                .or_default()
                .push(file);
        }
        folders
            .into_iter()
            .map(|(folder, mut files)| {
                files.sort_by(|a, b| a.path.cmp(&b.path));
                let (artist, album, year) = album_of(folder, user);
                let tracks = files
                    .into_iter()
                    .map(|f| self.track(user, f, &artist, &album, year))
                    .collect();
                Album::new(album, artist, year, tracks, None)
            })
            .collect()
    }

    async fn browse_user(&self, user: &str) -> Result<SharedListing, ProviderError> {
        self.client
            .browse(user)
            .await
            .map_err(|e| unauthorized(&e, &format!("browse of {user}")))
    }
}

fn unauthorized(e: &orf_api::client::Error, what: &str) -> ProviderError {
    match e {
        orf_api::client::Error::Status {
            status: 401 | 403, ..
        } => ProviderError::Unauthorized(format!("Soulseek {what}: {e}")),
        _ => ProviderError::Io(format!("Soulseek {what}: {e}")),
    }
}

#[async_trait::async_trait]
impl MusicProvider for SoulseekProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn provider_type(&self) -> ProviderType {
        ProviderType::Soulseek
    }

    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
        let mut albums = Vec::new();
        let mut answered = false;
        let mut failure = None;
        // Peers come and go: one that cannot be browsed is left out, and only
        // all of them failing (or the daemon refusing the key) is an error.
        for user in &self.users {
            match self.browse_user(user).await {
                Ok(listing) => {
                    answered = true;
                    albums.extend(self.albums_of(user, &listing.files));
                }
                Err(e @ ProviderError::Unauthorized(_)) => return Err(e),
                Err(e) => {
                    tracing::warn!("{e}");
                    failure = Some(e);
                }
            }
        }
        match failure {
            Some(e) if !answered => Err(e),
            _ => Ok(albums),
        }
    }

    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError> {
        let mut by_artist: BTreeMap<String, Vec<Arc<Album>>> = BTreeMap::new();
        for album in self.browse_albums().await? {
            by_artist
                .entry(album.artist.clone())
                .or_default()
                .push(Arc::new(album));
        }
        Ok(by_artist
            .into_iter()
            .map(|(name, albums)| Artist::new(name, albums))
            .collect())
    }

    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        Ok(self
            .browse_albums()
            .await?
            .into_iter()
            .flat_map(|a| {
                a.tracks
                    .into_iter()
                    .map(|t| (*t).clone())
                    .collect::<Vec<_>>()
            })
            .collect())
    }

    /// A live search of the network: the daemon asks the peers, and what they answer within a
    /// few seconds is the result.
    async fn search(&self, query: &str) -> Result<Vec<Track>, ProviderError> {
        let started = self
            .client
            .start_search(&SearchRequest {
                query: query.to_owned(),
                timeout_secs: Some(SEARCH_SECS),
                response_limit: Some(SEARCH_RESPONSES),
                file_limit: None,
                min_upload_speed: None,
                max_queue_length: None,
                min_file_count: None,
            })
            .await
            .map_err(|e| unauthorized(&e, "search"))?;
        let responses = self.collect_search(&started.id).await;
        // Removed on every path, failed polls included, so no search lingers on the daemon.
        let _ = self.client.delete_search(&started.id).await;
        // Best peers first: free slot, then speed.
        let mut responses = responses?;
        responses.sort_by_key(|r| (!r.free_slot, std::cmp::Reverse(r.upload_speed)));
        let tracks = responses
            .iter()
            .flat_map(|response| {
                response
                    .files
                    .iter()
                    .filter(|f| is_audio(&f.path))
                    .map(|f| {
                        let (folder, _) = split_path(&f.path);
                        let (artist, album, year) = album_of(folder, &response.user);
                        self.track(&response.user, f, &artist, &album, year)
                    })
            })
            .collect();
        Ok(tracks)
    }

    async fn get_cover_art(&self, _album: &Album) -> Result<Option<Vec<u8>>, ProviderError> {
        Ok(None)
    }

    async fn get_lyrics(&self, _track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        Ok(None)
    }

    async fn sync_library(&self, _progress: Arc<ScanProgress>) -> Result<usize, ProviderError> {
        Ok(self.browse_tracks().await?.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uri_carries_the_peer_path_and_the_size_through() {
        let file = SharedFile {
            path: "fixture\\Tone?.flac".into(),
            size: 42,
            bitrate: None,
            duration: None,
            sample_rate: None,
            bit_depth: None,
        };
        let parsed = parse_uri(&uri("peer", &file)).unwrap();
        assert_eq!(
            parsed,
            ("peer".into(), "fixture\\Tone?.flac".into(), Some(42))
        );
    }

    #[test]
    fn titles_and_albums_come_from_the_paths() {
        assert_eq!(title_of("07 - Hello.flac"), (7, "Hello".into()));
        assert_eq!(title_of("Hello.mp3"), (0, "Hello".into()));
        assert_eq!(
            album_of("Music\\Artist - Album (1999)", "u"),
            ("Artist".into(), "Album (1999)".into(), 1999)
        );
        assert_eq!(
            album_of("Music\\Band\\Record", "u"),
            ("Band".into(), "Record".into(), 0)
        );
    }
}
