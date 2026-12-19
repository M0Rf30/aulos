// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Normalised search keys and debounce helpers for the library search.
//!
//! Normalising (case, diacritics, punctuation) every album/artist/track
//! string on each keystroke allocated ~3 strings per track. The keys are
//! built once per library generation and reused until the library changes.
//! A query is split into words ([`query_tokens`]) that must all occur in a
//! key, in any order and across its fields: `"jackson thriller"` finds the
//! album Thriller by Michael Jackson, and `"beyonce"` finds Beyoncé.

use super::{Album, Artist, Track};
use crate::online::scrobble::import::normalize_text;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Delay between the last keystroke and the library filter pass.
pub const SEARCH_DEBOUNCE_MS: u64 = 150;

/// The normalised keys of one state of the library.
struct Keys {
    generation: u64,
    albums: Vec<String>,
    artists: Vec<String>,
    tracks: Vec<String>,
}

impl Keys {
    fn build(
        generation: u64,
        albums: &[Arc<Album>],
        artists: impl Iterator<Item = impl AsRef<str>>,
        tracks: &[Arc<Track>],
    ) -> Self {
        Self {
            generation,
            albums: albums
                .iter()
                .map(|a| normalize_text(&format!("{} {}", a.name, a.artist)))
                .collect(),
            artists: artists.map(|name| normalize_text(name.as_ref())).collect(),
            tracks: tracks
                .iter()
                .map(|t| normalize_text(&format!("{} {} {}", t.title, t.artist, t.album)))
                .collect(),
        }
    }
}

/// Keys built on a worker thread, waiting to be adopted.
type Pending = Arc<Mutex<Option<Keys>>>;

#[derive(Default)]
pub struct SearchIndex {
    built_gen: Option<u64>,
    albums: Vec<String>,
    artists: Vec<String>,
    tracks: Vec<String>,
    /// Where [`Self::prebuild`] leaves its keys.
    pending: Pending,
    /// A prebuild is running.
    building: Arc<AtomicBool>,
}

impl SearchIndex {
    /// Rebuild the keys if `generation` differs from the one they were built
    /// for. Keys that [`Self::prebuild`] made for this state are adopted
    /// as they are; otherwise they are built here.
    pub fn ensure(
        &mut self,
        generation: u64,
        albums: &[Arc<Album>],
        artists: &[Artist],
        tracks: &[Arc<Track>],
    ) {
        if self.built_gen == Some(generation)
            && self.albums.len() == albums.len()
            && self.artists.len() == artists.len()
            && self.tracks.len() == tracks.len()
        {
            return;
        }
        let ready = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let keys = match ready {
            Some(keys)
                if keys.generation == generation
                    && keys.albums.len() == albums.len()
                    && keys.artists.len() == artists.len()
                    && keys.tracks.len() == tracks.len() =>
            {
                keys
            }
            _ => Keys::build(generation, albums, artists.iter().map(|a| &a.name), tracks),
        };
        self.built_gen = Some(keys.generation);
        self.albums = keys.albums;
        self.artists = keys.artists;
        self.tracks = keys.tracks;
    }

    /// Starts building the keys of the library as it is (`generation`) on a
    /// worker thread, so the first search after a load does not pause the UI
    /// to normalise every track. Does nothing when they are built or being
    /// built, and in the browser (one thread: it would only move the work).
    pub fn prebuild(
        &self,
        generation: u64,
        albums: &[Arc<Album>],
        artists: &[Artist],
        tracks: &[Arc<Track>],
    ) {
        if cfg!(target_arch = "wasm32")
            || self.built_gen == Some(generation)
            || self
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|keys| keys.generation == generation)
            || self.building.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let (albums, tracks) = (albums.to_vec(), tracks.to_vec());
        let artists: Vec<String> = artists.iter().map(|a| a.name.clone()).collect();
        let (pending, building) = (Arc::clone(&self.pending), Arc::clone(&self.building));
        let build = move || {
            let keys = Keys::build(generation, &albums, artists.iter(), &tracks);
            *pending.lock().unwrap_or_else(|e| e.into_inner()) = Some(keys);
            building.store(false, Ordering::Release);
        };
        // A plain thread: the caller is the UI thread, with no async runtime.
        #[cfg(not(target_arch = "wasm32"))]
        if std::thread::Builder::new()
            .name("search-index".to_owned())
            .spawn(build)
            .is_err()
        {
            self.building.store(false, Ordering::Release);
        }
        #[cfg(target_arch = "wasm32")]
        build();
    }

    #[must_use]
    pub fn album_matches(&self, i: usize, tokens: &[String]) -> bool {
        self.albums.get(i).is_some_and(|k| contains_all(k, tokens))
    }

    #[must_use]
    pub fn artist_matches(&self, i: usize, tokens: &[String]) -> bool {
        self.artists.get(i).is_some_and(|k| contains_all(k, tokens))
    }

    #[must_use]
    pub fn track_matches(&self, i: usize, tokens: &[String]) -> bool {
        self.tracks.get(i).is_some_and(|k| contains_all(k, tokens))
    }
}

/// The words of a typed query, normalised like the keys.
#[must_use]
pub fn query_tokens(query: &str) -> Vec<String> {
    normalize_text(query)
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Whether the normalised `text` contains every one of `tokens`.
#[must_use]
pub fn contains_all(text: &str, tokens: &[String]) -> bool {
    tokens.iter().all(|t| text.contains(t.as_str()))
}

/// Whether a delayed debounce message is still the latest one issued.
#[must_use]
pub fn is_latest_generation(pending: u64, latest: u64) -> bool {
    pending == latest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounce_only_latest_generation_fires() {
        assert!(is_latest_generation(3, 3));
        assert!(!is_latest_generation(2, 3));
    }

    #[test]
    fn prebuilt_keys_match_like_the_keys_built_on_demand() {
        let album = |name: &str, artist: &str| {
            Arc::new(Album::new(
                name.into(),
                artist.into(),
                2000,
                Vec::new(),
                None,
            ))
        };
        let albums = vec![
            album("Thriller", "Michael Jackson"),
            album("Halo", "Beyoncé"),
        ];
        let mut index = SearchIndex::default();
        index.prebuild(7, &albums, &[], &[]);
        // Wait for the worker (it is detached).
        for _ in 0..500 {
            if index.pending.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        index.ensure(7, &albums, &[], &[]);
        assert!(index.album_matches(1, &query_tokens("beyonce")));
        assert!(index.album_matches(0, &query_tokens("jackson thriller")));
        assert!(!index.album_matches(0, &query_tokens("beyonce")));
    }

    #[test]
    fn empty_index_matches_nothing() {
        let idx = SearchIndex::default();
        let q = query_tokens("a");
        assert!(!idx.album_matches(0, &q));
        assert!(!idx.track_matches(0, &q));
        assert!(!idx.artist_matches(0, &q));
    }

    #[test]
    fn words_match_in_any_order_across_fields() {
        let tokens = |q: &str| query_tokens(q);
        let key = normalize_text("Thriller Michael Jackson");
        assert!(contains_all(&key, &tokens("jackson thriller")));
        assert!(contains_all(&key, &tokens("  mich  thr ")));
        assert!(!contains_all(&key, &tokens("thriller queen")));
    }

    #[test]
    fn case_diacritics_and_punctuation_are_ignored() {
        let key = normalize_text("Halo Beyoncé");
        assert!(contains_all(&key, &query_tokens("BEYONCE")));
        assert!(contains_all(
            &normalize_text("AC/DC"),
            &query_tokens("ac/dc")
        ));
        assert!(contains_all(
            &normalize_text("Sigur Rós"),
            &query_tokens("ros")
        ));
    }

    #[test]
    fn ensure_is_idempotent_for_same_generation() {
        let mut idx = SearchIndex::default();
        idx.ensure(1, &[], &[], &[]);
        assert_eq!(idx.built_gen, Some(1));
        idx.ensure(1, &[], &[], &[]);
        idx.ensure(2, &[], &[], &[]);
        assert_eq!(idx.built_gen, Some(2));
    }
}
