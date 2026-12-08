// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Music provider abstraction layer.
//!
//! Defines the [`MusicProvider`] trait that all music sources implement,
//! and the [`ProviderRegistry`] that manages active providers.

pub mod local;
// MPD needs TCP sockets and a tokio runtime; its browser transport (a
// WebSocket bridge) would be a separate provider. The MPD event types
// (`mpd_events`) are plain data and exist everywhere. Subsonic is plain HTTP,
// so it runs on `fetch` in the browser.
#[cfg(not(target_arch = "wasm32"))]
pub mod mpd;
pub mod mpd_events;
#[cfg(not(target_arch = "wasm32"))]
pub mod mpd_streams;
#[cfg(not(target_arch = "wasm32"))]
pub mod soulseek;
pub mod subsonic;

use crate::library::scan_progress::ScanProgress;
use crate::library::{Album, Artist, Lyrics, Track};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// The type of a music provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderType {
    /// Local filesystem (scanned directories, cpal-based playback).
    Local,
    /// MPD server (remote library, server-side playback).
    Mpd,
    /// OpenSubsonic-compatible server (HTTP API, client-side streaming).
    Subsonic,
    /// Soulseek through an orfd daemon (live search, peers' shares, streamed).
    Soulseek,
}

impl fmt::Display for ProviderType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => write!(f, "Local"),
            Self::Mpd => write!(f, "MPD"),
            Self::Subsonic => write!(f, "Subsonic"),
            Self::Soulseek => write!(f, "Soulseek"),
        }
    }
}

/// Errors from provider operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The provider is not connected or not available.
    NotConnected(String),
    /// The server rejected the credentials (a Subsonic API error 40-44, or
    /// HTTP 401/403): signing in again is the way out, not retrying.
    Unauthorized(String),
    /// A network or I/O error occurred.
    Io(String),
    /// The operation is not supported by this provider.
    NotSupported(String),
    /// A database error occurred.
    Database(String),
    /// Any other error.
    Other(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected(msg) => write!(f, "not connected: {msg}"),
            Self::Unauthorized(msg) => write!(f, "{msg}"),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::NotSupported(msg) => write!(f, "not supported: {msg}"),
            Self::Database(msg) => write!(f, "database error: {msg}"),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// Container label for a file suffix reported by a remote server (Subsonic
/// `suffix`, the extension of an MPD path), in the same spelling the local
/// probe uses (`"FLAC"`, `"MPEG-4 (M4A)"`…). Unknown suffixes are upper-cased.
pub(crate) fn container_from_suffix(suffix: &str) -> Option<String> {
    let suffix = suffix.trim().trim_start_matches('.').to_ascii_lowercase();
    let label = match suffix.as_str() {
        "" => return None,
        "flac" => "FLAC",
        "mp3" => "MP3",
        "m4a" | "m4b" | "mp4" | "alac" => "MPEG-4 (M4A)",
        "aac" => "AAC (ADTS)",
        "ogg" | "oga" => "Ogg",
        "opus" => "Ogg Opus",
        "wav" | "wave" => "WAV",
        "aif" | "aiff" | "aifc" => "AIFF",
        "wv" => "WavPack",
        "ape" => "Monkey's Audio",
        "dsf" => "DSF",
        "dff" => "DFF",
        "wma" => "WMA (ASF)",
        other => return Some(other.to_ascii_uppercase()),
    };
    Some(label.to_string())
}

/// Whether a file suffix denotes a lossless format; `None` when the suffix
/// alone cannot tell (`m4a` may hold ALAC or AAC, `wv` may be hybrid).
pub(crate) fn lossless_from_suffix(suffix: &str) -> Option<bool> {
    match suffix
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase()
        .as_str()
    {
        "flac" | "wav" | "wave" | "aif" | "aiff" | "aifc" | "ape" | "dsf" | "dff" | "alac" => {
            Some(true)
        }
        "mp3" | "ogg" | "oga" | "opus" | "aac" | "wma" => Some(false),
        _ => None,
    }
}

/// The bit depth to trust from a server's `bitDepth` (OpenSubsonic), given
/// the file suffix and `bitRate`. `None` when the server says nothing, or
/// the file is lossy, whose "depth" is a decoder detail.
///
/// An `m4a` is ambiguous (ALAC or AAC), and the servers' tag reader (TagLib,
/// in Navidrome) takes an AAC file's depth from the 16-bit sample size in its
/// MP4 sample entry, so AAC is reported as 16-bit. A bitrate below any
/// real AAC stream's ceiling therefore marks an `m4a` depth as untrustworthy.
pub(crate) fn server_bit_depth(
    suffix: &str,
    bit_depth: Option<i32>,
    bitrate_kbps: Option<i32>,
) -> Option<u32> {
    /// The highest bitrate AAC is encoded at in practice (iTunes tops out at
    /// 320 kbps); ALAC at CD quality averages several hundred more.
    const AAC_CEILING_KBPS: i32 = 512;
    let bits = u32::try_from(bit_depth?).ok().filter(|&b| b > 0)?;
    match lossless_from_suffix(suffix) {
        Some(false) => None,
        Some(true) => Some(bits),
        None => {
            let aac_like = matches!(suffix, "m4a" | "m4b" | "mp4")
                && bitrate_kbps.is_some_and(|b| b > 0 && b <= AAC_CEILING_KBPS);
            (!aac_like).then_some(bits)
        }
    }
}

/// A count, year or duration reported by a server or tag as a signed or
/// oversized number, as an unsigned value: anything that does not fit
/// (negative, too large) is treated as unknown (0) instead of wrapping.
pub(crate) fn non_negative<T, U>(value: T) -> U
where
    U: TryFrom<T> + Default,
{
    U::try_from(value).unwrap_or_default()
}

/// Conventional channel-layout name for a channel count.
pub(crate) fn channel_layout_name(channels: u32) -> Option<String> {
    Some(
        match channels {
            1 => "Mono",
            2 => "Stereo",
            3 => "3.0",
            4 => "4.0",
            5 => "5.0",
            6 => "5.1",
            7 => "6.1",
            8 => "7.1",
            _ => return None,
        }
        .to_string(),
    )
}

impl From<String> for ProviderError {
    fn from(s: String) -> Self {
        Self::Other(s)
    }
}

/// Wrap a network/protocol error into `ProviderError::Io`, labeled with the
/// backend name and the failing operation.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn wrap_err<E: fmt::Display>(
    backend: &str,
    op: &str,
) -> impl FnOnce(E) -> ProviderError {
    let backend = backend.to_string();
    let op = op.to_string();
    move |e| ProviderError::Io(format!("{backend} {op}: {e}"))
}

/// Common interface for all music providers.
///
/// Each provider manages a library of tracks, albums, and artists, and can
/// resolve audio sources for playback. Implementations must be `Send + Sync`
/// to work with async runtimes and the UI task system.
///
/// Everything that does I/O is `async`, so a network provider never blocks a
/// thread (there is only one in the browser). Natively the futures are
/// `Send`; on wasm32 they are not (`fetch` futures hold JS handles). Database
/// and file-system work belongs on [`crate::task::spawn_blocking`].
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
pub trait MusicProvider: Send + Sync {
    /// Unique identifier for this provider instance (e.g., "local", "mpd-home").
    fn id(&self) -> &str;

    /// Human-readable name (e.g., "Local Music", "Home MPD Server").
    fn name(&self) -> &str;

    /// The type of this provider.
    fn provider_type(&self) -> ProviderType;

    /// Browse all albums from this provider's library.
    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError>;

    /// Browse all artists from this provider's library.
    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError>;

    /// Browse all tracks from this provider's library.
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError>;

    /// Search tracks matching the given query string.
    async fn search(&self, query: &str) -> Result<Vec<Track>, ProviderError>;

    /// Get cover art bytes for an album, if available.
    async fn get_cover_art(&self, album: &Album) -> Result<Option<Vec<u8>>, ProviderError>;

    /// Get lyrics for a track, if available.
    async fn get_lyrics(&self, track: &Track) -> Result<Option<Lyrics>, ProviderError>;

    /// Synchronize / refresh the provider's library.
    /// Returns the number of tracks added or updated.
    ///
    /// Providers that can tell how far along they are report it through
    /// `progress`; the others leave it untouched.
    async fn sync_library(&self, progress: Arc<ScanProgress>) -> Result<usize, ProviderError>;

    // --- Playlist methods (optional, default: NotSupported) ---

    /// List all playlists from this provider.
    async fn list_playlists(&self) -> Result<Vec<crate::library::Playlist>, ProviderError> {
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Get a playlist with its tracks.
    async fn get_playlist(&self, id: &str) -> Result<crate::library::Playlist, ProviderError> {
        let _ = id;
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Create a new playlist with the given name.
    async fn create_playlist(&self, name: &str) -> Result<crate::library::Playlist, ProviderError> {
        let _ = name;
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Delete a playlist by ID.
    async fn delete_playlist(&self, id: &str) -> Result<(), ProviderError> {
        let _ = id;
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Rename a playlist.
    async fn rename_playlist(&self, id: &str, new_name: &str) -> Result<(), ProviderError> {
        let _ = (id, new_name);
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Add tracks to a playlist.
    async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), ProviderError> {
        let _ = (playlist_id, track_ids);
        Err(ProviderError::NotSupported("playlists".into()))
    }

    /// Grid thumbnails persisted by an earlier launch, by album key.
    /// Providers without a library database have none.
    fn cached_thumbs(
        &self,
    ) -> std::collections::HashMap<String, crate::library::covers::CachedThumb> {
        std::collections::HashMap::new()
    }

    /// Persists freshly decoded thumbnails and forgets those of albums not in
    /// `keep`. A failure only costs a re-decode next launch, so it is logged.
    fn store_thumbs(
        &self,
        entries: &[(String, crate::library::covers::CachedThumb)],
        keep: &std::collections::HashSet<String>,
    ) {
        let _ = (entries, keep);
    }

    /// Removes the track at 0-based `index` of a playlist. Entries are
    /// addressed by position because a track can appear more than once.
    async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        index: usize,
    ) -> Result<(), ProviderError> {
        let _ = (playlist_id, index);
        Err(ProviderError::NotSupported("playlist track removal".into()))
    }

    /// Moves the track at `from` to final index `to` (both 0-based).
    async fn move_in_playlist(
        &self,
        playlist_id: &str,
        from: usize,
        to: usize,
    ) -> Result<(), ProviderError> {
        let _ = (playlist_id, from, to);
        Err(ProviderError::NotSupported("playlist reordering".into()))
    }

    // --- Favorites and ratings methods (optional, default: not supported) ---

    /// Toggle favorite status for a track (by source_uri or provider-specific ID).
    async fn toggle_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        let _ = track_id;
        Err(ProviderError::NotSupported("favorites".into()))
    }

    /// Check if a track is a favorite.
    async fn is_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        let _ = track_id;
        Ok(false)
    }

    /// Set a rating (1-5) for a track. Pass 0 to clear.
    async fn set_rating(&self, track_id: &str, rating: u8) -> Result<(), ProviderError> {
        let _ = (track_id, rating);
        Err(ProviderError::NotSupported("ratings".into()))
    }

    /// Get the rating for a track.
    async fn get_rating(&self, track_id: &str) -> Result<Option<u8>, ProviderError> {
        let _ = track_id;
        Ok(None)
    }

    /// List all favorite tracks.
    async fn list_favorites(&self) -> Result<Vec<Track>, ProviderError> {
        Err(ProviderError::NotSupported("favorites".into()))
    }

    // --- Genre methods (optional, default: empty) ---

    /// List all distinct genres from this provider.
    async fn list_genres(&self) -> Result<Vec<String>, ProviderError> {
        Ok(Vec::new())
    }

    /// Get all tracks matching the given genre.
    async fn get_tracks_by_genre(&self, genre: &str) -> Result<Vec<Track>, ProviderError> {
        let _ = genre;
        Ok(Vec::new())
    }

    // --- Artist metadata (optional, default: not supported) ---

    /// Fetch provider-native artist metadata (bio + image), if this
    /// provider serves its own (currently only `SubsonicProvider`, from
    /// the server's `getArtistInfo2`/cover art). The default
    /// `NotSupported` tells `crate::library::artist_info` callers to fall
    /// back to Aulos's own Deezer/Wikipedia lookup instead, gated by
    /// `Config::fetch_artist_bio` / `Config::fetch_artist_photos`.
    async fn get_artist_info(
        &self,
        name: &str,
    ) -> Result<Option<crate::library::ArtistInfoResult>, ProviderError> {
        let _ = name;
        Err(ProviderError::NotSupported("artist_info".into()))
    }

    // --- Technical properties (optional, default: nothing beyond the Track) ---

    /// Technical data of a remote track for the Properties drawer (a network
    /// round trip). `Ok(None)` — the default — means this provider
    /// has nothing beyond what the [`Track`] already carries (the local
    /// provider's files are probed directly by `library::tech_info::probe`).
    async fn track_tech_info(
        &self,
        track: &Track,
    ) -> Result<Option<crate::library::tech_info::TechInfo>, ProviderError> {
        let _ = track;
        Ok(None)
    }
}

/// Manages all registered music providers.
///
/// Wraps providers in `Arc` so they can be shared with async tasks for
/// background library loading, scanning, and cover art fetching.
pub struct ProviderRegistry {
    providers: HashMap<String, Arc<dyn MusicProvider>>,
    active_provider_id: String,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRegistry {
    /// Create a new empty registry.
    pub fn new() -> Self {
        Self {
            providers: HashMap::new(),
            active_provider_id: String::new(),
        }
    }

    /// Register a provider. If this is the first provider, it becomes active.
    pub fn register(&mut self, provider: Arc<dyn MusicProvider>) {
        let id = provider.id().to_string();
        if self.providers.is_empty() {
            self.active_provider_id = id.clone();
        }
        self.providers.insert(id, provider);
    }

    /// Get a provider by its ID.
    pub fn get(&self, id: &str) -> Option<&dyn MusicProvider> {
        self.providers.get(id).map(|p| p.as_ref())
    }

    /// Get a shared reference to a provider for use in async tasks.
    pub fn get_shared(&self, id: &str) -> Option<Arc<dyn MusicProvider>> {
        self.providers.get(id).cloned()
    }

    /// Get a shared reference to the currently active provider.
    pub fn active_shared(&self) -> Option<Arc<dyn MusicProvider>> {
        self.get_shared(&self.active_provider_id)
    }

    /// Get the currently active provider (used for library browsing).
    pub fn active(&self) -> Option<&dyn MusicProvider> {
        self.get(&self.active_provider_id)
    }

    /// Set the active provider by ID. Returns false if the ID is not registered.
    pub fn set_active(&mut self, id: &str) -> bool {
        if self.providers.contains_key(id) {
            self.active_provider_id = id.to_string();
            true
        } else {
            false
        }
    }

    /// Get the active provider ID.
    pub fn active_id(&self) -> &str {
        &self.active_provider_id
    }

    /// Remove all providers of a given type.
    pub fn remove_by_type(&mut self, ptype: ProviderType) {
        self.providers.retain(|_, p| p.provider_type() != ptype);
        // If the active provider was removed, fall back to the local library,
        // else the first remaining id in sorted order (a `HashMap` has none).
        if !self.providers.contains_key(&self.active_provider_id) {
            self.active_provider_id = if self.providers.contains_key("local") {
                "local".to_owned()
            } else {
                self.providers.keys().min().cloned().unwrap_or_default()
            };
        }
    }

    /// List all registered provider IDs and names: the local library first,
    /// then the servers by name (a `HashMap` has no order of its own, and
    /// the source switcher must not reshuffle between launches).
    pub fn list(&self) -> Vec<(String, String, ProviderType)> {
        let mut list: Vec<_> = self
            .providers
            .values()
            .map(|p| (p.id().to_string(), p.name().to_string(), p.provider_type()))
            .collect();
        list.sort_by_cached_key(|(id, name, kind)| {
            (
                *kind != ProviderType::Local,
                name.to_lowercase(),
                id.clone(),
            )
        });
        list
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn non_negative_maps_unrepresentable_values_to_zero() {
        assert_eq!(super::non_negative::<i32, u32>(-1), 0);
        assert_eq!(super::non_negative::<i32, u64>(-5), 0);
        assert_eq!(super::non_negative::<u64, u32>(u64::MAX), 0);
        assert_eq!(super::non_negative::<i32, u32>(7), 7);
    }

    use super::server_bit_depth;

    #[test]
    fn server_bit_depth_trusts_lossless_and_drops_lossy() {
        assert_eq!(server_bit_depth("flac", Some(24), Some(900)), Some(24));
        assert_eq!(server_bit_depth("mp3", Some(16), Some(320)), None);
        assert_eq!(server_bit_depth("flac", None, None), None);
        assert_eq!(server_bit_depth("flac", Some(0), None), None);
    }

    #[test]
    fn an_m4a_depth_at_aac_bitrates_is_the_16_bit_sample_entry_not_a_lossless_depth() {
        assert_eq!(server_bit_depth("m4a", Some(16), Some(256)), None);
        assert_eq!(server_bit_depth("m4a", Some(16), Some(980)), Some(16));
        // No bitrate to tell them apart: keep what the server says.
        assert_eq!(server_bit_depth("m4a", Some(24), None), Some(24));
        assert_eq!(server_bit_depth("wv", Some(16), Some(300)), Some(16));
    }
}
