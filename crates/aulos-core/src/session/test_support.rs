// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Deterministic [`Session`] fixtures for unit tests: no audio device, no
//! provider, no network and nothing under the user's data or config
//! directories (scratch files go to a per-process directory below the
//! system temp dir).

use super::{
    ARTIST_INFO_CONCURRENCY, ArtistInfoState, ConfigState, ConvertState, EqualizerState, IconState,
    MaintenanceState, PlaybackState, PlaylistsState, ProvidersState, QueueMemory, RadioState,
    Session,
};
use crate::config::Config;
use crate::library::artist_info::ArtistInfoStore;
use crate::library::history::LOCAL_PROVIDER;
use crate::library::home_state::HomeState;
use crate::library::palette::CoverByteCache;
use crate::library::properties::PropertiesState;
use crate::library::state::LibraryState;
use crate::library::{Album, Artist, Lyrics, Track};
use crate::online::scrobble::ScrobbleController;
use crate::player::eq_presets::EqPresetManager;
use crate::player::extras::PlaybackExtrasState;
use crate::player::saved_queue::QueueStore;
use crate::provider::{MusicProvider, ProviderError, ProviderRegistry, ProviderType};
use crate::tagger::TaggerState;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Semaphore;

/// A fresh scratch directory (created) unique to the caller.
pub(super) fn scratch_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aulos-session-tests-{}/{name}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

/// A session with the default settings and nothing loaded; settings are
/// not persisted.
pub(super) fn test_session() -> Session {
    session_with(None, Config::default())
}

/// A session whose settings are persisted into a scratch directory (so
/// `config.save()` really queues a write; after `config.flush()` the file is
/// at `config.path`).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn test_session_persisting() -> Session {
    let path = scratch_dir("config").join("settings.ron");
    session_with(Some(path), Config::default())
}

// The browser keeps the presets and the settings in `localStorage`: no scratch files for them.
#[cfg(not(target_arch = "wasm32"))]
fn preset_manager(scratch: &std::path::Path) -> EqPresetManager {
    EqPresetManager::new(scratch.join("eq_presets")).expect("eq presets dir")
}

#[cfg(target_arch = "wasm32")]
fn preset_manager(_scratch: &std::path::Path) -> EqPresetManager {
    EqPresetManager::in_browser()
}

#[cfg(not(target_arch = "wasm32"))]
fn config_state(path: Option<PathBuf>, config: Config) -> ConfigState {
    ConfigState::new(path, config)
}

#[cfg(target_arch = "wasm32")]
fn config_state(_path: Option<PathBuf>, config: Config) -> ConfigState {
    ConfigState::new(config)
}

fn session_with(config_path: Option<PathBuf>, config: Config) -> Session {
    let scratch = scratch_dir("state");
    Session {
        providers: ProvidersState {
            registry: ProviderRegistry::new(),
            #[cfg(not(target_arch = "wasm32"))]
            mpd_providers: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            mpd_generation: 0,
            #[cfg(not(target_arch = "wasm32"))]
            mpd_connections: 0,
            subsonic_providers: Vec::new(),
            provider_list: Vec::new(),
            active_index: None,
            manually_switched: false,
            mpd_edit_states: Vec::new(),
            mpd_connection_status: Vec::new(),
            subsonic_edit_states: Vec::new(),
            subsonic_connection_status: Vec::new(),
            provider_errors: HashMap::new(),
        },
        library: LibraryState::default(),
        playback: PlaybackState {
            player: None,
            position: Duration::ZERO,
            current_track: None,
            mpris: None,
            pre_mute_volume: None,
            scrobble: ScrobbleController::with_queue_path(&config, scratch.join("scrobbles.json")),
            lyrics: None,
            lyrics_loading: false,
            output_devices: None,
            output_devices_scanning: false,
            output_devices_at: None,
            open_files: Default::default(),
            extras: PlaybackExtrasState::default(),
            window_focused: false,
            seeking: false,
            autoplay_pending: false,
            queue_memory: QueueMemory::new(QueueStore::nowhere()),
            #[cfg(feature = "visualizer")]
            pcm_buffer: Arc::new(std::sync::Mutex::new(crate::player::pcm::PcmBuffer::new(
                8192,
            ))),
            #[cfg(feature = "visualizer")]
            mpd_playing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "visualizer")]
            capture_wanted: false,
        },
        cover_bytes: CoverByteCache::new(),
        playlists: PlaylistsState::default(),
        home: HomeState::default(),
        podcasts: Default::default(),
        radio: RadioState::new(),
        equalizer: EqualizerState {
            preset: None,
            preset_manager: preset_manager(&scratch),
            all_presets: Vec::new(),
            active_preset_name: None,
            dirty: false,
            headphone_profiles: Default::default(),
            headphone_profiles_loading: false,
            headphone_profiles_error: None,
        },
        artist_info: ArtistInfoState {
            store: Arc::new(ArtistInfoStore::open(&scratch)),
            semaphore: Arc::new(Semaphore::new(ARTIST_INFO_CONCURRENCY)),
            bios: HashMap::new(),
            pending: HashSet::new(),
            negative: HashSet::new(),
            photos: HashSet::new(),
        },
        icons: IconState::default(),
        convert: ConvertState::new(),
        tagger: TaggerState::new(),
        properties: PropertiesState::default(),
        maintenance: MaintenanceState::default(),
        config: config_state(config_path, config),
    }
}

/// A local-library track with the given id.
pub(crate) fn track(id: i64) -> Track {
    Track {
        id,
        path: PathBuf::from(format!("/music/{id}.flac")),
        title: format!("title {id}"),
        artist: "artist".into(),
        album_artist: String::new(),
        album: "album".into(),
        genre: String::new(),
        track_number: 1,
        disc_number: 1,
        year: 0,
        duration: Duration::from_secs(200),
        bitrate: 0,
        sample_rate: 0,
        provider_id: LOCAL_PROVIDER.into(),
        source_uri: String::new(),
        is_favorite: false,
        rating: None,
        rg_track_gain: None,
        rg_album_gain: None,
        bit_depth: 0,
        release_type: String::new(),
        suffix: String::new(),
        added_at: 0,
        favorited_at: 0,
    }
}

/// A registrable provider with no library, for tests of how the session
/// routes work to the provider a track belongs to.
pub(super) struct StubProvider {
    pub id: &'static str,
    pub kind: ProviderType,
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl MusicProvider for StubProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn name(&self) -> &str {
        self.id
    }
    fn provider_type(&self) -> ProviderType {
        self.kind
    }
    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
        Ok(Vec::new())
    }
    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError> {
        Ok(Vec::new())
    }
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        Ok(Vec::new())
    }
    async fn search(&self, _query: &str) -> Result<Vec<Track>, ProviderError> {
        Ok(Vec::new())
    }
    async fn get_cover_art(&self, _album: &Album) -> Result<Option<Vec<u8>>, ProviderError> {
        Ok(None)
    }
    async fn get_lyrics(&self, _track: &Track) -> Result<Option<Lyrics>, ProviderError> {
        Ok(None)
    }
    async fn sync_library(
        &self,
        _progress: Arc<crate::library::scan_progress::ScanProgress>,
    ) -> Result<usize, ProviderError> {
        Ok(0)
    }
}

/// A session with the local library active and a Subsonic provider `"sub"`
/// registered beside it, plus a track of that provider whose key (`"7"`)
/// equals the id of the local track 7.
pub(super) fn session_with_two_sources() -> (Session, Track) {
    let mut session = test_session();
    let db = crate::library::LibraryDb::open_memory().expect("db");
    let local = crate::provider::local::LocalProvider::new(db, Vec::new());
    session.providers.registry.register(Arc::new(local));
    session.providers.registry.register(Arc::new(StubProvider {
        id: "sub",
        kind: ProviderType::Subsonic,
    }));
    assert!(session.providers.registry.set_active("local"));
    let mut remote = track(7);
    remote.provider_id = "sub".into();
    remote.path = "7".into();
    (session, remote)
}
