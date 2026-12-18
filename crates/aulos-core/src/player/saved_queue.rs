// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The play queue kept between runs ("Remember queue on exit").
//!
//! A [`SavedQueue`] is a [`QueueParts`] reduced to what survives a restart:
//! tracks of the active provider's library are saved by identity only (the
//! provider and the path or song id; the library hands back the current
//! metadata), tracks that live outside it (podcast episodes, files opened
//! from a file manager, ad hoc URLs) are saved whole. Radio stations, MPD
//! and Soulseek entries are never saved: live streams and a server's own
//! queue have nothing to come back to.
//!
//! [`QueueStore`] is where it lives: a JSON file in the data directory, or
//! `localStorage` in the browser.

use super::queue::{QueueOrigin, QueueParts};
use crate::library::Track;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Bumped when the saved layout changes incompatibly; a file of another
/// version is ignored.
const VERSION: u32 = 1;

/// The queue file's name in the data directory.
#[cfg(not(target_arch = "wasm32"))]
const FILE_NAME: &str = "queue.json";

/// The metadata of a track saved whole; mirrors [`Track`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct TrackData {
    id: i64,
    path: String,
    title: String,
    artist: String,
    album_artist: String,
    album: String,
    genre: String,
    track_number: u32,
    disc_number: u32,
    year: u32,
    duration_ms: u64,
    bitrate: u32,
    sample_rate: u32,
    bit_depth: u32,
    provider_id: String,
    source_uri: String,
    is_favorite: bool,
    rating: Option<u8>,
    rg_track_gain: Option<f32>,
    rg_album_gain: Option<f32>,
    release_type: String,
    added_at: i64,
    favorited_at: i64,
    suffix: String,
}

impl TrackData {
    fn of(track: &Track) -> Self {
        Self {
            id: track.id,
            path: track.path.to_string_lossy().into_owned(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album_artist: track.album_artist.clone(),
            album: track.album.clone(),
            genre: track.genre.clone(),
            track_number: track.track_number,
            disc_number: track.disc_number,
            year: track.year,
            duration_ms: u64::try_from(track.duration.as_millis()).unwrap_or(u64::MAX),
            bitrate: track.bitrate,
            sample_rate: track.sample_rate,
            bit_depth: track.bit_depth,
            provider_id: track.provider_id.to_string(),
            source_uri: track.source_uri.clone(),
            is_favorite: track.is_favorite,
            rating: track.rating,
            rg_track_gain: track.rg_track_gain,
            rg_album_gain: track.rg_album_gain,
            release_type: track.release_type.clone(),
            added_at: track.added_at,
            favorited_at: track.favorited_at,
            suffix: track.suffix.clone(),
        }
    }

    fn into_track(self) -> Track {
        Track {
            id: self.id,
            path: self.path.into(),
            title: self.title,
            artist: self.artist,
            album_artist: self.album_artist,
            album: self.album,
            genre: self.genre,
            track_number: self.track_number,
            disc_number: self.disc_number,
            year: self.year,
            duration: Duration::from_millis(self.duration_ms),
            bitrate: self.bitrate,
            sample_rate: self.sample_rate,
            bit_depth: self.bit_depth,
            provider_id: Arc::from(self.provider_id),
            source_uri: self.source_uri,
            is_favorite: self.is_favorite,
            rating: self.rating,
            rg_track_gain: self.rg_track_gain,
            rg_album_gain: self.rg_album_gain,
            release_type: self.release_type,
            added_at: self.added_at,
            favorited_at: self.favorited_at,
            suffix: self.suffix,
        }
    }
}

/// One saved queue entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SavedTrack {
    /// A track of a provider's library, found again by its path (the song id
    /// for a Subsonic server).
    Library { provider: String, path: String },
    /// A track that is not in a library, kept whole.
    Detached { data: Box<TrackData> },
}

impl SavedTrack {
    /// How `track` is saved; `None` for what is never saved.
    fn of(track: &Track) -> Option<Self> {
        let provider = &*track.provider_id;
        let in_library = match provider {
            "local" => track.id > 0,
            p if p.starts_with("subsonic") => true,
            // A live stream has no duration: nothing to come back to.
            "url" if !track.duration.is_zero() => false,
            "podcast" => false,
            _ => return None,
        };
        Some(if in_library {
            Self::Library {
                provider: provider.to_owned(),
                path: track.path.to_string_lossy().into_owned(),
            }
        } else {
            Self::Detached {
                data: Box::new(TrackData::of(track)),
            }
        })
    }

    /// The track again; `lookup` finds a library track by provider and path.
    /// `None` when it is gone.
    fn resolve(
        self,
        lookup: &mut impl FnMut(&str, &Path) -> Option<Arc<Track>>,
    ) -> Option<Arc<Track>> {
        match self {
            Self::Library { provider, path } => lookup(&provider, Path::new(&path)),
            Self::Detached { data } => {
                let track = data.into_track();
                still_playable(&track).then(|| Arc::new(track))
            }
        }
    }
}

/// Whether a track saved whole can still be played: its local file exists
/// (the browser cannot tell, so it keeps none), a stream URL always.
fn still_playable(track: &Track) -> bool {
    let downloaded = !track.path.as_os_str().is_empty();
    match &*track.provider_id {
        "local" => file_exists(&track.path),
        "podcast" => !downloaded || file_exists(&track.path),
        _ => true,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file_exists(path: &Path) -> bool {
    path.exists()
}

#[cfg(target_arch = "wasm32")]
fn file_exists(_path: &Path) -> bool {
    false
}

/// The queue in a form that can be written down.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedQueue {
    version: u32,
    /// Canonical order.
    tracks: Vec<SavedTrack>,
    /// Same length as `tracks`.
    kinds: Vec<QueueOrigin>,
    /// Play order: indices into `tracks`.
    order: Vec<usize>,
    /// Position in `order` of the current track.
    index: usize,
    /// Whether `order` is a shuffle.
    shuffled: bool,
    context_label: Option<String>,
    /// How far into the current track playback was.
    position_ms: u64,
}

/// A queue with some entries dropped (see [`compact`]).
struct Compacted<T> {
    entries: Vec<(T, QueueOrigin)>,
    order: Vec<usize>,
    index: usize,
    /// Whether the current entry survived; if not, `index` is the entry that
    /// follows it (or the last one) and its position no longer applies.
    current_kept: bool,
}

/// Drops the `None` entries of a queue (`entries` in canonical order, `order`
/// its play order, `index` the current play position), keeping the order of
/// the others. `None` when nothing is left or `order` does not fit `entries`.
fn compact<T>(
    entries: Vec<Option<(T, QueueOrigin)>>,
    order: &[usize],
    index: usize,
) -> Option<Compacted<T>> {
    if order.len() != entries.len() || index >= order.len() {
        return None;
    }
    let mut new_index_of = vec![None; entries.len()];
    let mut kept = Vec::with_capacity(entries.len());
    for (i, entry) in entries.into_iter().enumerate() {
        if let Some(entry) = entry {
            new_index_of[i] = Some(kept.len());
            kept.push(entry);
        }
    }
    if kept.is_empty() {
        return None;
    }
    let mut new_order = Vec::with_capacity(kept.len());
    let mut new_current = None;
    let mut kept_before_current = 0;
    for (pos, &canonical) in order.iter().enumerate() {
        let new = *new_index_of.get(canonical)?;
        if let Some(new) = new {
            if pos == index {
                new_current = Some(new_order.len());
            }
            if pos < index {
                kept_before_current += 1;
            }
            new_order.push(new);
        }
    }
    let current_kept = new_current.is_some();
    // A dropped current track hands over to the one after it.
    let index = new_current.unwrap_or_else(|| kept_before_current.min(kept.len() - 1));
    Some(Compacted {
        entries: kept,
        order: new_order,
        index,
        current_kept,
    })
}

impl SavedQueue {
    /// What to save of `parts` with playback `position` in the current track;
    /// `None` when nothing in the queue is worth keeping.
    pub fn capture(parts: &QueueParts, position: Duration) -> Option<Self> {
        let entries = parts
            .tracks
            .iter()
            .zip(&parts.kinds)
            .map(|(track, &kind)| SavedTrack::of(track).map(|saved| (saved, kind)))
            .collect();
        let compacted = compact(entries, &parts.order, parts.index)?;
        let (tracks, kinds) = compacted.entries.into_iter().unzip();
        Some(Self {
            version: VERSION,
            tracks,
            kinds,
            order: compacted.order,
            index: compacted.index,
            shuffled: parts.shuffled,
            context_label: parts.context_label.clone(),
            position_ms: if compacted.current_kept {
                u64::try_from(position.as_millis()).unwrap_or(u64::MAX)
            } else {
                0
            },
        })
    }

    /// The queue to rebuild and the position to resume at. `lookup` finds a
    /// library track by provider and path; tracks it cannot find, and saved
    /// whole ones that can no longer be played, are dropped, and the queue
    /// moves to the track after a dropped current one (from its start).
    /// `None` when nothing is left or the data cannot be a queue.
    pub fn restore(
        self,
        mut lookup: impl FnMut(&str, &Path) -> Option<Arc<Track>>,
    ) -> Option<(QueueParts, Duration)> {
        if self.version != VERSION || self.kinds.len() != self.tracks.len() {
            return None;
        }
        let entries = self
            .tracks
            .into_iter()
            .zip(self.kinds)
            .map(|(saved, kind)| saved.resolve(&mut lookup).map(|track| (track, kind)))
            .collect();
        let compacted = compact(entries, &self.order, self.index)?;
        let (tracks, kinds): (Vec<_>, Vec<_>) = compacted.entries.into_iter().unzip();
        let current = &tracks[compacted.order[compacted.index]];
        let mut position = Duration::from_millis(self.position_ms);
        // Saved at (or past) the very end, or the current track is gone.
        if !compacted.current_kept || (!current.duration.is_zero() && position >= current.duration)
        {
            position = Duration::ZERO;
        }
        Some((
            QueueParts {
                tracks,
                kinds,
                order: compacted.order,
                index: compacted.index,
                shuffled: self.shuffled,
                context_label: self.context_label,
            },
            position,
        ))
    }
}

/// Where the saved queue lives and the bookkeeping that keeps overlapping
/// background writes in order.
#[derive(Debug, Clone, Default)]
pub struct QueueStore {
    target: Target,
    writes: Arc<Writes>,
}

#[derive(Debug, Clone, Default)]
enum Target {
    /// Nothing is read or written.
    #[default]
    Nowhere,
    #[cfg(not(target_arch = "wasm32"))]
    File(PathBuf),
    #[cfg(target_arch = "wasm32")]
    Browser,
}

#[derive(Debug, Default)]
struct Writes {
    /// The last ticket handed out.
    issued: AtomicU64,
    /// The newest ticket that was written; older ones are stale.
    applied: Mutex<u64>,
}

impl QueueStore {
    /// A store that keeps nothing.
    pub fn nowhere() -> Self {
        Self::default()
    }

    /// The store of a launch: `queue.json` in the data directory, or the
    /// browser's local storage.
    pub fn standard() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::at(crate::paths::data_dir().join(FILE_NAME))
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                target: Target::Browser,
                writes: Arc::default(),
            }
        }
    }

    /// A store in the file `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn at(path: PathBuf) -> Self {
        Self {
            target: Target::File(path),
            writes: Arc::default(),
        }
    }

    /// The saved queue; `None` when there is none or it cannot be read.
    pub fn load(&self) -> Option<SavedQueue> {
        let bytes = match &self.target {
            Target::Nowhere => return None,
            #[cfg(not(target_arch = "wasm32"))]
            Target::File(path) => match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                Err(e) => {
                    tracing::warn!("Could not read the saved queue {}: {e}", path.display());
                    return None;
                }
            },
            #[cfg(target_arch = "wasm32")]
            Target::Browser => crate::web_storage::get(crate::web_storage::QUEUE_KEY)?.into_bytes(),
        };
        match serde_json::from_slice(&bytes) {
            Ok(saved) => Some(saved),
            Err(e) => {
                tracing::warn!("Ignoring an unreadable saved queue: {e}");
                None
            }
        }
    }

    /// Whether the store keeps anything at all.
    pub fn is_somewhere(&self) -> bool {
        !matches!(self.target, Target::Nowhere)
    }

    /// A ticket for the next [`Self::write`]. Take it when the write is
    /// decided, not when it runs: of two writes in flight, the one decided
    /// later wins, whichever finishes first.
    pub fn ticket(&self) -> u64 {
        self.writes.issued.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Replaces the saved queue with `queue`, or removes it for `None`.
    /// Skipped when a newer ticket was already written.
    ///
    /// # Errors
    /// A message when the data cannot be stored.
    pub fn write(&self, ticket: u64, queue: Option<&SavedQueue>) -> Result<(), String> {
        let mut applied = self
            .writes
            .applied
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if ticket < *applied {
            return Ok(());
        }
        *applied = ticket;
        match (&self.target, queue) {
            (Target::Nowhere, _) => Ok(()),
            #[cfg(not(target_arch = "wasm32"))]
            (Target::File(path), Some(queue)) => {
                let json = serde_json::to_vec(queue).map_err(|e| e.to_string())?;
                crate::fs_atomic::write(path, &json, true).map_err(|e| e.to_string())
            }
            #[cfg(not(target_arch = "wasm32"))]
            (Target::File(path), None) => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
            #[cfg(target_arch = "wasm32")]
            (Target::Browser, Some(queue)) => {
                let json = serde_json::to_string(queue).map_err(|e| e.to_string())?;
                crate::web_storage::set(crate::web_storage::QUEUE_KEY, &json)
            }
            #[cfg(target_arch = "wasm32")]
            (Target::Browser, None) => {
                crate::web_storage::remove(crate::web_storage::QUEUE_KEY);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::test_support::track;
    use std::collections::HashMap;

    fn library(ids: &[i64]) -> HashMap<std::path::PathBuf, Arc<Track>> {
        ids.iter()
            .map(|&id| {
                let t = track(id);
                (t.path.clone(), Arc::new(t))
            })
            .collect()
    }

    fn lookup(
        lib: &HashMap<std::path::PathBuf, Arc<Track>>,
    ) -> impl FnMut(&str, &Path) -> Option<Arc<Track>> + '_ {
        |provider, path| {
            lib.get(path)
                .filter(|t| &*t.provider_id == provider)
                .cloned()
        }
    }

    fn parts(tracks: Vec<Track>, order: Vec<usize>, index: usize, shuffled: bool) -> QueueParts {
        let kinds = (0..tracks.len())
            .map(|i| {
                if i == 1 {
                    QueueOrigin::PlayNext
                } else {
                    QueueOrigin::Context
                }
            })
            .collect();
        QueueParts {
            tracks: tracks.into_iter().map(Arc::new).collect(),
            kinds,
            order,
            index,
            shuffled,
            context_label: Some("album".into()),
        }
    }

    fn titles(parts: &QueueParts) -> Vec<&str> {
        parts
            .order
            .iter()
            .map(|&i| parts.tracks[i].title.as_str())
            .collect()
    }

    fn podcast_episode() -> Track {
        let mut t = track(0);
        t.id = -1;
        t.provider_id = Arc::from("podcast");
        t.path = std::path::PathBuf::new();
        t.title = "episode".into();
        t.source_uri = "https://feed.example.com/ep1.mp3".into();
        t
    }

    #[test]
    fn a_shuffled_queue_round_trips_through_json() {
        let mut tracks = vec![track(1), track(2), track(3), track(4)];
        tracks.push(podcast_episode());
        let original = parts(tracks, vec![3, 0, 4, 2, 1], 2, true);
        let saved = SavedQueue::capture(&original, Duration::from_millis(61_500)).unwrap();
        let json = serde_json::to_string(&saved).unwrap();
        let loaded: SavedQueue = serde_json::from_str(&json).unwrap();

        let lib = library(&[1, 2, 3, 4]);
        let (restored, position) = loaded.restore(lookup(&lib)).unwrap();

        assert_eq!(position, Duration::from_millis(61_500));
        assert_eq!(restored.index, 2);
        assert!(restored.shuffled);
        assert_eq!(restored.order, [3, 0, 4, 2, 1]);
        assert_eq!(restored.kinds, original.kinds);
        assert_eq!(restored.context_label.as_deref(), Some("album"));
        assert_eq!(titles(&restored), titles(&original));
        // The whole-saved episode keeps its source.
        assert_eq!(
            restored.tracks[4].source_uri,
            "https://feed.example.com/ep1.mp3"
        );
        assert_eq!(&*restored.tracks[4].provider_id, "podcast");
    }

    #[test]
    fn library_tracks_are_saved_by_identity_only() {
        let original = parts(vec![track(1), track(2)], vec![0, 1], 0, false);
        let saved = SavedQueue::capture(&original, Duration::ZERO).unwrap();
        let json = serde_json::to_string(&saved).unwrap();
        assert!(!json.contains("title 1"), "{json}");

        // The library's current metadata wins over whatever was saved.
        let mut renamed = track(1);
        renamed.title = "renamed".into();
        let mut lib = library(&[2]);
        lib.insert(renamed.path.clone(), Arc::new(renamed));
        let (restored, _) = saved.restore(lookup(&lib)).unwrap();
        assert_eq!(titles(&restored), ["renamed", "title 2"]);
    }

    #[test]
    fn missing_tracks_are_dropped_and_the_order_kept() {
        let original = parts(
            vec![track(1), track(2), track(3), track(4)],
            vec![2, 0, 3, 1],
            2,
            true,
        );
        let saved = SavedQueue::capture(&original, Duration::from_secs(30)).unwrap();
        // Track 1 is gone from the library; the current one (4) is still there.
        let lib = library(&[2, 3, 4]);
        let (restored, position) = saved.restore(lookup(&lib)).unwrap();

        assert_eq!(titles(&restored), ["title 3", "title 4", "title 2"]);
        assert_eq!(restored.tracks.len(), 3);
        assert_eq!(
            restored.tracks[restored.order[restored.index]].title,
            "title 4"
        );
        assert_eq!(position, Duration::from_secs(30));
    }

    #[test]
    fn a_missing_current_track_hands_over_to_the_next_from_its_start() {
        let original = parts(vec![track(1), track(2), track(3)], vec![0, 1, 2], 1, false);
        let saved = SavedQueue::capture(&original, Duration::from_secs(90)).unwrap();
        let lib = library(&[1, 3]);
        let (restored, position) = saved.restore(lookup(&lib)).unwrap();
        assert_eq!(
            restored.tracks[restored.order[restored.index]].title,
            "title 3"
        );
        assert_eq!(position, Duration::ZERO);

        // The last entry gone: fall back to the one before it.
        let saved = SavedQueue::capture(
            &parts(vec![track(1), track(2)], vec![0, 1], 1, false),
            Duration::from_secs(5),
        )
        .unwrap();
        let lib = library(&[1]);
        let (restored, position) = saved.restore(lookup(&lib)).unwrap();
        assert_eq!(
            restored.tracks[restored.order[restored.index]].title,
            "title 1"
        );
        assert_eq!(position, Duration::ZERO);
    }

    #[test]
    fn nothing_left_restores_nothing() {
        let original = parts(vec![track(1), track(2)], vec![1, 0], 0, true);
        let saved = SavedQueue::capture(&original, Duration::ZERO).unwrap();
        assert!(saved.restore(lookup(&library(&[]))).is_none());
    }

    #[test]
    fn a_file_outside_the_library_is_dropped_once_it_is_gone() {
        let mut opened = track(0);
        opened.path = std::path::PathBuf::from("/definitely/not/here.flac");
        let original = parts(vec![opened, track(2)], vec![0, 1], 0, false);
        let saved = SavedQueue::capture(&original, Duration::ZERO).unwrap();
        let (restored, _) = saved.restore(lookup(&library(&[2]))).unwrap();
        assert_eq!(titles(&restored), ["title 2"]);
    }

    #[test]
    fn live_streams_and_mpd_entries_are_never_saved() {
        let mut radio = track(0);
        radio.provider_id = Arc::from("radio");
        let mut mpd = track(0);
        mpd.provider_id = Arc::from("mpd-home");
        let original = parts(vec![radio.clone(), track(2), mpd], vec![0, 1, 2], 0, false);
        let saved = SavedQueue::capture(&original, Duration::from_secs(10)).unwrap();
        // The current entry was a station: what is left starts from the top.
        let (restored, position) = saved.restore(lookup(&library(&[2]))).unwrap();
        assert_eq!(titles(&restored), ["title 2"]);
        assert_eq!(position, Duration::ZERO);

        let only_radio = parts(vec![radio], vec![0], 0, false);
        assert!(SavedQueue::capture(&only_radio, Duration::ZERO).is_none());
    }

    #[test]
    fn a_position_at_the_end_of_the_track_restarts_it() {
        let original = parts(vec![track(1)], vec![0], 0, false);
        let saved = SavedQueue::capture(&original, Duration::from_secs(200)).unwrap();
        let (_, position) = saved.restore(lookup(&library(&[1]))).unwrap();
        assert_eq!(position, Duration::ZERO);
    }

    #[test]
    fn a_file_of_another_version_or_with_broken_indices_is_not_restored() {
        let original = parts(vec![track(1), track(2)], vec![0, 1], 0, false);
        let saved = SavedQueue::capture(&original, Duration::ZERO).unwrap();
        let lib = library(&[1, 2]);

        let mut other_version = saved.clone();
        other_version.version = VERSION + 1;
        assert!(other_version.restore(lookup(&lib)).is_none());

        let mut bad_order = saved.clone();
        bad_order.order = vec![0, 7];
        assert!(bad_order.restore(lookup(&lib)).is_none());

        let mut bad_index = saved;
        bad_index.index = 9;
        assert!(bad_index.restore(lookup(&lib)).is_none());
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aulos-saved-queue-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_store_saves_loads_and_clears() {
        let path = scratch("store").join("queue.json");
        let store = QueueStore::at(path.clone());
        assert!(store.load().is_none());

        let original = parts(vec![track(1), track(2)], vec![0, 1], 1, false);
        let saved = SavedQueue::capture(&original, Duration::from_secs(3)).unwrap();
        store.write(store.ticket(), Some(&saved)).unwrap();
        let (restored, position) = store
            .load()
            .unwrap()
            .restore(lookup(&library(&[1, 2])))
            .unwrap();
        assert_eq!(restored.index, 1);
        assert_eq!(position, Duration::from_secs(3));

        store.write(store.ticket(), None).unwrap();
        assert!(!path.exists());
        assert!(store.load().is_none());
        // Clearing what is not there is fine.
        store.write(store.ticket(), None).unwrap();
    }

    #[test]
    fn a_write_decided_earlier_never_overwrites_a_later_one() {
        let path = scratch("order").join("queue.json");
        let store = QueueStore::at(path.clone());
        let stale = store.ticket();
        let newer = store.ticket();
        let one =
            SavedQueue::capture(&parts(vec![track(1)], vec![0], 0, false), Duration::ZERO).unwrap();
        let two =
            SavedQueue::capture(&parts(vec![track(2)], vec![0], 0, false), Duration::ZERO).unwrap();

        store.write(newer, Some(&two)).unwrap();
        // The slower, older write lands afterwards and must be ignored.
        store.write(stale, Some(&one)).unwrap();
        let (restored, _) = store
            .load()
            .unwrap()
            .restore(lookup(&library(&[1, 2])))
            .unwrap();
        assert_eq!(titles(&restored), ["title 2"]);
        // ... also a stale clear.
        store.write(stale, None).unwrap();
        assert!(store.load().is_some());
    }

    #[test]
    fn an_unreadable_file_is_ignored() {
        let path = scratch("garbage").join("queue.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(QueueStore::at(path).load().is_none());
    }
}
