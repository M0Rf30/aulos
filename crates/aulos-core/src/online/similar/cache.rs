// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The similar-artist result cache and the provider chain lookup.

#[allow(clippy::wildcard_imports)]
use super::*;

// ---------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheEntry {
    /// Unix seconds.
    pub fetched_at: i64,
    /// Provider id that produced the entry.
    #[serde(default)]
    pub source: String,
    pub artists: Vec<SimilarArtist>,
}

/// Disk cache of similar-artist lookups, keyed by normalised seed name.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimilarCache {
    #[serde(default)]
    entries: HashMap<String, CacheEntry>,
}

/// Cache key of an artist name.
pub fn cache_key(artist: &str) -> String {
    normalize_text(artist)
}

impl SimilarCache {
    /// Load the cache; a missing or corrupt file is an empty cache.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Write the cache atomically (temp file + rename), pruning very old
    /// entries first.
    pub fn save(&mut self, path: &Path, now: i64) -> std::io::Result<()> {
        self.prune(now);
        let json = serde_json::to_vec(self).map_err(std::io::Error::other)?;
        tagcore::fsutil::atomic_write(path, &json, false)
    }

    /// The entry for `artist` if it is younger than [`CACHE_TTL_SECS`].
    pub fn fresh(&self, artist: &str, now: i64) -> Option<&CacheEntry> {
        self.entries
            .get(&cache_key(artist))
            .filter(|e| now - e.fetched_at < CACHE_TTL_SECS && e.fetched_at <= now + 3600)
    }

    /// The entry for `artist` regardless of age.
    pub fn stale(&self, artist: &str) -> Option<&CacheEntry> {
        self.entries.get(&cache_key(artist))
    }

    pub fn insert(&mut self, artist: &str, now: i64, source: &str, artists: Vec<SimilarArtist>) {
        self.entries.insert(
            cache_key(artist),
            CacheEntry {
                fetched_at: now,
                source: source.to_string(),
                artists,
            },
        );
    }

    /// Drop entries that are far past their TTL.
    pub fn prune(&mut self, now: i64) {
        self.entries
            .retain(|_, e| now - e.fetched_at < CACHE_TTL_SECS * PRUNE_AFTER_TTLS);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Similar artists of `seed`: from the fresh cache, else from `chain`
/// (storing the answer), else — when nothing is reachable — from an expired
/// cache entry. `Err` only when nothing at all is known and the network is
/// unreachable.
pub fn resolve(
    cache: &mut SimilarCache,
    chain: &Chain,
    seed: &str,
    now: i64,
) -> Result<Vec<SimilarArtist>, SimilarError> {
    if let Some(entry) = cache.fresh(seed, now) {
        return Ok(entry.artists.clone());
    }
    match chain.similar(seed, FETCH_LIMIT) {
        Ok((source, found)) => {
            cache.insert(seed, now, &source, found.clone());
            Ok(found)
        }
        Err(e) => cache
            .stale(seed)
            .map(|entry| entry.artists.clone())
            .ok_or(e),
    }
}
