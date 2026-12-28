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

/// Async results of the library workflows; feed them to
/// [`Session::apply_library_event`].
#[derive(Debug, Clone)]
pub enum LibraryEvent {
    /// A scan finished; `count` tracks were updated, or why it failed. `generation` and
    /// `provider_id` identify the reload/scan it belongs to, so stale
    /// results (superseded by a later reload or a provider switch) are
    /// ignored.
    ScanComplete {
        generation: u64,
        provider_id: String,
        count: Result<usize, String>,
    },
    /// The library's tracks were pointed at files renamed on disk.
    Relocated,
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
    TopTracksLoaded { artist: String, tracks: Vec<Track> },
    GenresLoaded {
        provider_id: String,
        genres: Vec<String>,
    },
    GenreTracksLoaded {
        provider_id: String,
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
    /// anything, `error` is why it failed.
    ScanComplete {
        reload: Reload,
        error: Option<String>,
    },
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
                        .map_err(|e| {
                            tracing::error!("library scan failed: {e}");
                            e.to_string()
                        })
                    })
                };
                #[cfg(not(target_arch = "wasm32"))]
                let scan = async move {
                    provider.sync_library(progress).await.map_err(|e| {
                        tracing::error!("sync_library failed: {e}");
                        e.to_string()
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
            Some(p) if p.provider_type() == ProviderType::Local => {
                self.scan_with(async move { Ok(work.await) })
            }
            _ => Effect::none(),
        }
    }

    /// Runs `work`, which points the library's tracks at files renamed on
    /// disk, whatever the active provider or a running scan: it carries the
    /// only map from the old paths to the new ones. The library reloads
    /// after it.
    pub fn follow_renames(
        &self,
        work: impl Future<Output = usize> + Send + 'static,
    ) -> Effect<LibraryEvent> {
        Effect::future(async move {
            work.await;
            LibraryEvent::Relocated
        })
    }

    fn scan_with(
        &mut self,
        work: impl Future<Output = Result<usize, String>> + Send + 'static,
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
                // A failed scan may have stored part of what it found.
                let changed = !matches!(count, Ok(0));
                let error = count.as_ref().err().cloned();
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
                            error,
                        };
                    }
                    if !changed && !pending {
                        return LibraryApplied::Stale;
                    }
                    return LibraryApplied::ScanComplete {
                        reload: self.reload_library(),
                        error,
                    };
                }
                self.library.scanning = false;
                self.library.scan_progress.reset();
                if let Ok(count) = &count {
                    tracing::info!("Library scan complete: {count} tracks updated");
                }
                // Only reload if tracks actually changed, to avoid
                // unnecessary view rebuilds (which reset scroll position).
                let pending = std::mem::take(&mut self.library.reload_after_scan);
                if self.library.rescan_after_scan {
                    // Asked for while this one ran: scan again, and show
                    // both scans' changes once the second ends.
                    self.library.rescan_after_scan = false;
                    self.library.reload_after_scan = pending || changed;
                    return LibraryApplied::ScanComplete {
                        reload: self.scan_library(),
                        error,
                    };
                }
                let reload = if changed || pending || self.library.tracks.is_empty() {
                    self.reload_library()
                } else {
                    Reload::none()
                };
                LibraryApplied::ScanComplete { reload, error }
            }
            LibraryEvent::Relocated => {
                if !self.providers.active_is(ProviderType::Local) {
                    return LibraryApplied::Done;
                }
                if self.library.scan_running {
                    // It may have listed the files before they moved.
                    self.library.rescan_after_scan = true;
                } else if self.library.scanning {
                    self.library.reload_after_scan = true;
                } else {
                    return LibraryApplied::ScanComplete {
                        reload: self.reload_library(),
                        error: None,
                    };
                }
                LibraryApplied::Done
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
                    self.refresh_queue_from_library();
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
                    return LibraryApplied::ScanComplete {
                        reload,
                        error: None,
                    };
                }
                LibraryApplied::ScanComplete {
                    reload: self.reload_library(),
                    error: None,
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
                self.refresh_queue_from_library();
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
                self.refresh_queue_from_library();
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
            LibraryEvent::GenresLoaded {
                provider_id,
                genres,
            } => {
                // The source may have been switched since the request.
                if provider_id != self.providers.registry.active_id() {
                    return LibraryApplied::Stale;
                }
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
            LibraryEvent::GenreTracksLoaded {
                provider_id,
                idx,
                tracks,
            } => {
                if provider_id != self.providers.registry.active_id() {
                    return LibraryApplied::Stale;
                }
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
        let provider_id = provider.id().to_string();
        Effect::future(async move {
            let genres = provider.list_genres().await.unwrap_or_else(|e| {
                tracing::debug!("list_genres: {e}");
                Vec::new()
            });
            LibraryEvent::GenresLoaded {
                provider_id,
                genres,
            }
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
        let provider_id = provider.id().to_string();
        Effect::future(async move {
            let tracks = provider
                .get_tracks_by_genre(&genre)
                .await
                .unwrap_or_default();
            LibraryEvent::GenreTracksLoaded {
                provider_id,
                idx,
                tracks,
            }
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

mod covers;
mod local_load;
mod remote_load;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

use covers::*;
use local_load::*;
use remote_load::*;
