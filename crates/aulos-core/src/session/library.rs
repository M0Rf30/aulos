// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Library workflows of a [`Session`]: scanning and (re)loading the active
//! provider's library, applying the async results (with the staleness rules
//! that make a provider switch or a newer reload supersede in-flight work),
//! watcher-triggered rescans, genres, favourite/rating changes against the
//! provider, and the header search (query, debounce and result refresh).
//!
//! The cover thumbnails and the search results live in the library state
//! ([`crate::library::covers::CoverStore`], `visible_*`); the UI keeps only
//! what is not domain state (image handles, folder tree). Reloads and
//! [`LibraryApplied`] outcomes carry a [`CoverDelta`] saying which handles
//! to rebuild or drop.

use super::Session;
use crate::library::album_sort::AlbumSort;
use crate::library::covers::{CachedThumb, CoverDelta, CoverSet, CoverThumb, ThumbStamp};
use crate::library::search::SEARCH_DEBOUNCE_MS;
use crate::library::state::SortField;
use crate::library::top_tracks::{ArtistTop, TOP_TRACKS_LEN, rank_top_tracks};
use crate::library::{Album, CoverArt, KeyMatcher, LibraryDb, LibraryScanner, Track};
use crate::provider::{MusicProvider, ProviderError, ProviderType};
use crate::task::Effect;
use crate::task::channel_stream;
use futures::channel::mpsc;
use futures::{SinkExt, StreamExt};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Concurrent cover decodes while loading the local library.
#[cfg(not(target_arch = "wasm32"))]
const COVER_DECODE_CONCURRENCY: usize = 4;

/// Albums fetched per batch from a remote provider.
const BATCH_SIZE: usize = 50;

/// Concurrent cover requests while loading a remote library.
const COVER_FETCH_CONCURRENCY: usize = 8;

/// Async results of the library workflows; feed them to
/// [`Session::apply_library_event`].
#[derive(Debug, Clone)]
pub enum LibraryEvent {
    /// A scan finished; `count` tracks were updated. `generation` and
    /// `provider_id` identify the reload/scan it belongs to, so stale
    /// results (superseded by a later reload or a provider switch) are
    /// ignored.
    ScanComplete {
        generation: u64,
        provider_id: String,
        count: usize,
    },
    /// An incremental (watcher) scan finished. Unlike
    /// [`Self::ScanComplete`] it neither supersedes a running scan/reload
    /// nor touches the progress state.
    PathsScanned {
        provider_id: String,
        /// Current rows of the tracks added or updated.
        updated: Vec<Track>,
        /// Paths of the tracks (or folders) that disappeared.
        removed: Vec<String>,
    },
    /// A remote provider's cached library is still current (its server
    /// marker is unchanged), so the full resync was skipped; `favorites`
    /// are the favorite flags that differ from the cache.
    SyncSkipped {
        generation: u64,
        provider_id: String,
        favorites: Vec<(String, bool)>,
    },
    /// The covers of albums already on screen, checked or read from the
    /// files after [`Self::Loaded`] showed the library with the persisted
    /// thumbnails: `found` are new or changed, `none` have no cover (any
    /// thumbnail shown for them is dropped).
    CoversResolved {
        generation: u64,
        provider_id: String,
        found: CoverSet,
        none: Vec<String>,
    },
    /// The library of a database-backed provider, in one piece (its covers
    /// follow as [`Self::CoversResolved`]).
    Loaded {
        generation: u64,
        provider_id: String,
        tracks: Vec<Arc<Track>>,
        albums: Vec<Arc<Album>>,
        covers: CoverSet,
    },
    /// A cached snapshot of a remote provider's library, read from the
    /// local database before its fresh (and possibly slow, hundreds of
    /// albums) network reload completes, so a provider switch or app
    /// restart has something to show immediately. Handled like `Loaded`
    /// and then immediately begins staging, so the following `Batch`/
    /// `LoadComplete` events of the same reload accumulate off to the side
    /// instead of duplicating these rows.
    CacheSeeded {
        generation: u64,
        provider_id: String,
        tracks: Vec<Arc<Track>>,
        albums: Vec<Arc<Album>>,
        covers: CoverSet,
    },
    /// An incremental batch of albums from a remote provider.
    Batch {
        generation: u64,
        provider_id: String,
        albums: Vec<Arc<Album>>,
        covers: CoverSet,
    },
    /// Incremental loading is complete.
    LoadComplete {
        generation: u64,
        provider_id: String,
    },
    /// A (re)load failed or only got part of the library. What is already
    /// visible is kept: a staged refresh is dropped instead of swapped in.
    LoadFailed {
        generation: u64,
        provider_id: String,
        reason: String,
        /// The server rejected the credentials (a typed
        /// [`ProviderError::Unauthorized`]): the UI asks for new ones.
        unauthorized: bool,
    },
    /// The play-count ranking of an artist's tracks (see
    /// [`Session::load_artist_top`]).
    TopTracksLoaded {
        artist: String,
        tracks: Vec<Track>,
    },
    GenresLoaded(Vec<String>),
    GenreTracksLoaded {
        idx: usize,
        tracks: Vec<Track>,
    },
    /// The debounce of the search-query change that bumped the debounce
    /// counter to this value elapsed; ignored if a newer change arrived.
    SearchDebounced(u64),
    /// Result of a favourite toggle; `optimistic` is the state already
    /// applied locally.
    FavoriteToggled {
        /// The provider the track belongs to (not necessarily the active one).
        provider_id: String,
        track_id: String,
        optimistic: bool,
        result: Result<bool, String>,
    },
    /// Result of a rating change; `previous` is restored on error.
    RatingSet {
        provider_id: String,
        track_id: String,
        previous: Option<u8>,
        result: Result<(), String>,
    },
}

/// A started (or skipped) reload/scan.
#[must_use = "the effect does nothing unless the UI runs it, and `covers` must be applied first"]
pub struct Reload {
    /// What starting the reload did to the covers (a reload with nothing
    /// loaded drops them all; batches then fill them in progressively).
    pub covers: CoverDelta,
    pub effect: Effect<LibraryEvent>,
}

impl Reload {
    /// Nothing started.
    pub fn none() -> Self {
        Self::effect(Effect::none())
    }

    fn effect(effect: Effect<LibraryEvent>) -> Self {
        Self {
            covers: CoverDelta::default(),
            effect,
        }
    }
}

/// What [`Session::apply_library_event`] did, for the UI to follow up on.
pub enum LibraryApplied {
    /// Superseded by a later reload/scan or a provider switch; ignored.
    Stale,
    /// Applied; nothing for the UI to do.
    Done,
    /// A scan finished; `reload` re-loads the library when the scan changed
    /// anything.
    ScanComplete { reload: Reload },
    /// The visible lists were replaced wholesale.
    Loaded { covers: CoverDelta },
    /// A batch arrived. `staged`: it went to the staging buffer (nothing
    /// visible changed), otherwise it was appended to the visible lists.
    Batch { covers: CoverDelta, staged: bool },
    /// The reload finished and the final sort ran; `covers` is the swap of
    /// a staged refresh into the visible covers (empty without one).
    Completed { covers: CoverDelta },
    /// A provider action failed and its optimistic local change was undone.
    ActionFailed(String),
    /// A reload failed and the visible library was kept.
    LoadFailed(String),
    /// A reload failed because the provider's server rejected the
    /// credentials; the visible library was kept (as for `LoadFailed`).
    Unauthorized { provider_id: String, reason: String },
}

impl Session {
    /// True when an async library result tagged with `generation`/
    /// `provider_id` is stale: superseded by a later reload/scan or a
    /// provider switch.
    #[must_use]
    pub fn is_stale_reload(&self, generation: u64, provider_id: &str) -> bool {
        self.library
            .is_stale_reload(self.providers.registry.active_id(), generation, provider_id)
    }

    /// Apply `f` to every copy of the track `track_id` of provider
    /// `provider_id`: the library lists (those hold the active provider's
    /// tracks only), the playlists' tracks and the current track.
    fn for_each_track(&mut self, provider_id: &str, track_id: &str, mut f: impl FnMut(&mut Track)) {
        if self.providers.registry.active_id() == provider_id {
            self.library.for_each_track(track_id, &mut f);
        }
        let key = KeyMatcher::new(track_id);
        let playlists = &mut self.playlists;
        let copies = playlists
            .playlists
            .iter_mut()
            .flat_map(|p| p.tracks.iter_mut())
            .chain(playlists.smart_playlist_tracks.iter_mut())
            .chain(self.playback.current_track.as_mut());
        for track in copies {
            if &*track.provider_id == provider_id && key.matches(track) {
                f(track);
            }
        }
        // The queue holds its own copies: Previous/Next make one of them
        // the current track again, which must not bring back stale state.
        if let Some(player) = self.playback.player.as_mut() {
            player.update_queued_tracks(provider_id, track_id, &mut f);
        }
    }

    pub fn set_favorite_local(&mut self, provider_id: &str, track_id: &str, state: bool) {
        let now = crate::unix_now();
        self.for_each_track(provider_id, track_id, |t| {
            t.is_favorite = state;
            t.favorited_at = if state { now } else { 0 };
        });
    }

    pub fn set_rating_local(&mut self, provider_id: &str, track_id: &str, rating: Option<u8>) {
        self.for_each_track(provider_id, track_id, |t| t.rating = rating);
    }

    /// The freshest copy of `track` held locally: the playing one, then the
    /// active provider's library entry (a queued track of another provider
    /// has none), else `track` itself.
    fn freshest<'a>(&'a self, track: &'a Track) -> &'a Track {
        let key = track.key();
        let key = KeyMatcher::new(&key);
        let current = self
            .playback
            .current_track
            .as_ref()
            .filter(|c| c.provider_id == track.provider_id && key.matches(c));
        let listed = || {
            (self.providers.registry.active_id() == &*track.provider_id)
                .then(|| self.library.tracks.iter().find(|t| key.matches(t)))
                .flatten()
                .map(|t| &**t)
        };
        current.or_else(listed).unwrap_or(track)
    }

    /// The header-search query changed (as the user types). A non-empty
    /// query refreshes the results after [`SEARCH_DEBOUNCE_MS`] of quiet
    /// (the returned effect; later changes supersede it); an empty one
    /// refreshes at once. Read the results through
    /// `LibraryState::visible_*`.
    pub fn set_search_query(&mut self, query: String) -> Effect<LibraryEvent> {
        match self.library.begin_search(query) {
            Some(generation) => Effect::future(async move {
                crate::task::sleep(Duration::from_millis(SEARCH_DEBOUNCE_MS)).await;
                LibraryEvent::SearchDebounced(generation)
            }),
            None => {
                self.refresh_search();
                Effect::none()
            }
        }
    }

    /// Drop the header-search query and show everything again.
    pub fn clear_search(&mut self) {
        // An empty query never schedules anything.
        drop(self.set_search_query(String::new()));
    }

    /// Recompute the search results for the current query, library data,
    /// playlists and compilation visibility. Done automatically whenever
    /// one of them changes through the session; call it after changing
    /// `library`, `playlists` or `config` directly.
    pub fn refresh_search(&mut self) {
        self.library.refresh_search(
            &self.playlists.playlists,
            !self.config.config.show_compilations_in_artists,
        );
    }

    /// Rebuild the artist index with the configured split rules.
    pub(super) fn rebuild_artists(&mut self) {
        self.library.rebuild_artists(&self.config.config);
        self.refresh_search();
    }

    /// Sort the library's tracks by `field`.
    pub fn sort_tracks(&mut self, field: SortField) {
        self.library.sort_tracks(field);
        self.refresh_search();
    }

    /// Show or hide "Various Artists" compilations in the Artists view.
    pub fn set_show_compilations_in_artists(&mut self, show: bool) {
        self.config.config.show_compilations_in_artists = show;
        self.config.save();
        self.refresh_search();
    }

    /// Order the Albums page by `sort` (and remember it).
    pub fn set_albums_sort(&mut self, sort: AlbumSort) {
        self.config.config.albums_sort = sort;
        self.config.save();
        self.resort_library();
    }

    /// Order the Artists page by `sort` (and remember it).
    pub fn set_artists_sort(&mut self, sort: AlbumSort) {
        self.config.config.artists_sort = sort;
        self.config.save();
        self.resort_library();
    }

    /// Order the Genres page by `sort` (and remember it).
    pub fn set_genres_sort(&mut self, sort: AlbumSort) {
        self.config.config.genres_sort = sort;
        self.config.save();
        self.resort_library();
    }

    /// Re-order the browse lists after a sort order changed.
    fn resort_library(&mut self) {
        self.library.resort(&self.config.config);
        self.refresh_search();
    }

    /// Split collaboration credits into individual artists, or not.
    pub fn set_split_artist_tags(&mut self, enabled: bool) {
        self.config.config.split_artist_tags = enabled;
        self.config.save();
        self.rebuild_artists();
    }

    /// Replace the delimiters credits are split on (when splitting is on).
    pub fn set_artist_tag_delimiters(&mut self, delimiters: Vec<String>) {
        self.config.config.artist_tag_delimiters = delimiters;
        self.config.save();
        self.rebuild_artists();
    }

    /// Startup / "rescan" entry: scans the local library, loads a Subsonic
    /// one, and waits for an MPD server to connect (its idle subscription
    /// triggers the reload).
    pub fn scan_library(&mut self) -> Reload {
        let Some(provider) = self.providers.registry.active_shared() else {
            return Reload::none();
        };
        match provider.provider_type() {
            ProviderType::Local => {
                // A second scan racing the running one would supersede it
                // and reset its progress: it starts when the running one ends.
                if self.library.scan_running {
                    tracing::debug!("Library scan already running; another follows it");
                    self.library.rescan_after_scan = true;
                    return Reload::none();
                }
                let progress = Arc::clone(&self.library.scan_progress);
                // The browser reads its files asynchronously (see
                // `library::web_scanner`), so it scans outside the provider.
                #[cfg(target_arch = "wasm32")]
                let scan = {
                    _ = provider;
                    let dirs = self.config.config.music_dirs.clone();
                    // One thread in the page: the future is only ever polled
                    // where it was created.
                    send_wrapper::SendWrapper::new(async move {
                        crate::library::web_scanner::scan(
                            &crate::paths::library_db_path(),
                            &dirs,
                            &progress,
                        )
                        .await
                        .unwrap_or_else(|e| {
                            tracing::error!("library scan failed: {e}");
                            0
                        })
                    })
                };
                #[cfg(not(target_arch = "wasm32"))]
                let scan = async move {
                    provider.sync_library(progress).await.unwrap_or_else(|e| {
                        tracing::error!("sync_library failed: {e}");
                        0
                    })
                };
                Reload::effect(self.scan_with(scan))
            }
            // Subsonic providers connect on demand: no idle subscription.
            ProviderType::Subsonic | ProviderType::Soulseek => self.reload_library(),
            ProviderType::Mpd => {
                tracing::info!(
                    "Skipping scan for MPD provider '{}' — waiting for connection",
                    self.providers.registry.active_id()
                );
                Reload::none()
            }
        }
    }

    /// Runs `work` (returning how many tracks it updated) as the scan of
    /// the active provider's library, when that is the local one; its
    /// result reloads the library if anything changed. Does nothing (and
    /// drops `work` unpolled) for any other provider.
    pub fn rescan_local(
        &mut self,
        work: impl Future<Output = usize> + Send + 'static,
    ) -> Effect<LibraryEvent> {
        match self.providers.registry.active_shared() {
            Some(p) if p.provider_type() == ProviderType::Local => self.scan_with(work),
            _ => Effect::none(),
        }
    }

    fn scan_with(
        &mut self,
        work: impl Future<Output = usize> + Send + 'static,
    ) -> Effect<LibraryEvent> {
        if self.library.scan_running {
            // Dropping `work` unpolled: a full scan follows the running one
            // and finds what `work` would have.
            self.library.rescan_after_scan = true;
            return Effect::none();
        }
        self.library.scan_running = true;
        self.library.scanning = true;
        self.library.scan_progress.reset();
        let generation = self.library.begin_reload_generation();
        let provider_id = self.providers.registry.active_id().to_string();
        Effect::future(async move {
            LibraryEvent::ScanComplete {
                generation,
                provider_id,
                count: work.await,
            }
        })
    }

    /// The filesystem watcher saw `paths` change: incrementally scan them
    /// when the local library is active.
    pub fn files_changed(&mut self, paths: Vec<PathBuf>) -> Effect<LibraryEvent> {
        // No stat-based prefilter here (a folder may be named `Dr. Dre`):
        // `scan_paths` decides what each path is off the UI thread.
        if paths.is_empty() {
            return Effect::none();
        }
        tracing::info!("Filesystem watcher detected {} changed paths", paths.len());

        let work = async move {
            crate::task::spawn_blocking(move || {
                // `LocalProvider` wraps its `LibraryDb` in a mutex; the
                // incremental scan opens a connection of its own.
                let db_path = crate::paths::library_db_path();
                let db = match crate::library::LibraryDb::open(&db_path) {
                    Ok(db) => db,
                    Err(e) => {
                        tracing::error!("Failed to open DB for incremental scan: {e}");
                        return (Vec::new(), Vec::new());
                    }
                };
                let changed = LibraryScanner::scan_paths_changed(&db, &paths).unwrap_or_else(|e| {
                    tracing::error!("scan_paths failed: {e}");
                    Vec::new()
                });
                let (mut updated, mut removed) = (Vec::new(), Vec::new());
                for path in changed {
                    let key = path.to_string_lossy().into_owned();
                    match db.track_by_path(&key) {
                        Ok(Some(track)) => updated.push(track),
                        Ok(None) => removed.push(key),
                        Err(e) => tracing::error!("track_by_path({key}) failed: {e}"),
                    }
                }
                (updated, removed)
            })
            .await
            .unwrap_or_default()
        };
        match self.providers.registry.active_shared() {
            Some(p) if p.provider_type() == ProviderType::Local => {
                let provider_id = self.providers.registry.active_id().to_string();
                Effect::future(async move {
                    let (updated, removed) = work.await;
                    LibraryEvent::PathsScanned {
                        provider_id,
                        updated,
                        removed,
                    }
                })
            }
            _ => Effect::none(),
        }
    }

    /// (Re)load the active provider's library. A database-backed provider
    /// loads in one piece; remote ones stream batches, keeping an already
    /// loaded library (and its covers) fully visible until the whole reload
    /// is staged.
    pub fn reload_library(&mut self) -> Reload {
        let Some(provider) = self.providers.registry.active_shared() else {
            return Reload::none();
        };
        let provider_type = provider.provider_type();
        let generation = self.library.begin_reload_generation();
        let provider_id = provider.id().to_string();

        match provider_type {
            ProviderType::Local => {
                let stream = load_local(provider, generation, provider_id);
                // The covers of a browser library are read through `web_fs`
                // futures, which are not `Send`; the page has one thread.
                #[cfg(target_arch = "wasm32")]
                let stream = send_wrapper::SendWrapper::new(stream);
                Reload::effect(Effect::stream(stream))
            }
            ProviderType::Mpd | ProviderType::Subsonic | ProviderType::Soulseek => {
                self.library.scanning = true;
                // A library already showing stays visible while the
                // refreshed data accumulates off to the side; otherwise
                // there is nothing to flash away from and batches populate
                // the visible lists progressively.
                let covers = if self.library.begin_incremental_reload(generation) {
                    self.library.covers.begin_staging();
                    CoverDelta::default()
                } else {
                    self.cover_bytes.clear();
                    self.library.covers.clear()
                };
                let subsonic = self
                    .providers
                    .subsonic_providers
                    .iter()
                    .find(|p| p.id() == provider_id)
                    .cloned();
                #[cfg(not(target_arch = "wasm32"))]
                let mpd = self
                    .providers
                    .mpd_providers
                    .iter()
                    .find(|p| p.id() == provider_id)
                    .cloned();
                let stream = channel_stream(8, move |tx| {
                    load_incremental(
                        tx,
                        provider,
                        #[cfg(not(target_arch = "wasm32"))]
                        mpd,
                        subsonic,
                        generation,
                        provider_id,
                    )
                });
                // `fetch` futures are not `Send`; the page has one thread,
                // so the stream is only ever polled where it was created.
                #[cfg(target_arch = "wasm32")]
                let stream = send_wrapper::SendWrapper::new(stream);
                let effect = Effect::stream(stream);
                Reload { covers, effect }
            }
        }
    }

    /// Apply the async result of a library workflow.
    pub fn apply_library_event(&mut self, event: LibraryEvent) -> LibraryApplied {
        match event {
            LibraryEvent::ScanComplete {
                generation,
                provider_id,
                count,
            } => {
                self.library.scan_running = false;
                if self.is_stale_reload(generation, &provider_id) {
                    // A reload superseded the scan while it ran, so what it
                    // loaded may predate the scan's changes: the real
                    // completion still owes a final reload (unless the
                    // provider was switched away meanwhile).
                    if provider_id != self.providers.registry.active_id() {
                        return LibraryApplied::Stale;
                    }
                    self.library.scanning = false;
                    self.library.scan_progress.reset();
                    let pending = std::mem::take(&mut self.library.reload_after_scan);
                    if self.library.rescan_after_scan {
                        self.library.rescan_after_scan = false;
                        self.library.reload_after_scan = true;
                        return LibraryApplied::ScanComplete {
                            reload: self.scan_library(),
                        };
                    }
                    if count == 0 && !pending {
                        return LibraryApplied::Stale;
                    }
                    return LibraryApplied::ScanComplete {
                        reload: self.reload_library(),
                    };
                }
                self.library.scanning = false;
                self.library.scan_progress.reset();
                tracing::info!("Library scan complete: {count} tracks updated");
                // Only reload if tracks actually changed, to avoid
                // unnecessary view rebuilds (which reset scroll position).
                let pending = std::mem::take(&mut self.library.reload_after_scan);
                if self.library.rescan_after_scan {
                    // Asked for while this one ran: scan again, and show
                    // both scans' changes once the second ends.
                    self.library.rescan_after_scan = false;
                    self.library.reload_after_scan = pending || count > 0;
                    return LibraryApplied::ScanComplete {
                        reload: self.scan_library(),
                    };
                }
                let reload = if count > 0 || pending || self.library.tracks.is_empty() {
                    self.reload_library()
                } else {
                    Reload::none()
                };
                LibraryApplied::ScanComplete { reload }
            }
            LibraryEvent::PathsScanned {
                provider_id,
                updated,
                removed,
            } => {
                if provider_id != self.providers.registry.active_id() {
                    return LibraryApplied::Stale;
                }
                if updated.is_empty() && removed.is_empty() {
                    return LibraryApplied::Done;
                }
                if self.library.scanning {
                    // A full scan/reload is running; its completion reloads
                    // (reloading now would supersede it).
                    self.library.reload_after_scan = true;
                    return LibraryApplied::Done;
                }
                // Patch the loaded library in place; only what cannot be
                // patched (new tracks or albums, folders) reloads it all.
                if let Some(patched) =
                    self.library
                        .patch_tracks(&updated, &removed, &self.config.config)
                {
                    self.refresh_search();
                    // The covers of albums that appeared or changed.
                    let dropped = self.library.covers.remove(patched.gone);
                    let generation = self.library.reload_generation();
                    let provider_id = self.providers.registry.active_id().to_string();
                    let mut reload = Reload::none();
                    reload.covers = dropped;
                    if !patched.touched.is_empty() {
                        reload.effect = Effect::future(async move {
                            let mut cached = std::collections::HashMap::new();
                            let (mut found, mut none) = (CoverSet::new(), Vec::new());
                            for (key, thumb, _) in album_covers(patched.touched, &mut cached).await
                            {
                                match thumb {
                                    Some(thumb) => {
                                        found.insert(key, thumb);
                                    }
                                    None => none.push(key),
                                }
                            }
                            LibraryEvent::CoversResolved {
                                generation,
                                provider_id,
                                found,
                                none,
                            }
                        });
                    }
                    return LibraryApplied::ScanComplete { reload };
                }
                LibraryApplied::ScanComplete {
                    reload: self.reload_library(),
                }
            }
            LibraryEvent::Loaded {
                generation,
                provider_id,
                tracks,
                albums,
                covers,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                // A scan still running (the launch shows the stored library
                // while it does) keeps its progress on screen.
                self.library.scanning = self.library.scan_running;
                self.library
                    .replace_loaded(tracks, albums, &self.config.config);
                let covers = self.library.covers.replace(covers);
                // Full-size bytes are loaded lazily; drop any stale ones.
                self.cover_bytes.clear();
                self.refresh_search();
                LibraryApplied::Loaded { covers }
            }
            LibraryEvent::CoversResolved {
                generation,
                provider_id,
                found,
                none,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                let mut covers = self.library.covers.merge(found);
                covers.absorb(self.library.covers.remove(none));
                // Full-size bytes of an album whose cover changed are stale.
                LibraryApplied::Batch {
                    covers,
                    staged: false,
                }
            }
            LibraryEvent::CacheSeeded {
                generation,
                provider_id,
                tracks,
                albums,
                covers,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                self.library
                    .replace_loaded(tracks, albums, &self.config.config);
                let covers = self.library.covers.replace(covers);
                self.cover_bytes.clear();
                self.refresh_search();
                // The fresh network reload (started just before this cached
                // snapshot landed) is still running: make it stage over
                // these cached rows instead of duplicating them, and swap
                // in atomically at `LoadComplete` like any other refresh of
                // an already-visible library.
                self.library.begin_incremental_reload(generation);
                self.library.covers.begin_staging();
                LibraryApplied::Loaded { covers }
            }
            LibraryEvent::Batch {
                generation,
                provider_id,
                albums,
                covers,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                if self.library.is_staging(generation) {
                    // Non-destructive refresh: accumulate into the staging
                    // buffer while the previously loaded library stays
                    // fully visible.
                    self.library.stage_albums(albums);
                    self.library.covers.stage(covers);
                    return LibraryApplied::Batch {
                        covers: CoverDelta::default(),
                        staged: true,
                    };
                }
                // Progressive first-load path: the library was empty when
                // this reload started, so populate the visible lists
                // directly as batches arrive.
                let needs_refilter = self.library.append_batch(&albums, &self.config.config);
                if needs_refilter {
                    self.refresh_search();
                }
                LibraryApplied::Batch {
                    covers: self.library.covers.merge(covers),
                    staged: false,
                }
            }
            LibraryEvent::LoadComplete {
                generation,
                provider_id,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                self.providers.note_health(provider_id, None::<&str>);
                self.library.scanning = false;
                // Swaps a staged refresh in atomically (the previously
                // displayed library was never cleared, so there is no
                // empty-view flash) and runs the final sort.
                let swapped = self
                    .library
                    .complete_reload(generation, &self.config.config);
                tracing::info!(
                    "Library load complete: {} albums, {} tracks, {} artists",
                    self.library.albums.len(),
                    self.library.tracks.len(),
                    self.library.artists.len()
                );
                let covers = self.library.covers.complete_staged(swapped);
                if swapped {
                    self.cover_bytes.clear();
                }
                self.refresh_search();
                LibraryApplied::Completed { covers }
            }
            LibraryEvent::LoadFailed {
                generation,
                provider_id,
                reason,
                unauthorized,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                self.providers
                    .note_health(provider_id.clone(), Some(&reason));
                self.library.scanning = false;
                // Never swap in an empty or truncated staging buffer: the
                // library on screen (a cache seed or the previous load)
                // stays as it is.
                let staged = self.library.is_staging(generation);
                self.library.cancel_reload(generation);
                self.library.covers.complete_staged(false);
                if !staged && !self.library.tracks.is_empty() {
                    // Batches of a first load were already appended: keep
                    // them, with the final sort.
                    self.library
                        .complete_reload(generation, &self.config.config);
                    self.refresh_search();
                }
                if unauthorized {
                    LibraryApplied::Unauthorized {
                        provider_id,
                        reason,
                    }
                } else {
                    LibraryApplied::LoadFailed(reason)
                }
            }
            LibraryEvent::SyncSkipped {
                generation,
                provider_id,
                favorites,
            } => {
                if self.is_stale_reload(generation, &provider_id) {
                    return LibraryApplied::Stale;
                }
                self.library.scanning = false;
                // Keep the seeded cache: drop the (empty) staging instead of
                // swapping it in.
                self.library.cancel_reload(generation);
                let covers = self.library.covers.complete_staged(false);
                for (key, state) in &favorites {
                    self.set_favorite_local(&provider_id, key, *state);
                }
                self.refresh_search();
                LibraryApplied::Completed { covers }
            }
            LibraryEvent::TopTracksLoaded { artist, tracks } => {
                self.library.artist_top = Some(ArtistTop { artist, tracks });
                LibraryApplied::Done
            }
            LibraryEvent::GenresLoaded(genres) => {
                self.library.genres = genres;
                self.library.sort_browse(&self.config.config);
                self.refresh_search();
                LibraryApplied::Done
            }
            LibraryEvent::SearchDebounced(generation) => {
                if self.library.is_latest_search(generation) {
                    self.refresh_search();
                }
                LibraryApplied::Done
            }
            LibraryEvent::GenreTracksLoaded { idx, tracks } => {
                if self.library.selected_genre == Some(idx) {
                    self.library.genre_tracks = tracks;
                }
                LibraryApplied::Done
            }
            LibraryEvent::FavoriteToggled {
                provider_id,
                track_id,
                optimistic,
                result,
            } => match result {
                Ok(state) => {
                    if state != optimistic {
                        self.set_favorite_local(&provider_id, &track_id, state);
                    }
                    self.scrobble_favorite_changed(&provider_id, &track_id, state);
                    LibraryApplied::Done
                }
                Err(e) => {
                    tracing::warn!("toggle_favorite failed: {e}");
                    self.set_favorite_local(&provider_id, &track_id, !optimistic);
                    LibraryApplied::ActionFailed(e)
                }
            },
            LibraryEvent::RatingSet {
                provider_id,
                track_id,
                previous,
                result,
            } => match result {
                Ok(()) => LibraryApplied::Done,
                Err(e) => {
                    tracing::warn!("set_rating failed: {e}");
                    self.set_rating_local(&provider_id, &track_id, previous);
                    LibraryApplied::ActionFailed(e)
                }
            },
        }
    }

    /// Load the active provider's genres.
    pub fn load_genres(&self) -> Effect<LibraryEvent> {
        let Some(provider) = self.providers.registry.active_shared() else {
            return Effect::none();
        };
        Effect::future(async move {
            let genres = provider.list_genres().await.unwrap_or_else(|e| {
                tracing::debug!("list_genres: {e}");
                Vec::new()
            });
            LibraryEvent::GenresLoaded(genres)
        })
    }

    /// Load the tracks of genre row `idx` from the active provider; without
    /// one, the library's own tracks of that genre fill in immediately.
    pub fn load_genre_tracks(&mut self, idx: usize) -> Effect<LibraryEvent> {
        self.library.selected_genre = Some(idx);
        self.library.genre_tracks.clear();
        let Some(genre) = self.library.genres.get(idx).cloned() else {
            return Effect::none();
        };
        let Some(provider) = self.providers.registry.active_shared() else {
            self.library.genre_tracks = self.library.tracks_in_genre(&genre);
            return Effect::none();
        };
        Effect::future(async move {
            let tracks = provider
                .get_tracks_by_genre(&genre)
                .await
                .unwrap_or_default();
            LibraryEvent::GenreTracksLoaded { idx, tracks }
        })
    }

    /// Rank the tracks of the artist at `idx` by how often they were played
    /// (library-database providers; others rank by rating and favourites
    /// only) and deliver the best as [`LibraryEvent::TopTracksLoaded`].
    pub fn load_artist_top(&self, idx: usize) -> Effect<LibraryEvent> {
        let Some(artist) = self.library.artists.get(idx) else {
            return Effect::none();
        };
        let name = artist.name.clone();
        let tracks: Vec<Arc<Track>> = artist
            .albums
            .iter()
            .flat_map(|a| a.tracks.iter().cloned())
            .collect();
        let uses_database = self.home_uses_database();
        Effect::future(async move {
            let top = crate::task::spawn_blocking(move || {
                let plays = if uses_database {
                    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
                    LibraryDb::open(&crate::paths::library_db_path())
                        .and_then(|db| db.play_counts(&ids))
                        .unwrap_or_else(|e| {
                            tracing::warn!("Play counts failed to load: {e}");
                            Default::default()
                        })
                } else {
                    Default::default()
                };
                rank_top_tracks(&tracks, &plays, TOP_TRACKS_LEN)
            })
            .await
            .unwrap_or_default();
            LibraryEvent::TopTracksLoaded {
                artist: name,
                tracks: top,
            }
        })
    }

    /// Flip a track's favourite flag: optimistically locally, then against
    /// the provider the track belongs to, which is not the active one for a
    /// track queued before a source switch.
    pub fn toggle_favorite(&mut self, track: &Track) -> Effect<LibraryEvent> {
        let Some(provider) = self.providers.registry.get_shared(&track.provider_id) else {
            return Effect::none();
        };
        let track_id = track.key();
        let provider_id = track.provider_id.to_string();
        let optimistic = !self.freshest(track).is_favorite;
        self.set_favorite_local(&provider_id, &track_id, optimistic);
        Effect::future(async move {
            let result = provider
                .toggle_favorite(&track_id)
                .await
                .map_err(|e| e.to_string());
            LibraryEvent::FavoriteToggled {
                provider_id,
                track_id,
                optimistic,
                result,
            }
        })
    }

    /// Rate a track (`0` clears the rating): optimistically locally, then
    /// against the provider the track belongs to (see
    /// [`Self::toggle_favorite`]).
    pub fn set_rating(&mut self, track: &Track, rating: u8) -> Effect<LibraryEvent> {
        let Some(provider) = self.providers.registry.get_shared(&track.provider_id) else {
            return Effect::none();
        };
        let track_id = track.key();
        let provider_id = track.provider_id.to_string();
        let previous = self.freshest(track).rating;
        self.set_rating_local(
            &provider_id,
            &track_id,
            if rating == 0 { None } else { Some(rating) },
        );
        Effect::future(async move {
            let result = provider
                .set_rating(&track_id, rating)
                .await
                .map_err(|e| e.to_string());
            LibraryEvent::RatingSet {
                provider_id,
                track_id,
                previous,
                result,
            }
        })
    }
}

/// Fetch one album's cover through the provider; the bytes are decoded on
/// the blocking pool.
async fn provider_cover(provider: &dyn MusicProvider, album: &Album) -> Option<CoverThumb> {
    let bytes = provider.get_cover_art(album).await.ok().flatten()?;
    crate::task::spawn_blocking(move || CoverThumb::from_bytes(&bytes))
        .await
        .ok()
        .flatten()
}

/// Covers resolved per [`LibraryEvent::CoversResolved`] of a local load.
const COVER_CHUNK: usize = 48;

/// Reload of a database-backed provider: the library at once, with the
/// persisted thumbnails as they were last launch, then its covers checked
/// against the files (and read where they changed) a chunk at a time, so the
/// UI never waits for covers.
fn load_local(
    provider: Arc<dyn MusicProvider>,
    generation: u64,
    provider_id: String,
) -> impl futures::Stream<Item = LibraryEvent> {
    channel_stream(4, move |tx| {
        load_local_into(tx, provider, generation, provider_id)
    })
}

async fn load_local_into(
    mut tx: mpsc::Sender<LibraryEvent>,
    provider: Arc<dyn MusicProvider>,
    generation: u64,
    provider_id: String,
) {
    // One query: the flat track list is the albums' tracks (a second
    // `browse_tracks` would re-read and re-group the whole table).
    // A failed query must not read as an empty library: that would blank the
    // view and prune the cover cache down to nothing.
    let albums: Vec<Arc<Album>> = match provider.browse_albums().await {
        Ok(albums) => albums.into_iter().map(Arc::new).collect(),
        Err(e) => {
            tracing::error!("browse_albums failed: {e}");
            _ = tx
                .send(LibraryEvent::LoadFailed {
                    generation,
                    provider_id,
                    reason: e.to_string(),
                    unauthorized: matches!(e, ProviderError::Unauthorized(_)),
                })
                .await;
            return;
        }
    };
    let tracks: Vec<Arc<Track>> = albums
        .iter()
        .flat_map(|a| a.tracks.iter().cloned())
        .collect();

    // Thumbnails persisted by earlier launches. They are shown at once; an
    // album whose cover file is unchanged then skips the full-size decode,
    // and one whose file changed is corrected by `CoversResolved`.
    let mut cached = {
        let provider = Arc::clone(&provider);
        crate::task::spawn_blocking(move || provider.cached_thumbs())
            .await
            .unwrap_or_default()
    };
    let keys: Vec<String> = albums
        .iter()
        .map(|a| CoverArt::album_key(&a.artist, &a.name))
        .collect();
    let keep: HashSet<String> = keys.iter().cloned().collect();
    let stale_cache = cached.keys().any(|k| !keep.contains(k));
    let shown: CoverSet = keys
        .iter()
        .filter_map(|key| {
            let thumb = cached.get(key)?.thumb.clone()?;
            Some((key.clone(), thumb))
        })
        .collect();

    let first_tracks: Vec<(String, PathBuf)> = albums
        .iter()
        .zip(keys)
        .filter_map(|(album, key)| album.tracks.first().map(|track| (key, track.path.clone())))
        .collect();
    let loaded = LibraryEvent::Loaded {
        generation,
        provider_id: provider_id.clone(),
        tracks,
        albums,
        covers: shown,
    };
    if tx.send(loaded).await.is_err() {
        return;
    }

    let mut fresh = Vec::new();
    let mut abandoned = false;
    for chunk in first_tracks.chunks(COVER_CHUNK) {
        let mut hits: std::collections::HashMap<String, CachedThumb> = chunk
            .iter()
            .filter_map(|(key, _)| cached.remove(key).map(|hit| (key.clone(), hit)))
            .collect();
        let results = album_covers(chunk.to_vec(), &mut hits).await;
        let (mut found, mut none) = (CoverSet::new(), Vec::new());
        for (key, thumb, new) in results {
            match thumb {
                Some(thumb) => {
                    found.insert(key, thumb);
                }
                None => none.push(key),
            }
            fresh.extend(new);
        }
        let resolved = LibraryEvent::CoversResolved {
            generation,
            provider_id: provider_id.clone(),
            found,
            none,
        };
        if tx.send(resolved).await.is_err() {
            abandoned = true;
            break;
        }
    }
    if !abandoned && (!fresh.is_empty() || stale_cache) {
        // Not awaited: nothing waits for the cache write.
        crate::task::run_detached(move || {
            provider.store_thumbs(&fresh, &keep);
        });
    } else if !fresh.is_empty() {
        // Superseded part-way: what was decoded is worth keeping, and the
        // albums not reached must not be pruned from the cache.
        crate::task::run_detached(move || {
            let mut keep: HashSet<String> = provider.cached_thumbs().into_keys().collect();
            keep.extend(fresh.iter().map(|(key, _)| key.clone()));
            provider.store_thumbs(&fresh, &keep);
        });
    }
}

/// One album's cover as [`album_covers`] finds it: the album key, its
/// thumbnail (`None` for "no cover"), and the cache entry to store when what
/// the cache held was missing or stale.
type AlbumCover = (String, Option<CoverThumb>, Option<(String, CachedThumb)>);

/// What the persisted cache says about an album's cover, given the current
/// `stamp` of its first track and (when the cache holds "no cover") the
/// `coverless` stamp: `Some(thumb)` when the entry is still valid, `None`
/// when the cover must be read again.
fn cache_verdict(
    hit: Option<&CachedThumb>,
    stamp: Option<&ThumbStamp>,
    coverless: Option<&ThumbStamp>,
) -> Option<Option<CoverThumb>> {
    match (hit, stamp) {
        (
            Some(CachedThumb {
                thumb: Some(thumb),
                stamp: old,
            }),
            Some(now),
        ) if old == now => Some(Some(thumb.clone())),
        (
            Some(CachedThumb {
                thumb: None,
                stamp: old,
            }),
            _,
        ) if coverless == Some(old) => Some(None),
        _ => None,
    }
}

/// The covers of the albums whose first track is at the given path, from the
/// persisted `cached` thumbnails (consumed) or the files.
///
/// Decode + downscale run on the blocking pool: CPU-bound work must not run
/// on an async worker shared with other futures. The full-size bytes are
/// dropped right there; they are re-read lazily for whichever album needs
/// them (blur, hero, notification). At most `COVER_DECODE_CONCURRENCY`
/// full-size decodes run at once: an unbounded burst peaks at GBs and leaves
/// one malloc arena per thread behind.
#[cfg(not(target_arch = "wasm32"))]
async fn album_covers(
    albums: Vec<(String, PathBuf)>,
    cached: &mut std::collections::HashMap<String, CachedThumb>,
) -> Vec<AlbumCover> {
    let permits = Arc::new(tokio::sync::Semaphore::new(COVER_DECODE_CONCURRENCY));
    let tasks: Vec<_> = albums
        .into_iter()
        .map(|(key, path)| {
            let permits = Arc::clone(&permits);
            let hit = cached.remove(&key);
            async move {
                let _permit = permits.acquire_owned().await.ok()?;
                crate::task::spawn_blocking(move || {
                    let stamp = ThumbStamp::of(&path);
                    // A cached "no cover" is vouched for by a stamp that
                    // also covers the directory.
                    let coverless = hit
                        .as_ref()
                        .is_some_and(|h| h.thumb.is_none())
                        .then(|| ThumbStamp::of_coverless(&path))
                        .flatten();
                    if let Some(thumb) =
                        cache_verdict(hit.as_ref(), stamp.as_ref(), coverless.as_ref())
                    {
                        return Some((key, thumb, None));
                    }
                    let thumb = CoverArt::get_cover_art(&path)
                        .and_then(|bytes| CoverThumb::from_bytes(&bytes));
                    let stamp = if thumb.is_some() {
                        stamp
                    } else {
                        ThumbStamp::of_coverless(&path)
                    };
                    let fresh = stamp.map(|stamp| {
                        (
                            key.clone(),
                            CachedThumb {
                                thumb: thumb.clone(),
                                stamp,
                            },
                        )
                    });
                    Some((key, thumb, fresh))
                })
                .await
                .ok()
                .flatten()
            }
        })
        .collect();
    // The decodes are bounded by `permits` and run on the blocking pool, so
    // polling the futures together from this one task keeps them parallel.
    futures::future::join_all(tasks)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// The browser's [`album_covers`]: the files are read through `web_fs`, one
/// album at a time with the event loop given a turn between them (decoding
/// happens on the page's only thread). A folder the page cannot read now
/// (permission pending after a reload) cannot validate the cache, so its
/// albums keep their cached thumbnails.
#[cfg(target_arch = "wasm32")]
async fn album_covers(
    albums: Vec<(String, PathBuf)>,
    cached: &mut std::collections::HashMap<String, CachedThumb>,
) -> Vec<AlbumCover> {
    use crate::library::web_covers;
    let mut yielder = crate::web_fs::Yielder::new();
    let mut found = Vec::with_capacity(albums.len());
    for (key, path) in albums {
        let hit = cached.remove(&key);
        if !web_covers::files_available(&path) {
            if let Some(hit) = hit {
                found.push((key, hit.thumb, None));
            }
            continue;
        }
        let stamp = web_covers::thumb_stamp(&path).await;
        let coverless = if hit.as_ref().is_some_and(|h| h.thumb.is_none()) {
            web_covers::coverless_stamp(&path).await
        } else {
            None
        };
        if let Some(thumb) = cache_verdict(hit.as_ref(), stamp.as_ref(), coverless.as_ref()) {
            found.push((key, thumb, None));
            continue;
        }
        let thumb = web_covers::cover_thumb(&path).await;
        let stamp = if thumb.is_some() {
            stamp
        } else {
            web_covers::coverless_stamp(&path).await
        };
        let fresh = stamp.map(|stamp| {
            (
                key.clone(),
                CachedThumb {
                    thumb: thumb.clone(),
                    stamp,
                },
            )
        });
        found.push((key, thumb, fresh));
        yielder.tick().await;
    }
    found
}

/// One album's key with its fetched and decoded cover.
async fn keyed_cover(
    provider: &dyn MusicProvider,
    key: String,
    album: Album,
) -> (String, Option<CoverThumb>) {
    let thumb = provider_cover(provider, &album).await;
    (key, thumb)
}

/// Covers of one batch of albums, fetched concurrently.
async fn batch_covers(provider: &Arc<dyn MusicProvider>, albums: &[Arc<Album>]) -> CoverSet {
    let fetches: Vec<_> = albums
        .iter()
        .map(|album| {
            let key = CoverArt::album_key(&album.artist, &album.name);
            keyed_cover(provider.as_ref(), key, album.cover_hint())
        })
        .collect();
    futures::stream::iter(fetches)
        .buffer_unordered(COVER_FETCH_CONCURRENCY)
        .filter_map(|(key, thumb)| async move { thumb.map(|t| (key, t)) })
        .collect()
        .await
}

/// Whether a remote provider's cached library can be kept as is: there is
/// one, and the server reports the same library marker it was synced at.
/// A server without a marker always gets the full sync.
fn can_skip_sync(has_cache: bool, cached: Option<i64>, server: Option<i64>) -> bool {
    has_cache && matches!((cached, server), (Some(a), Some(b)) if a == b)
}

async fn sync_marker(provider_id: &str) -> Option<i64> {
    let provider_id = provider_id.to_string();
    crate::task::spawn_blocking(move || {
        LibraryDb::open(&crate::paths::library_db_path())
            .ok()
            .and_then(|db| db.sync_marker(&provider_id))
    })
    .await
    .ok()
    .flatten()
}

async fn store_sync_marker(provider_id: &str, marker: Option<i64>) {
    let provider_id = provider_id.to_string();
    crate::task::spawn_blocking(move || {
        if let Ok(db) = LibraryDb::open(&crate::paths::library_db_path())
            && let Err(e) = db.set_sync_marker(&provider_id, marker)
        {
            tracing::warn!("Failed to store sync marker for {provider_id}: {e}");
        }
    })
    .await
    .ok();
}

/// Compare the server's starred songs with the cached tracks' favorite
/// flags, persist the differences and return them (`path` key, new state).
async fn refresh_cached_favorites(
    subsonic: &crate::provider::subsonic::SubsonicProvider,
    provider_id: &str,
    cached: &[Arc<Track>],
) -> Vec<(String, bool)> {
    use crate::provider::MusicProvider as _;
    let Ok(starred) = subsonic.list_favorites().await else {
        return Vec::new();
    };
    let starred: HashSet<String> = starred
        .iter()
        .map(|t| t.path.to_string_lossy().into_owned())
        .collect();
    let changes: Vec<(String, bool)> = cached
        .iter()
        .filter_map(|t| {
            let key = t.path.to_string_lossy();
            let now = starred.contains(key.as_ref());
            (now != t.is_favorite).then(|| (key.into_owned(), now))
        })
        .collect();
    if !changes.is_empty() {
        let (provider_id, saved) = (provider_id.to_string(), changes.clone());
        crate::task::spawn_blocking(move || {
            if let Ok(db) = LibraryDb::open(&crate::paths::library_db_path())
                && let Err(e) = db.set_cached_favorites(&provider_id, &saved)
            {
                tracing::warn!("Failed to store refreshed favorites: {e}");
            }
        })
        .await
        .ok();
    }
    changes
}

/// The Subsonic provider's own cached library, if one was persisted by an
/// earlier sync: `None` on the first ever sync, or if the cache is empty.
async fn cached_provider_snapshot(provider_id: &str) -> Option<(Vec<Arc<Track>>, Vec<Arc<Album>>)> {
    let provider_id = provider_id.to_string();
    crate::task::spawn_blocking(move || {
        let db = LibraryDb::open(&crate::paths::library_db_path()).ok()?;
        let albums: Vec<Arc<Album>> = db
            .all_albums(Some(&provider_id))
            .ok()?
            .into_iter()
            .map(Arc::new)
            .collect();
        if albums.is_empty() {
            return None;
        }
        let tracks = albums
            .iter()
            .flat_map(|a| a.tracks.iter().cloned())
            .collect();
        Some((tracks, albums))
    })
    .await
    .ok()
    .flatten()
}

/// The Subsonic provider's own cached cover thumbnails, if any were
/// persisted by an earlier sync.
async fn cached_provider_covers(provider_id: &str) -> CoverSet {
    let provider_id = provider_id.to_string();
    crate::task::spawn_blocking(move || {
        LibraryDb::open(&crate::paths::library_db_path())
            .and_then(|db| db.cached_remote_thumbs(&provider_id))
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default()
}

/// Persists one batch's tracks and cover thumbnails to the shared library
/// database, so the next provider switch or app restart can paint this
/// library from the cache instead of starting from a blank screen while the
/// network resync runs.
async fn persist_provider_batch(provider_id: &str, albums: &[Arc<Album>], covers: &CoverSet) {
    let provider_id = provider_id.to_string();
    let tracks: Vec<Arc<Track>> = albums
        .iter()
        .flat_map(|a| a.tracks.iter().cloned())
        .collect();
    let covers: Vec<(String, CoverThumb)> =
        covers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    crate::task::spawn_blocking(move || {
        let Ok(db) = LibraryDb::open(&crate::paths::library_db_path()) else {
            return;
        };
        if let Err(e) = db.upsert_remote_tracks(&tracks) {
            tracing::warn!("Failed to cache {provider_id} tracks: {e}");
        }
        if !covers.is_empty()
            && let Err(e) = db.upsert_remote_thumbs(&provider_id, &covers)
        {
            tracing::warn!("Failed to cache {provider_id} covers: {e}");
        }
    })
    .await
    .ok();
}

/// Drops cached tracks and cover thumbnails of `provider_id` that were not
/// seen in the sync that just completed (removed from the server since the
/// last one).
async fn prune_provider_cache(
    provider_id: &str,
    keep_paths: &HashSet<String>,
    keep_keys: &HashSet<String>,
) {
    let provider_id = provider_id.to_string();
    let keep_paths = keep_paths.clone();
    let keep_keys = keep_keys.clone();
    crate::task::spawn_blocking(move || {
        let Ok(db) = LibraryDb::open(&crate::paths::library_db_path()) else {
            return;
        };
        if let Err(e) = db.prune_provider_tracks(&provider_id, &keep_paths) {
            tracing::warn!("Failed to prune {provider_id} cache: {e}");
        }
        if let Err(e) = db.prune_remote_thumbs(&provider_id, &keep_keys) {
            tracing::warn!("Failed to prune {provider_id} cover cache: {e}");
        }
    })
    .await
    .ok();
}

/// Incremental reload of a remote provider: albums in batches of
/// [`BATCH_SIZE`], each sent as a [`LibraryEvent::Batch`] with its covers,
/// then [`LibraryEvent::LoadComplete`]. `mpd`/`subsonic` are the concrete
/// provider behind `provider` (whichever it is), for paged access.
async fn load_incremental(
    mut tx: mpsc::Sender<LibraryEvent>,
    provider: Arc<dyn MusicProvider>,
    #[cfg(not(target_arch = "wasm32"))] mpd: Option<Arc<crate::provider::mpd::MpdProvider>>,
    subsonic: Option<Arc<crate::provider::subsonic::SubsonicProvider>>,
    generation: u64,
    provider_id: String,
) {
    match provider.provider_type() {
        #[cfg(not(target_arch = "wasm32"))]
        ProviderType::Mpd => {
            let Some(mpd) = mpd else {
                _ = tx
                    .send(LibraryEvent::LoadFailed {
                        generation,
                        provider_id,
                        reason: "MPD provider is not available".to_string(),
                        unauthorized: false,
                    })
                    .await;
                return;
            };

            // Step 1: all album names (a single fast command).
            let album_names = match mpd.list_album_names().await {
                Ok(names) => names,
                Err(e) => {
                    tracing::error!("MPD list_album_names failed: {e}");
                    _ = tx
                        .send(LibraryEvent::LoadFailed {
                            generation,
                            provider_id,
                            reason: e.to_string(),
                            unauthorized: false,
                        })
                        .await;
                    return;
                }
            };
            tracing::info!(
                "MPD incremental load: {} albums in batches of {BATCH_SIZE}",
                album_names.len()
            );

            // Step 2: process in batches. A failed chunk is logged and
            // skipped rather than aborting the remaining batches, so one
            // bad batch does not truncate the whole library.
            let mut failed_chunks: usize = 0;
            let mut failed_albums: usize = 0;
            for (chunk_index, chunk) in album_names.chunks(BATCH_SIZE).enumerate() {
                let albums = match mpd.browse_albums_batch(chunk).await {
                    Ok(a) => a,
                    Err(e) => {
                        tracing::error!(
                            "MPD browse_albums_batch failed for chunk {chunk_index} \
                             ({} albums: {:?}): {e}",
                            chunk.len(),
                            chunk
                        );
                        failed_chunks += 1;
                        failed_albums += chunk.len();
                        continue;
                    }
                };
                let albums: Vec<Arc<Album>> = albums.into_iter().map(Arc::new).collect();
                let covers = batch_covers(&provider, &albums).await;
                _ = tx
                    .send(LibraryEvent::Batch {
                        generation,
                        provider_id: provider_id.clone(),
                        albums,
                        covers,
                    })
                    .await;
            }
            if failed_chunks > 0 {
                tracing::warn!(
                    "MPD incremental load: skipped {failed_chunks} chunk(s) \
                     ({failed_albums} album(s)) due to browse_albums_batch errors"
                );
                // A partial result must not replace a full library.
                _ = tx
                    .send(LibraryEvent::LoadFailed {
                        generation,
                        provider_id,
                        reason: format!("{failed_albums} album(s) could not be loaded from MPD"),
                        unauthorized: false,
                    })
                    .await;
                return;
            }
        }
        ProviderType::Subsonic => {
            let Some(subsonic) = subsonic else {
                _ = tx
                    .send(LibraryEvent::LoadFailed {
                        generation,
                        provider_id,
                        reason: "Subsonic provider is not available".to_string(),
                        unauthorized: false,
                    })
                    .await;
                return;
            };
            tracing::info!("Subsonic incremental load: batches of {BATCH_SIZE}");

            // Paint a cached snapshot from the database immediately, so a
            // provider switch or app restart doesn't sit on a blank screen
            // for as long as the full network resync (hundreds of albums)
            // takes; the batches below replace it once ready.
            let cached = cached_provider_snapshot(&provider_id).await;
            if let Some((tracks, albums)) = &cached {
                let covers = cached_provider_covers(&provider_id).await;
                _ = tx
                    .send(LibraryEvent::CacheSeeded {
                        generation,
                        provider_id: provider_id.clone(),
                        tracks: tracks.clone(),
                        albums: albums.clone(),
                        covers,
                    })
                    .await;
            }

            // The marker is read before the sync starts, so changes landing
            // while it runs are caught by the next one.
            let server_marker = subsonic.library_marker().await;
            let cached_marker = sync_marker(&provider_id).await;
            if let Some((cached_tracks, _)) = &cached
                && can_skip_sync(true, cached_marker, server_marker)
            {
                let favorites =
                    refresh_cached_favorites(&subsonic, &provider_id, cached_tracks).await;
                _ = tx
                    .send(LibraryEvent::SyncSkipped {
                        generation,
                        provider_id,
                        favorites,
                    })
                    .await;
                return;
            }

            let mut offset: i32 = 0;
            let page_size = BATCH_SIZE as i32;
            let mut keep_paths: HashSet<String> = HashSet::new();
            let mut keep_keys: HashSet<String> = HashSet::new();
            let mut failure: Option<ProviderError> = None;
            // Pipelined: the next page is fetched while the current one's
            // covers are downloaded and persisted.
            let mut page = subsonic.browse_albums_page(offset, page_size).await;
            loop {
                let (albums, has_more) = match page {
                    Ok(result) => result,
                    Err(e) => {
                        tracing::error!("Subsonic browse_albums_page failed: {e}");
                        failure = Some(e);
                        break;
                    }
                };
                if albums.is_empty() {
                    break;
                }
                let albums: Vec<Arc<Album>> = albums.into_iter().map(Arc::new).collect();
                let batch_count = albums.len();
                tracing::debug!("Subsonic batch: offset={offset}, albums={batch_count}");
                for album in &albums {
                    keep_keys.insert(CoverArt::album_key(&album.artist, &album.name));
                    keep_paths.extend(
                        album
                            .tracks
                            .iter()
                            .map(|t| t.path.to_string_lossy().into_owned()),
                    );
                }
                offset += page_size;
                let process = async {
                    let covers = batch_covers(&provider, &albums).await;
                    persist_provider_batch(&provider_id, &albums, &covers).await;
                    covers
                };
                let (covers, next) = if has_more {
                    let (covers, next) =
                        futures::join!(process, subsonic.browse_albums_page(offset, page_size));
                    (covers, Some(next))
                } else {
                    (process.await, None)
                };
                _ = tx
                    .send(LibraryEvent::Batch {
                        generation,
                        provider_id: provider_id.clone(),
                        albums,
                        covers,
                    })
                    .await;
                match next {
                    Some(next) => page = next,
                    None => break,
                }
            }
            // A failed page leaves the sync incomplete: pruning now would
            // delete tracks that are still on the server but simply were
            // not reached yet, so only clean up after a full pass. The
            // truncated result must not replace the visible library either.
            if let Some(error) = failure {
                _ = tx
                    .send(LibraryEvent::LoadFailed {
                        generation,
                        provider_id,
                        unauthorized: matches!(error, ProviderError::Unauthorized(_)),
                        reason: error.to_string(),
                    })
                    .await;
                return;
            }
            prune_provider_cache(&provider_id, &keep_paths, &keep_keys).await;
            store_sync_marker(&provider_id, server_marker).await;
        }
        // A Soulseek library is the shares of a few peers: one batch.
        ProviderType::Soulseek => match provider.browse_albums().await {
            Ok(albums) => {
                let albums: Vec<Arc<Album>> = albums.into_iter().map(Arc::new).collect();
                _ = tx
                    .send(LibraryEvent::Batch {
                        generation,
                        provider_id: provider_id.clone(),
                        albums,
                        covers: CoverSet::new(),
                    })
                    .await;
            }
            Err(e) => {
                _ = tx
                    .send(LibraryEvent::LoadFailed {
                        generation,
                        provider_id,
                        reason: e.to_string(),
                        unauthorized: matches!(e, ProviderError::Unauthorized(_)),
                    })
                    .await;
                return;
            }
        },
        // Database-backed providers load in one piece (`load_local`); the
        // browser has no MPD provider.
        ProviderType::Local => return,
        #[cfg(target_arch = "wasm32")]
        ProviderType::Mpd => return,
    }

    _ = tx
        .send(LibraryEvent::LoadComplete {
            generation,
            provider_id,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{test_session, track};
    use super::*;
    use crate::library::Playlist;
    use bytes::Bytes;

    fn album(name: &str, artist: &str, first_track_id: i64) -> Arc<Album> {
        let mut t = track(first_track_id);
        t.title = format!("{name} song");
        t.album = name.into();
        t.artist = artist.into();
        Arc::new(Album::new(name.into(), artist.into(), 2000, vec![t], None))
    }

    fn thumb(fingerprint: u64) -> CoverThumb {
        CoverThumb {
            width: 1,
            height: 1,
            encoded: Bytes::from_static(&[0, 0, 0, 255]),
            fingerprint,
        }
    }

    fn covers(items: &[(&str, u64)]) -> CoverSet {
        items
            .iter()
            .map(|(k, f)| ((*k).to_string(), thumb(*f)))
            .collect()
    }

    fn loaded(session: &mut Session, albums: Vec<Arc<Album>>, covers: CoverSet) -> LibraryApplied {
        let generation = session.library.begin_reload_generation();
        let tracks = albums.iter().flat_map(|a| a.tracks.clone()).collect();
        session.apply_library_event(LibraryEvent::Loaded {
            generation,
            provider_id: session.providers.registry.active_id().to_string(),
            tracks,
            albums,
            covers,
        })
    }

    fn visible_names(session: &Session) -> Vec<&str> {
        session
            .library
            .visible_albums()
            .iter()
            .map(|a| a.name.as_str())
            .collect()
    }

    #[test]
    fn sync_is_skipped_only_for_a_cache_at_the_servers_marker() {
        assert!(can_skip_sync(true, Some(5), Some(5)));
        assert!(!can_skip_sync(true, Some(5), Some(6)));
        assert!(!can_skip_sync(true, None, Some(5)));
        assert!(!can_skip_sync(true, Some(5), None));
        assert!(!can_skip_sync(true, None, None));
        assert!(!can_skip_sync(false, Some(5), Some(5)));
    }

    #[test]
    fn search_waits_for_the_debounce_and_the_latest_change_wins() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![
                album("Abbey Road", "Beatles", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

        let first = session.set_search_query("thr".into());
        assert!(!first.is_none());
        let second = session.set_search_query("abbey".into());
        assert!(!second.is_none());
        // Nothing is filtered before a debounce lands.
        assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

        // The superseded debounce (generation 1) is ignored…
        session.apply_library_event(LibraryEvent::SearchDebounced(1));
        assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);
        // …the latest one (2) refreshes.
        session.apply_library_event(LibraryEvent::SearchDebounced(2));
        assert_eq!(visible_names(&session), ["Abbey Road"]);
        assert_eq!(session.library.search_query(), "abbey");
    }

    /// The covers a local load ends up with: the first paint (`Loaded`), then
    /// every correction that follows.
    /// The first event of a load, which is all a failed one has.
    async fn first_event(stream: impl futures::Stream<Item = LibraryEvent>) -> LibraryEvent {
        use futures::StreamExt;
        Box::pin(stream)
            .next()
            .await
            .expect("a load sends an event")
    }

    async fn final_covers(provider: Arc<dyn MusicProvider>) -> CoverSet {
        use futures::StreamExt;
        let mut events = Box::pin(load_local(provider, 1, "local".into()));
        let mut covers = CoverSet::new();
        while let Some(event) = events.next().await {
            match event {
                LibraryEvent::Loaded { covers: shown, .. } => covers = shown,
                LibraryEvent::CoversResolved { found, none, .. } => {
                    covers.extend(found);
                    for key in none {
                        covers.remove(&key);
                    }
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        covers
    }

    #[test]
    fn local_load_reuses_persisted_thumbnails_until_the_file_changes() {
        use crate::provider::local::LocalProvider;
        let dir = super::super::test_support::scratch_dir("cover-cache");
        let audio = dir.join("a.mp3");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/tagio/plain.mp3"
            ),
            &audio,
        )
        .unwrap();
        let png = |shade: u8| {
            let mut out = Vec::new();
            image::ImageEncoder::write_image(
                image::codecs::png::PngEncoder::new(&mut out),
                &[shade; 8 * 8 * 3],
                8,
                8,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
            out
        };
        std::fs::write(dir.join("cover.png"), png(10)).unwrap();

        let db = LibraryDb::open_memory().unwrap();
        let mut t = track(1);
        t.path = audio.clone();
        t.source_uri = audio.to_string_lossy().into_owned();
        db.upsert_track(&t, 0).unwrap();
        let provider = Arc::new(LocalProvider::new(db, Vec::new()));
        let key = CoverArt::album_key("", "album");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            let load = || final_covers(provider.clone());
            // The write-back runs detached: wait for it.
            let persisted = || async {
                for _ in 0..200 {
                    let all = provider.cached_thumbs();
                    if !all.is_empty() {
                        return all;
                    }
                    crate::task::sleep(Duration::from_millis(10)).await;
                }
                panic!("thumbnail never persisted");
            };

            let first = load().await;
            let real = first[&key].fingerprint;
            let stored = persisted().await;
            assert_eq!(stored[&key].thumb.as_ref().unwrap().fingerprint, real);

            // Swap in a marker thumbnail carrying the same stamp: a second
            // load that returns it never decoded the cover again.
            let mut marked = stored[&key].clone();
            marked.thumb.as_mut().unwrap().fingerprint = 42;
            provider.store_thumbs(&[(key.clone(), marked)], &[key.clone()].into());
            assert_eq!(load().await[&key].fingerprint, 42);

            // The cover file is replaced (new content and size): the stale
            // stamp is ignored and the cover decoded afresh.
            std::fs::write(
                audio.clone(),
                [std::fs::read(&audio).unwrap(), vec![0; 7]].concat(),
            )
            .unwrap();
            let after = load().await;
            assert_ne!(after[&key].fingerprint, 42);
            assert_eq!(after[&key].fingerprint, real);
        });
    }

    #[test]
    fn local_load_remembers_coverless_albums_until_a_cover_appears() {
        use crate::provider::local::LocalProvider;
        let dir = super::super::test_support::scratch_dir("coverless");
        let audio = dir.join("a.mp3");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/tagio/plain.mp3"
            ),
            &audio,
        )
        .unwrap();
        let db = LibraryDb::open_memory().unwrap();
        let mut t = track(1);
        t.path = audio.clone();
        t.source_uri = audio.to_string_lossy().into_owned();
        db.upsert_track(&t, 0).unwrap();
        let provider = Arc::new(LocalProvider::new(db, Vec::new()));
        let key = CoverArt::album_key("", "album");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            let load = || final_covers(provider.clone());
            assert!(load().await.is_empty());
            let mut stored = provider.cached_thumbs();
            for _ in 0..200 {
                if !stored.is_empty() {
                    break;
                }
                crate::task::sleep(Duration::from_millis(10)).await;
                stored = provider.cached_thumbs();
            }
            assert!(
                stored[&key].thumb.is_none(),
                "no-cover result not persisted"
            );

            // Still coverless: the entry holds.
            assert!(load().await.is_empty());

            // A cover dropped next to the tracks makes the entry stale.
            let mut png = Vec::new();
            image::ImageEncoder::write_image(
                image::codecs::png::PngEncoder::new(&mut png),
                &[9u8; 8 * 8 * 3],
                8,
                8,
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
            std::fs::write(dir.join("cover.png"), png).unwrap();
            assert!(load().await.contains_key(&key));
        });
    }

    #[test]
    fn local_load_shows_the_library_before_its_covers_are_resolved() {
        use crate::provider::local::LocalProvider;
        use futures::StreamExt;
        let dir = super::super::test_support::scratch_dir("load-order");
        let audio = dir.join("a.mp3");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/tagio/plain.mp3"
            ),
            &audio,
        )
        .unwrap();
        let db = LibraryDb::open_memory().unwrap();
        let mut t = track(1);
        t.path = audio.clone();
        t.source_uri = audio.to_string_lossy().into_owned();
        db.upsert_track(&t, 0).unwrap();
        let provider = Arc::new(LocalProvider::new(db, Vec::new()));

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let events: Vec<LibraryEvent> =
            rt.block_on(load_local(provider, 1, "local".into()).collect());
        assert!(
            matches!(&events[0], LibraryEvent::Loaded { tracks, albums, .. }
                if tracks.len() == 1 && albums.len() == 1),
            "the first event carries the whole library"
        );
        assert!(
            events[1..]
                .iter()
                .all(|e| matches!(e, LibraryEvent::CoversResolved { .. })),
            "only cover results follow"
        );
        assert!(!events[1..].is_empty(), "the albums' covers are checked");
    }

    #[test]
    fn resolved_covers_replace_and_remove_the_shown_thumbnails() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![album("A", "x", 1), album("B", "x", 2)],
            covers(&[("a", 1), ("b", 2)]),
        );
        let generation = session.library.reload_generation();
        let provider_id = session.providers.registry.active_id().to_string();
        let applied = session.apply_library_event(LibraryEvent::CoversResolved {
            generation,
            provider_id: provider_id.clone(),
            found: covers(&[("b", 3), ("c", 4)]),
            none: vec!["a".into()],
        });
        assert!(matches!(applied, LibraryApplied::Batch { .. }));
        assert!(!session.library.covers.contains("a"));
        assert!(session.library.covers.contains("b"));
        assert!(session.library.covers.contains("c"));

        // Results of a reload that has been superseded change nothing.
        let applied = session.apply_library_event(LibraryEvent::CoversResolved {
            generation: generation - 1,
            provider_id,
            found: CoverSet::new(),
            none: vec!["b".into()],
        });
        assert!(matches!(applied, LibraryApplied::Stale));
        assert!(session.library.covers.contains("b"));
    }

    #[test]
    fn debounce_effect_yields_the_generation_it_was_scheduled_for() {
        use futures::StreamExt;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("runtime");
        rt.block_on(async {
            let mut session = test_session();
            let mut stream = session
                .set_search_query("x".into())
                .into_stream()
                .expect("a debounce effect");
            assert!(matches!(
                stream.next().await,
                Some(LibraryEvent::SearchDebounced(1))
            ));
        });
    }

    #[test]
    fn clearing_the_query_refreshes_at_once_without_an_effect() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![
                album("Abbey Road", "Beatles", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        let effect = session.set_search_query("thr".into());
        drop(effect);
        session.apply_library_event(LibraryEvent::SearchDebounced(1));
        assert_eq!(visible_names(&session), ["Thriller"]);

        assert!(session.set_search_query("  ".into()).is_none());
        assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

        drop(session.set_search_query("thr".into()));
        session.apply_library_event(LibraryEvent::SearchDebounced(3));
        assert_eq!(visible_names(&session), ["Thriller"]);
        session.clear_search();
        assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);
        assert_eq!(session.library.search_query(), "");
    }

    #[test]
    fn visible_indices_map_back_to_the_library() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![
                album("Abbey Road", "Beatles", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        drop(session.set_search_query("jackson".into()));
        session.apply_library_event(LibraryEvent::SearchDebounced(1));

        let lib = &session.library;
        assert_eq!(lib.visible_albums().len(), 1);
        assert_eq!(lib.albums[lib.album_index(0)].name, "Thriller");
        assert_eq!(lib.tracks[lib.track_index(0)].album, "Thriller");
        assert_eq!(lib.artists[lib.artist_index(0)].name, "Jackson");
    }

    #[test]
    fn loading_refreshes_the_active_search() {
        let mut session = test_session();
        drop(session.set_search_query("thr".into()));
        session.apply_library_event(LibraryEvent::SearchDebounced(1));
        assert!(session.library.visible_albums().is_empty());

        loaded(
            &mut session,
            vec![
                album("Abbey Road", "Beatles", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        assert_eq!(visible_names(&session), ["Thriller"]);
    }

    #[test]
    fn playlists_and_genres_follow_the_query() {
        let mut session = test_session();
        session.library.genres = vec!["Rock".into(), "Pop".into()];
        session.playlists.playlists = ["Road trip", "Focus"]
            .into_iter()
            .map(|name| Playlist {
                id: name.into(),
                name: name.into(),
                tracks: Vec::new(),
                track_count: 0,
                total_duration: Duration::ZERO,
            })
            .collect();
        drop(session.set_search_query("road".into()));
        session.apply_library_event(LibraryEvent::SearchDebounced(1));
        // Genres only refresh with a genre or query event; the playlist
        // list is whatever the last refresh saw.
        session.refresh_search();
        let lib = &session.library;
        let playlists = lib.visible_playlists(&session.playlists.playlists);
        assert_eq!(playlists.len(), 1);
        assert_eq!(playlists[0].name, "Road trip");
        assert_eq!(lib.playlist_index(0), 0);
        assert!(lib.visible_genres().is_empty());

        session.apply_library_event(LibraryEvent::GenresLoaded(vec![
            "Rock".into(),
            "Roadhouse".into(),
        ]));
        assert_eq!(session.library.visible_genres(), ["Roadhouse"]);
        // Loading sorts the genres: "Roadhouse" now precedes "Rock".
        assert_eq!(session.library.genre_index(0), 0);
    }

    #[test]
    fn favorite_changes_reach_the_search_results() {
        let mut session = super::super::test_support::session_with_two_sources().0;
        loaded(
            &mut session,
            vec![
                album("Abbey Road", "Beatles", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        drop(session.set_search_query("thriller".into()));
        session.apply_library_event(LibraryEvent::SearchDebounced(1));
        session.set_favorite_local("local", "2", true);
        assert!(session.library.visible_tracks()[0].is_favorite);
        assert!(session.library.visible_albums()[0].tracks[0].is_favorite);
    }

    #[test]
    fn hiding_compilations_refreshes_the_artist_list() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![
                album("Hits", "Various Artists", 1),
                album("Thriller", "Jackson", 2),
            ],
            CoverSet::new(),
        );
        assert_eq!(session.library.visible_artists().len(), 2);
        session.set_show_compilations_in_artists(false);
        let artists = session.library.visible_artists();
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].name, "Jackson");
        assert_eq!(
            session.library.artists[session.library.artist_index(0)].name,
            "Jackson"
        );
        session.set_show_compilations_in_artists(true);
        assert_eq!(session.library.visible_artists().len(), 2);
    }

    #[test]
    fn single_shot_load_reports_changed_and_removed_covers() {
        let mut session = test_session();
        let LibraryApplied::Loaded { covers: delta } = loaded(
            &mut session,
            vec![album("A", "x", 1), album("B", "x", 2)],
            covers(&[("a", 1), ("b", 2)]),
        ) else {
            panic!("expected Loaded");
        };
        assert_eq!(delta.changed.len(), 2);
        assert!(session.library.covers.contains("a"));

        let LibraryApplied::Loaded { covers: delta } = loaded(
            &mut session,
            vec![album("A", "x", 1)],
            covers(&[("a", 1), ("c", 3)]),
        ) else {
            panic!("expected Loaded");
        };
        assert_eq!(delta.changed, ["c"]);
        assert_eq!(delta.removed, ["b"]);
    }

    fn batch(
        session: &mut Session,
        generation: u64,
        albums: Vec<Arc<Album>>,
        c: CoverSet,
    ) -> LibraryApplied {
        session.apply_library_event(LibraryEvent::Batch {
            generation,
            provider_id: session.providers.registry.active_id().to_string(),
            albums,
            covers: c,
        })
    }

    fn complete(session: &mut Session, generation: u64) -> LibraryApplied {
        session.apply_library_event(LibraryEvent::LoadComplete {
            generation,
            provider_id: session.providers.registry.active_id().to_string(),
        })
    }

    #[test]
    fn progressive_first_load_fills_covers_batch_by_batch() {
        let mut session = test_session();
        let generation = session.library.begin_reload_generation();
        assert!(!session.library.begin_incremental_reload(generation));

        let LibraryApplied::Batch { covers, staged } = batch(
            &mut session,
            generation,
            vec![album("A", "x", 1)],
            covers(&[("a", 1)]),
        ) else {
            panic!("expected Batch");
        };
        assert!(!staged);
        assert_eq!(covers.changed, ["a"]);
        assert!(session.library.covers.contains("a"));
        assert_eq!(session.library.albums.len(), 1);

        let LibraryApplied::Completed { covers } = complete(&mut session, generation) else {
            panic!("expected Completed");
        };
        assert!(covers.is_empty());
    }

    #[test]
    fn staged_refresh_keeps_covers_visible_until_completed() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![album("A", "x", 1), album("B", "x", 2)],
            covers(&[("a", 1), ("b", 2)]),
        );
        let generation = session.library.begin_reload_generation();
        assert!(session.library.begin_incremental_reload(generation));
        session.library.covers.begin_staging();

        let LibraryApplied::Batch {
            covers: delta,
            staged,
        } = batch(
            &mut session,
            generation,
            vec![album("A", "x", 1), album("C", "x", 3)],
            covers(&[("a", 1), ("c", 3)]),
        )
        else {
            panic!("expected Batch");
        };
        assert!(staged && delta.is_empty());
        // Old library and covers still on screen.
        assert_eq!(session.library.albums.len(), 2);
        assert!(session.library.covers.contains("b") && !session.library.covers.contains("c"));

        let LibraryApplied::Completed { covers: delta } = complete(&mut session, generation) else {
            panic!("expected Completed");
        };
        assert_eq!(delta.changed, ["c"]);
        assert_eq!(delta.removed, ["b"]);
        assert!(!delta.cleared);
        assert!(session.library.covers.contains("c") && !session.library.covers.contains("b"));
        assert_eq!(visible_names(&session), ["A", "C"]);
    }

    #[test]
    fn cache_seeded_stages_the_following_batches_instead_of_duplicating_them() {
        let mut session = test_session();
        let generation = session.library.begin_reload_generation();
        let provider_id = session.providers.registry.active_id().to_string();

        // A snapshot cached by an earlier sync paints the view right away.
        let cached = album("Abbey Road", "Beatles", 1);
        let applied = session.apply_library_event(LibraryEvent::CacheSeeded {
            generation,
            provider_id: provider_id.clone(),
            tracks: cached.tracks.clone(),
            albums: vec![cached],
            covers: covers(&[("abbey-road", 1)]),
        });
        assert!(matches!(applied, LibraryApplied::Loaded { .. }));
        assert_eq!(visible_names(&session), ["Abbey Road"]);

        // The fresh network reload's first batch stages instead of
        // appending straight to the visible lists, so the cached row is
        // not duplicated alongside it.
        let LibraryApplied::Batch { staged, .. } = batch(
            &mut session,
            generation,
            vec![album("Thriller", "Jackson", 2)],
            covers(&[("thriller", 2)]),
        ) else {
            panic!("expected Batch");
        };
        assert!(staged);
        assert_eq!(visible_names(&session), ["Abbey Road"]);

        // `LoadComplete` swaps the staged batch in atomically, replacing
        // the cached snapshot instead of piling onto it.
        let LibraryApplied::Completed { .. } = complete(&mut session, generation) else {
            panic!("expected Completed");
        };
        assert_eq!(visible_names(&session), ["Thriller"]);
    }

    fn load_failed(session: &mut Session, generation: u64) -> LibraryApplied {
        session.apply_library_event(LibraryEvent::LoadFailed {
            generation,
            provider_id: session.providers.registry.active_id().to_string(),
            reason: "boom".into(),
            unauthorized: false,
        })
    }

    #[test]
    fn failed_reload_keeps_the_visible_library_and_covers() {
        let mut session = test_session();
        loaded(
            &mut session,
            vec![album("A", "x", 1), album("B", "x", 2)],
            covers(&[("a", 1), ("b", 2)]),
        );
        let generation = session.library.begin_reload_generation();
        session.library.scanning = true;
        assert!(session.library.begin_incremental_reload(generation));
        session.library.covers.begin_staging();
        // Only part of the library arrived before the failure.
        batch(
            &mut session,
            generation,
            vec![album("C", "x", 3)],
            covers(&[("c", 3)]),
        );

        let applied = load_failed(&mut session, generation);
        assert!(matches!(applied, LibraryApplied::LoadFailed(r) if r == "boom"));
        assert!(!session.library.scanning);
        assert_eq!(visible_names(&session), ["A", "B"]);
        assert!(session.library.covers.contains("a") && session.library.covers.contains("b"));
        assert!(!session.library.covers.contains("c"));
        // The dropped staging cannot be swapped in by a late completion.
        assert!(!session.library.is_staging(generation));
    }

    #[test]
    fn failed_reload_is_ignored_once_superseded() {
        let mut session = test_session();
        let generation = session.library.begin_reload_generation();
        session.library.begin_reload_generation();
        assert!(matches!(
            load_failed(&mut session, generation),
            LibraryApplied::Stale
        ));
    }

    /// A local provider whose library query always fails with the given error.
    struct FailingProvider(ProviderError);

    #[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
    #[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
    impl MusicProvider for FailingProvider {
        fn id(&self) -> &str {
            "local"
        }
        fn name(&self) -> &str {
            "failing"
        }
        fn provider_type(&self) -> ProviderType {
            ProviderType::Local
        }
        async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
            Err(self.0.clone())
        }
        async fn browse_artists(&self) -> Result<Vec<crate::library::Artist>, ProviderError> {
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
        async fn get_lyrics(
            &self,
            _track: &Track,
        ) -> Result<Option<crate::library::Lyrics>, ProviderError> {
            Ok(None)
        }
        async fn sync_library(
            &self,
            _progress: Arc<crate::library::scan_progress::ScanProgress>,
        ) -> Result<usize, ProviderError> {
            Ok(0)
        }
    }

    #[tokio::test]
    async fn local_database_error_keeps_the_library() {
        let mut session = test_session();
        loaded(&mut session, vec![album("A", "x", 1)], covers(&[("a", 1)]));
        let generation = session.library.begin_reload_generation();
        let id = session.providers.registry.active_id().to_string();
        let event = first_event(load_local(
            Arc::new(FailingProvider(ProviderError::Database("disk I/O".into()))),
            generation,
            id,
        ))
        .await;
        assert!(matches!(
            event,
            LibraryEvent::LoadFailed {
                unauthorized: false,
                ..
            }
        ));

        let applied = session.apply_library_event(event);
        assert!(matches!(applied, LibraryApplied::LoadFailed(r) if r.contains("disk I/O")));
        assert_eq!(visible_names(&session), ["A"]);
        assert!(session.library.covers.contains("a"));
    }

    #[tokio::test]
    async fn rejected_credentials_in_a_load_are_reported_as_unauthorized() {
        let mut session = test_session();
        loaded(&mut session, vec![album("A", "x", 1)], covers(&[("a", 1)]));
        let generation = session.library.begin_reload_generation();
        let id = session.providers.registry.active_id().to_string();
        let rejected = ProviderError::Unauthorized("Wrong username or password".into());
        let event = first_event(load_local(
            Arc::new(FailingProvider(rejected)),
            generation,
            id.clone(),
        ))
        .await;
        assert!(matches!(
            event,
            LibraryEvent::LoadFailed {
                unauthorized: true,
                ..
            }
        ));

        // The visible library is kept, and the rejection reaches the UI as
        // a typed outcome rather than a generic failure.
        let applied = session.apply_library_event(event);
        assert!(matches!(
            applied,
            LibraryApplied::Unauthorized { provider_id, reason }
                if provider_id == id && reason == "Wrong username or password"
        ));
        assert_eq!(visible_names(&session), ["A"]);
        assert!(session.library.covers.contains("a"));
    }

    fn scan_complete(session: &mut Session, generation: u64, count: usize) -> LibraryApplied {
        session.apply_library_event(LibraryEvent::ScanComplete {
            generation,
            provider_id: session.providers.registry.active_id().to_string(),
            count,
        })
    }

    #[test]
    fn scan_superseded_by_a_reload_still_reloads_when_it_finishes() {
        let mut session = test_session();
        session.library.scanning = true;
        let scan = session.library.begin_reload_generation();
        // A reload (e.g. a settings change) supersedes the running scan.
        session.library.begin_reload_generation();

        let applied = scan_complete(&mut session, scan, 5);
        assert!(matches!(applied, LibraryApplied::ScanComplete { .. }));
    }

    #[test]
    fn superseded_scan_that_changed_nothing_stays_stale() {
        let mut session = test_session();
        let scan = session.library.begin_reload_generation();
        session.library.begin_reload_generation();
        assert!(matches!(
            scan_complete(&mut session, scan, 0),
            LibraryApplied::Stale
        ));
        // ...unless the watcher flagged changes meanwhile.
        session.library.reload_after_scan = true;
        assert!(matches!(
            scan_complete(&mut session, scan, 0),
            LibraryApplied::ScanComplete { .. }
        ));
        assert!(!session.library.reload_after_scan);
    }

    #[test]
    fn rating_reaches_playlist_copies_and_the_current_track() {
        let mut session = test_session();
        let db = crate::library::LibraryDb::open_memory().expect("db");
        let local = crate::provider::local::LocalProvider::new(db, Vec::new());
        session.providers.registry.register(Arc::new(local));
        assert!(session.providers.registry.set_active("local"));
        let rated = track(7);
        session.playlists.playlists.push(Playlist {
            id: "p".into(),
            name: "P".into(),
            tracks: vec![rated.clone(), track(8)],
            track_count: 2,
            total_duration: Duration::ZERO,
        });
        session.playlists.smart_playlist_tracks = vec![rated.clone()];
        session.playback.current_track = Some(rated.clone());

        session.set_rating_local("local", &rated.key(), Some(4));
        let p = &session.playlists.playlists[0];
        assert_eq!(p.tracks[0].rating, Some(4));
        assert_eq!(p.tracks[1].rating, None);
        assert_eq!(session.playlists.smart_playlist_tracks[0].rating, Some(4));
        assert_eq!(
            session.playback.current_track.as_ref().unwrap().rating,
            Some(4)
        );
    }

    #[test]
    fn stored_library_shows_while_the_launch_scan_runs() {
        let mut session = test_session();
        session.library.scan_running = true;
        session.library.scanning = true;
        let scan = session.library.begin_reload_generation();
        // The launch loads the stored library after starting the scan.
        let load = session.library.begin_reload_generation();
        let applied = session.apply_library_event(LibraryEvent::Loaded {
            generation: load,
            provider_id: session.providers.registry.active_id().to_string(),
            tracks: Vec::new(),
            albums: vec![album("A", "x", 1)],
            covers: covers(&[]),
        });
        assert!(matches!(applied, LibraryApplied::Loaded { .. }));
        assert_eq!(visible_names(&session), ["A"]);
        // The scan's progress stays up until the scan itself ends.
        assert!(session.library.scanning);

        assert!(matches!(
            scan_complete(&mut session, scan, 0),
            LibraryApplied::Stale
        ));
        assert!(!session.library.scanning);
        assert!(!session.library.scan_running);
        assert_eq!(visible_names(&session), ["A"]);
    }

    #[test]
    fn scan_of_another_provider_stays_stale() {
        let mut session = test_session();
        let scan = session.library.begin_reload_generation();
        session.library.begin_reload_generation();
        let applied = session.apply_library_event(LibraryEvent::ScanComplete {
            generation: scan,
            provider_id: "elsewhere".into(),
            count: 5,
        });
        assert!(matches!(applied, LibraryApplied::Stale));
    }

    #[test]
    fn stale_events_change_no_covers() {
        let mut session = test_session();
        let generation = session.library.begin_reload_generation();
        session.library.begin_reload_generation();
        let applied = batch(
            &mut session,
            generation,
            vec![album("A", "x", 1)],
            covers(&[("a", 1)]),
        );
        assert!(matches!(applied, LibraryApplied::Stale));
        assert!(session.library.covers.is_empty());
    }

    #[test]
    fn a_favorite_toggle_stays_with_the_provider_of_the_track() {
        use super::super::test_support::session_with_two_sources;
        let (mut session, remote) = session_with_two_sources();
        // The browsed local library holds a track with the very same key.
        session.library.tracks = vec![Arc::new(track(7))];
        session.playback.current_track = Some(remote.clone());

        drop(session.toggle_favorite(&remote));
        assert!(session.playback.current_track.as_ref().unwrap().is_favorite);
        assert!(!session.library.tracks[0].is_favorite);

        // Toggling again flips the playing copy back, not the library's.
        let mut stale = remote.clone();
        stale.is_favorite = false;
        drop(session.toggle_favorite(&stale));
        assert!(!session.playback.current_track.as_ref().unwrap().is_favorite);
        assert!(!session.library.tracks[0].is_favorite);

        // And the local track is its own.
        let local = Track::clone(&session.library.tracks[0]);
        drop(session.toggle_favorite(&local));
        assert!(session.library.tracks[0].is_favorite);
        assert!(!session.playback.current_track.as_ref().unwrap().is_favorite);
    }

    #[test]
    fn a_rating_stays_with_the_provider_of_the_track() {
        use super::super::test_support::session_with_two_sources;
        let (mut session, remote) = session_with_two_sources();
        session.library.tracks = vec![Arc::new(track(7))];
        session.playback.current_track = Some(remote.clone());

        drop(session.set_rating(&remote, 5));
        assert_eq!(
            session.playback.current_track.as_ref().unwrap().rating,
            Some(5)
        );
        assert_eq!(session.library.tracks[0].rating, None);
    }

    #[test]
    fn a_track_of_an_unregistered_provider_is_left_alone() {
        let mut session = test_session();
        let mut radio = track(1);
        radio.provider_id = "radio".into();
        assert!(session.toggle_favorite(&radio).is_none());
        assert!(session.set_rating(&radio, 3).is_none());
    }
}
