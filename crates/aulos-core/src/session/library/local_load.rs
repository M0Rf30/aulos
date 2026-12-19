// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The load of a database-backed library: the library at once, its covers
//! after.

use super::*;

/// Covers resolved per [`LibraryEvent::CoversResolved`] of a local load.
pub(super) const COVER_CHUNK: usize = 48;

/// Reload of a database-backed provider: the library at once, with the
/// persisted thumbnails as they were last launch, then its covers checked
/// against the files (and read where they changed) a chunk at a time, so the
/// UI never waits for covers.
pub(super) fn load_local(
    provider: Arc<dyn MusicProvider>,
    generation: u64,
    provider_id: String,
) -> impl futures::Stream<Item = LibraryEvent> {
    channel_stream(4, move |tx| {
        load_local_into(tx, provider, generation, provider_id)
    })
}

pub(super) async fn load_local_into(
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
