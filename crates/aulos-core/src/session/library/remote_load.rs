// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The load of a remote provider's library: its cache first, then the
//! server's albums in batches.

use super::*;

/// Albums fetched per batch from a remote provider.
const BATCH_SIZE: usize = 50;

/// Whether a remote provider's cached library can be kept as is: there is
/// one, and the server reports the same library marker it was synced at.
/// A server without a marker always gets the full sync.
pub(super) fn can_skip_sync(has_cache: bool, cached: Option<i64>, server: Option<i64>) -> bool {
    has_cache && matches!((cached, server), (Some(a), Some(b)) if a == b)
}

pub(super) async fn sync_marker(provider_id: &str) -> Option<i64> {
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

pub(super) async fn store_sync_marker(provider_id: &str, marker: Option<i64>) {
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
pub(super) async fn refresh_cached_favorites(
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
pub(super) async fn cached_provider_snapshot(
    provider_id: &str,
) -> Option<(Vec<Arc<Track>>, Vec<Arc<Album>>)> {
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
pub(super) async fn cached_provider_covers(provider_id: &str) -> CoverSet {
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
pub(super) async fn persist_provider_batch(
    provider_id: &str,
    albums: &[Arc<Album>],
    covers: &CoverSet,
) {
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
pub(super) async fn prune_provider_cache(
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
pub(super) async fn load_incremental(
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
