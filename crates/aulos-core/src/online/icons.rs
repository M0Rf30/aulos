// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Podcast artwork and station favicons: fetched a few at a time, decoded to
//! small BGRA thumbnails and cached on disk, so a restart does not download
//! every image again and an image the server does not have is not asked for
//! on every launch.

use super::read_capped_response;

/// Largest icon / artwork body accepted.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Icons downloaded at the same time.
const CONCURRENCY: usize = 6;

static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(CONCURRENCY);

/// What fetching one icon came to.
enum Fetched {
    Icon(u32, u32, Vec<u8>),
    /// The server answered but has no usable image (404, not an image):
    /// worth remembering.
    Unusable,
    /// No answer, or a server error: may work next time.
    Unreachable,
}

/// Fetches a podcast artwork / station favicon URL and decodes it into BGRA
/// pixels at most [`ONLINE_ICON_MAX_DIM`](crate::library::CoverArt::ONLINE_ICON_MAX_DIM)
/// on a side. Served from the disk cache when possible; the network fetch is
/// bounded to [`CONCURRENCY`] at a time, the decode runs on the blocking
/// pool.
pub async fn fetch_icon(url: String) -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(not(target_arch = "wasm32"))]
    let dir = crate::paths::cache_dir().join("icons");
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (dir, url) = (dir.clone(), url.clone());
        let cached = crate::task::spawn_blocking(move || {
            cache::read(&dir, &url, std::time::SystemTime::now())
        })
        .await
        .unwrap_or(cache::Lookup::Absent);
        match cached {
            cache::Lookup::Hit(w, h, bgra) => return Some((w, h, bgra)),
            cache::Lookup::Known => return None,
            cache::Lookup::Absent => {}
        }
    }
    let fetched = {
        let _permit = GATE.acquire().await.ok()?;
        download(&url).await
    };
    match fetched {
        Fetched::Icon(w, h, bgra) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let (dir, url, copy) = (dir, url, bgra.clone());
                let _ = crate::task::spawn_blocking(move || {
                    cache::write(&dir, &url, Some((w, h, &copy)));
                })
                .await;
            }
            Some((w, h, bgra))
        }
        Fetched::Unusable => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let _ = crate::task::spawn_blocking(move || cache::write(&dir, &url, None)).await;
            }
            None
        }
        Fetched::Unreachable => None,
    }
}

async fn download(url: &str) -> Fetched {
    let Ok(response) = crate::http::api().get(url).send().await else {
        return Fetched::Unreachable;
    };
    let status = response.status();
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Fetched::Unreachable;
    }
    if !status.is_success() {
        return Fetched::Unusable;
    }
    let Ok(bytes) = read_capped_response(response, MAX_BYTES).await else {
        return Fetched::Unreachable;
    };
    let decoded = crate::task::spawn_blocking(move || {
        crate::library::CoverArt::decode_thumbnail_bgra(
            &bytes,
            crate::library::CoverArt::ONLINE_ICON_MAX_DIM,
        )
    })
    .await
    .ok()
    .flatten();
    match decoded {
        Some((w, h, bgra)) => Fetched::Icon(w, h, bgra),
        None => Fetched::Unusable,
    }
}

/// The on-disk icon cache: one file per URL (`<md5>.icon`, 8 header bytes of
/// width and height, then BGRA), and an empty `<md5>.none` for an image the
/// server does not have.
#[cfg(not(target_arch = "wasm32"))]
mod cache {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    /// A cached icon stays valid this long (artwork rarely changes).
    const HIT_TTL: Duration = Duration::from_secs(30 * 24 * 3600);
    /// A missing image is asked for again after this long.
    const MISS_TTL: Duration = Duration::from_secs(24 * 3600);
    /// Files kept in the directory (the newest ones).
    const MAX_FILES: usize = 2000;

    pub(super) enum Lookup {
        Hit(u32, u32, Vec<u8>),
        /// Known not to exist (recently).
        Known,
        Absent,
    }

    fn file(dir: &Path, url: &str, extension: &str) -> PathBuf {
        dir.join(format!("{:x}.{extension}", md5::compute(url)))
    }

    fn fresh(path: &Path, ttl: Duration, now: SystemTime) -> bool {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .is_ok_and(|modified| now.duration_since(modified).map_or(true, |age| age < ttl))
    }

    pub(super) fn encode(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + bgra.len());
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(bgra);
        out
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        let width = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
        let height = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
        let pixels = &bytes[8..];
        let expected = usize::try_from(u64::from(width) * u64::from(height) * 4).ok()?;
        (width > 0 && height > 0 && pixels.len() == expected)
            .then(|| (width, height, pixels.to_vec()))
    }

    pub(super) fn read(dir: &Path, url: &str, now: SystemTime) -> Lookup {
        let icon = file(dir, url, "icon");
        if fresh(&icon, HIT_TTL, now)
            && let Some((w, h, bgra)) = std::fs::read(&icon).ok().and_then(|b| decode(&b))
        {
            return Lookup::Hit(w, h, bgra);
        }
        if fresh(&file(dir, url, "none"), MISS_TTL, now) {
            return Lookup::Known;
        }
        Lookup::Absent
    }

    /// Stores the decoded icon, or (`None`) the fact that there is none.
    pub(super) fn write(dir: &Path, url: &str, icon: Option<(u32, u32, &[u8])>) {
        let (path, data) = match icon {
            Some((w, h, bgra)) => (file(dir, url, "icon"), encode(w, h, bgra)),
            None => (file(dir, url, "none"), Vec::new()),
        };
        if let Err(e) = tagcore::fsutil::atomic_write(&path, &data, false) {
            tracing::debug!("Icon cache not written: {e}");
            return;
        }
        tagcore::fsutil::prune_dir(dir, &path, MAX_FILES);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn scratch(name: &str) -> PathBuf {
            std::env::temp_dir().join(format!("aulos-icons-{name}-{}", std::process::id()))
        }

        #[test]
        fn an_icon_round_trips_and_a_damaged_file_is_not_trusted() {
            let pixels = vec![9u8; 2 * 3 * 4];
            let bytes = encode(2, 3, &pixels);
            assert_eq!(decode(&bytes), Some((2, 3, pixels)));
            assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
            assert_eq!(decode(&[0; 4]), None);
            assert_eq!(decode(&encode(0, 0, &[])), None);
        }

        #[test]
        fn hits_and_misses_expire_on_their_own_clocks() {
            let dir = scratch("ttl");
            let _ = std::fs::remove_dir_all(&dir);
            write(&dir, "https://a/x.png", Some((1, 1, &[1, 2, 3, 4])));
            write(&dir, "https://a/missing.png", None);
            let now = SystemTime::now();
            assert!(matches!(
                read(&dir, "https://a/x.png", now),
                Lookup::Hit(1, 1, _)
            ));
            assert!(matches!(
                read(&dir, "https://a/missing.png", now),
                Lookup::Known
            ));
            assert!(matches!(
                read(&dir, "https://a/other.png", now),
                Lookup::Absent
            ));

            let later = now + MISS_TTL + Duration::from_secs(60);
            assert!(matches!(
                read(&dir, "https://a/missing.png", later),
                Lookup::Absent
            ));
            assert!(matches!(
                read(&dir, "https://a/x.png", later),
                Lookup::Hit(..)
            ));
            let much_later = now + HIT_TTL + Duration::from_secs(60);
            assert!(matches!(
                read(&dir, "https://a/x.png", much_later),
                Lookup::Absent
            ));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
