// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Cover thumbnails of the library: what the persisted cache says about a
//! local album's, reading them from the files, and fetching a remote
//! provider's.

use super::*;

/// Concurrent cover decodes while loading the local library.
#[cfg(not(target_arch = "wasm32"))]
const COVER_DECODE_CONCURRENCY: usize = 4;

/// Concurrent cover requests while loading a remote library.
const COVER_FETCH_CONCURRENCY: usize = 8;

/// Fetch one album's cover through the provider; the bytes are decoded on
/// the blocking pool.
pub(super) async fn provider_cover(
    provider: &dyn MusicProvider,
    album: &Album,
) -> Option<CoverThumb> {
    let bytes = provider.get_cover_art(album).await.ok().flatten()?;
    crate::task::spawn_blocking(move || CoverThumb::from_bytes(&bytes))
        .await
        .ok()
        .flatten()
}

/// One album's cover as [`album_covers`] finds it: the album key, its
/// thumbnail (`None` for "no cover"), and the cache entry to store when what
/// the cache held was missing or stale.
pub(super) type AlbumCover = (String, Option<CoverThumb>, Option<(String, CachedThumb)>);

/// What the persisted cache says about an album's cover, given the current
/// `stamp` of its first track and (when the cache holds "no cover") the
/// `coverless` stamp: `Some(thumb)` when the entry is still valid, `None`
/// when the cover must be read again.
pub(super) fn cache_verdict(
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
pub(super) async fn album_covers(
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
pub(super) async fn album_covers(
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
pub(super) async fn keyed_cover(
    provider: &dyn MusicProvider,
    key: String,
    album: Album,
) -> (String, Option<CoverThumb>) {
    let thumb = provider_cover(provider, &album).await;
    (key, thumb)
}

/// Covers of one batch of albums, fetched concurrently.
pub(super) async fn batch_covers(
    provider: &Arc<dyn MusicProvider>,
    albums: &[Arc<Album>],
) -> CoverSet {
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
