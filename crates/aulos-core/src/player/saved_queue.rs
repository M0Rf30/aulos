// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The play queue kept between runs ("Remember queue on exit").
//!
//! A [`SavedQueue`] is a [`QueueParts`] reduced to what survives a restart:
//! tracks of any library provider (the local library, any Subsonic server)
//! are saved by identity only (the provider and the path or song id; the
//! library hands back the current metadata), so a queue mixing sources keeps
//! every entry separate across providers and releases. Tracks that live
//! outside a library (podcast episodes, files opened from a file manager, ad
//! hoc URLs) are saved whole. Radio stations, MPD and Soulseek entries are
//! never saved: live streams and a server's own queue have nothing to come
//! back to.
//!
//! [`QueueStore`] is where it lives: JSON in the data directory, or
//! `localStorage` in the browser. The queue itself (`queue.json`) is
//! rewritten only when the queue changes; how far into the current track
//! playback was goes to a small file beside it (`queue.position.json`), so
//! the periodic and pause/seek saves do not rewrite and flush a long queue.
//! The position belongs to one write of the queue (a [`SavedPosition`]
//! names it by id) and is ignored when it belongs to another.
//!
//! Files stay readable across versions: fields this build does not know are
//! skipped and ones it does not find take their defaults. A file written by
//! a newer layout ([`VERSION`]) is neither restored nor overwritten.

use super::queue::{QueueOrigin, QueueParts};
use crate::library::Track;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Bumped when the saved layout changes incompatibly (adding a field with a
/// default is not one); a file of another version is not restored, and a
/// newer one is not overwritten.
const VERSION: u32 = 1;

/// The queue file's name in the data directory.
#[cfg(not(target_arch = "wasm32"))]
const FILE_NAME: &str = "queue.json";

/// The position file's name, beside the queue file.
#[cfg(not(target_arch = "wasm32"))]
const POSITION_EXTENSION: &str = "position.json";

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
    /// `is_server_library` tells whether a provider id is a server whose
    /// library the track is found in again (a Subsonic source).
    fn of(track: &Track, is_server_library: &impl Fn(&str) -> bool) -> Option<Self> {
        let provider = &*track.provider_id;
        let in_library = match provider {
            "local" => track.id > 0,
            p if is_server_library(p) => true,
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
#[serde(default)]
pub struct SavedQueue {
    version: u32,
    /// Names this write of the queue, so the [`SavedPosition`] saved for it
    /// is not mistaken for the one of another.
    id: u64,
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
    /// How far into the current track playback was when the queue was
    /// written (the [`SavedPosition`] of the same `id` is newer).
    position_ms: u64,
}

impl Default for SavedQueue {
    fn default() -> Self {
        Self {
            version: VERSION,
            id: 0,
            tracks: Vec::new(),
            kinds: Vec::new(),
            order: Vec::new(),
            index: 0,
            shuffled: false,
            context_label: None,
            position_ms: 0,
        }
    }
}

/// How far into the current track playback was, saved on its own (see the
/// module docs).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPosition {
    /// The [`SavedQueue`] this position belongs to.
    queue_id: u64,
    position_ms: u64,
    /// The play-order position of the current track in that queue, when it
    /// moved since the queue was written (a track change saves this instead
    /// of the whole queue). Older files lack it: the queue's own then holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<usize>,
}

impl SavedPosition {
    /// `position` in the queue written under `queue_id`.
    pub fn new(queue_id: u64, position: Duration) -> Self {
        Self {
            queue_id,
            position_ms: millis(position),
            index: None,
        }
    }

    /// The current track is the entry at play-order position `index` of the
    /// saved queue.
    #[must_use]
    pub fn at_index(mut self, index: usize) -> Self {
        self.index = Some(index);
        self
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// A queue with some entries dropped (see [`compact`]).
struct Compacted<T> {
    entries: Vec<(T, QueueOrigin)>,
    order: Vec<usize>,
    index: usize,
    /// For each play-order position of the queue that was compacted: where
    /// that entry ended up in `order` (`None`: it was dropped).
    play_index_of: Vec<Option<usize>>,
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
    let mut play_index_of = Vec::with_capacity(order.len());
    let mut new_current = None;
    let mut kept_before_current = 0;
    for (pos, &canonical) in order.iter().enumerate() {
        let new = *new_index_of.get(canonical)?;
        play_index_of.push(new.map(|_| new_order.len()));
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
        play_index_of,
        current_kept,
    })
}

impl SavedQueue {
    /// What to save of `parts` with playback `position` in the current track;
    /// `None` when nothing in the queue is worth keeping.
    /// `is_server_library` tells whether a provider id is a server whose
    /// library its tracks are found in again (a Subsonic source).
    ///
    /// Also returns, for every play-order position of `parts`, the position
    /// of that entry in the saved queue (`None`: not saved), so a later move
    /// to another track can be saved as an index alone ([`SavedPosition`]).
    pub fn capture(
        parts: &QueueParts,
        position: Duration,
        is_server_library: impl Fn(&str) -> bool,
    ) -> Option<(Self, Vec<Option<usize>>)> {
        let entries = parts
            .tracks
            .iter()
            .zip(&parts.kinds)
            .map(|(track, &kind)| {
                SavedTrack::of(track, &is_server_library).map(|saved| (saved, kind))
            })
            .collect();
        let compacted = compact(entries, &parts.order, parts.index)?;
        let (tracks, kinds) = compacted.entries.into_iter().unzip();
        let queue = Self {
            version: VERSION,
            id: 0,
            tracks,
            kinds,
            order: compacted.order,
            index: compacted.index,
            shuffled: parts.shuffled,
            context_label: parts.context_label.clone(),
            position_ms: if compacted.current_kept {
                millis(position)
            } else {
                0
            },
        };
        Some((queue, compacted.play_index_of))
    }

    /// Names this write of the queue (see [`SavedPosition`]).
    #[must_use]
    pub fn with_id(mut self, id: u64) -> Self {
        self.id = id;
        self
    }

    /// The id the queue was written under.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// How many entries it holds.
    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }
    /// The `(provider, path)` identity of every library entry, used to
    /// resolve tracks from other providers' cached libraries before
    /// [`Self::restore`].
    pub fn library_entries(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.tracks.iter().filter_map(|track| match track {
            SavedTrack::Library { provider, path } => Some((provider.as_str(), Path::new(path))),
            SavedTrack::Detached { .. } => None,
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
    /// `queue.json` and its position file beside it.
    #[cfg(not(target_arch = "wasm32"))]
    File(PathBuf),
    #[cfg(target_arch = "wasm32")]
    Browser,
}

/// The two things that are stored.
#[derive(Debug, Clone, Copy)]
enum Slot {
    Queue,
    Position,
}

impl Target {
    /// What is stored in `slot`; `None` when there is nothing.
    fn read(&self, slot: Slot) -> Result<Option<Vec<u8>>, String> {
        match self {
            Self::Nowhere => Ok(None),
            #[cfg(not(target_arch = "wasm32"))]
            Self::File(base) => {
                let path = slot_path(base, slot);
                match std::fs::read(&path) {
                    Ok(bytes) => Ok(Some(bytes)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                    Err(e) => Err(format!("could not read {}: {e}", path.display())),
                }
            }
            #[cfg(target_arch = "wasm32")]
            Self::Browser => Ok(crate::web_storage::get(browser_key(slot)).map(String::into_bytes)),
        }
    }

    fn store(&self, slot: Slot, json: &str) -> Result<(), String> {
        match self {
            Self::Nowhere => Ok(()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::File(base) => {
                tagcore::fsutil::atomic_write(&slot_path(base, slot), json.as_bytes(), true)
                    .map_err(|e| e.to_string())
            }
            #[cfg(target_arch = "wasm32")]
            Self::Browser => crate::web_storage::set(browser_key(slot), json),
        }
    }

    fn remove(&self, slot: Slot) -> Result<(), String> {
        match self {
            Self::Nowhere => Ok(()),
            #[cfg(not(target_arch = "wasm32"))]
            Self::File(base) => match std::fs::remove_file(slot_path(base, slot)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
            #[cfg(target_arch = "wasm32")]
            Self::Browser => {
                crate::web_storage::remove(browser_key(slot));
                Ok(())
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn slot_path(base: &Path, slot: Slot) -> PathBuf {
    match slot {
        Slot::Queue => base.to_owned(),
        Slot::Position => base.with_extension(POSITION_EXTENSION),
    }
}

#[cfg(target_arch = "wasm32")]
fn browser_key(slot: Slot) -> &'static str {
    match slot {
        Slot::Queue => crate::web_storage::QUEUE_KEY,
        Slot::Position => crate::web_storage::QUEUE_POSITION_KEY,
    }
}

/// Just the version of a saved queue, readable whatever else its layout
/// holds.
#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    version: u32,
}

#[derive(Debug, Default)]
struct Writes {
    /// The last ticket handed out, for the queue and for the position.
    queue_issued: AtomicU64,
    position_issued: AtomicU64,
    state: Mutex<WriteState>,
}

#[derive(Debug, Default)]
struct WriteState {
    /// The newest ticket that was written; older ones are stale.
    queue_applied: u64,
    position_applied: u64,
    /// Whether the stored queue is of a newer layout than this build
    /// knows (`None`: not looked yet). Such a file is left alone.
    newer: Option<bool>,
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

    /// The saved queue, with the newest saved position in it; `None` when
    /// there is none, it cannot be read or it is of another layout version.
    pub fn load(&self) -> Option<SavedQueue> {
        let bytes = match self.target.read(Slot::Queue) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!("Could not read the saved queue: {e}");
                return None;
            }
        };
        let mut saved: SavedQueue = match serde_json::from_slice(&bytes) {
            Ok(saved) => saved,
            Err(e) => {
                tracing::warn!("Ignoring an unreadable saved queue: {e}");
                return None;
            }
        };
        if saved.version != VERSION {
            tracing::warn!(
                "Ignoring a saved queue of version {} (this build reads {VERSION})",
                saved.version
            );
            return None;
        }
        if let Ok(Some(bytes)) = self.target.read(Slot::Position)
            && let Ok(position) = serde_json::from_slice::<SavedPosition>(&bytes)
            && position.queue_id == saved.id
        {
            match position.index {
                Some(index) if index < saved.order.len() => {
                    saved.index = index;
                    saved.position_ms = position.position_ms;
                }
                // A position of a track the queue no longer has.
                Some(_) => {}
                None => saved.position_ms = position.position_ms,
            }
        }
        Some(saved)
    }

    /// Whether the store keeps anything at all.
    pub fn is_somewhere(&self) -> bool {
        !matches!(self.target, Target::Nowhere)
    }

    /// A ticket for the next [`Self::write`]. Take it when the write is
    /// decided, not when it runs: of two writes in flight, the one decided
    /// later wins, whichever finishes first.
    pub fn ticket(&self) -> u64 {
        self.writes.queue_issued.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// A ticket for the next [`Self::write_position`]; ordered apart from
    /// the queue's.
    pub fn position_ticket(&self) -> u64 {
        self.writes.position_issued.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn state(&self) -> std::sync::MutexGuard<'_, WriteState> {
        self.writes
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether the stored queue is of a newer layout, which is then never
    /// overwritten. Looked at once and logged once.
    fn is_newer(&self, state: &mut WriteState) -> bool {
        *state.newer.get_or_insert_with(|| {
            let newer = matches!(
                self.target.read(Slot::Queue),
                Ok(Some(bytes))
                    if serde_json::from_slice::<Header>(&bytes).is_ok_and(|h| h.version > VERSION)
            );
            if newer {
                tracing::warn!(
                    "The saved queue was written by a newer Aulos; leaving it alone and not saving this one"
                );
            }
            newer
        })
    }

    /// Replaces the saved queue with `queue`, or removes it (and its
    /// position) for `None`. Skipped when a newer ticket was already
    /// written, and when the stored queue is of a newer layout.
    ///
    /// # Errors
    /// A message when the data cannot be stored.
    pub fn write(&self, ticket: u64, queue: Option<&SavedQueue>) -> Result<(), String> {
        let mut state = self.state();
        if ticket < state.queue_applied {
            return Ok(());
        }
        state.queue_applied = ticket;
        if self.is_newer(&mut state) {
            return Ok(());
        }
        self.apply(queue)
    }

    /// Removes the saved queue whatever its layout: the user turned the
    /// feature off.
    ///
    /// # Errors
    /// A message when the data cannot be removed.
    pub fn remove(&self) -> Result<(), String> {
        let ticket = self.ticket();
        let mut state = self.state();
        state.queue_applied = state.queue_applied.max(ticket);
        state.newer = None;
        self.apply(None)
    }

    fn apply(&self, queue: Option<&SavedQueue>) -> Result<(), String> {
        match queue {
            Some(queue) => {
                let json = serde_json::to_string(queue).map_err(|e| e.to_string())?;
                self.target.store(Slot::Queue, &json)
            }
            None => {
                self.target.remove(Slot::Position)?;
                self.target.remove(Slot::Queue)
            }
        }
    }

    /// Replaces the saved position. Skipped when a newer position ticket
    /// was already written, and when the stored queue is of a newer layout.
    ///
    /// # Errors
    /// A message when the data cannot be stored.
    pub fn write_position(&self, ticket: u64, position: &SavedPosition) -> Result<(), String> {
        let mut state = self.state();
        if ticket < state.position_applied {
            return Ok(());
        }
        state.position_applied = ticket;
        if self.is_newer(&mut state) {
            return Ok(());
        }
        let json = serde_json::to_string(position).map_err(|e| e.to_string())?;
        self.target.store(Slot::Position, &json)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::session::test_support::track;
    use std::collections::HashMap;

    /// Capture with "sub" as the one Subsonic source.
    fn capture(parts: &QueueParts, position: Duration) -> Option<SavedQueue> {
        SavedQueue::capture(parts, position, |id| id == "sub").map(|(queue, _)| queue)
    }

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
        let saved = capture(&original, Duration::from_millis(61_500)).unwrap();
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
        let saved = capture(&original, Duration::ZERO).unwrap();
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
        let saved = capture(&original, Duration::from_secs(30)).unwrap();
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
        let saved = capture(&original, Duration::from_secs(90)).unwrap();
        let lib = library(&[1, 3]);
        let (restored, position) = saved.restore(lookup(&lib)).unwrap();
        assert_eq!(
            restored.tracks[restored.order[restored.index]].title,
            "title 3"
        );
        assert_eq!(position, Duration::ZERO);

        // The last entry gone: fall back to the one before it.
        let saved = capture(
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
        let saved = capture(&original, Duration::ZERO).unwrap();
        assert!(saved.restore(lookup(&library(&[]))).is_none());
    }

    #[test]
    fn a_file_outside_the_library_is_dropped_once_it_is_gone() {
        let mut opened = track(0);
        opened.path = std::path::PathBuf::from("/definitely/not/here.flac");
        let original = parts(vec![opened, track(2)], vec![0, 1], 0, false);
        let saved = capture(&original, Duration::ZERO).unwrap();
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
        let saved = capture(&original, Duration::from_secs(10)).unwrap();
        // The current entry was a station: what is left starts from the top.
        let (restored, position) = saved.restore(lookup(&library(&[2]))).unwrap();
        assert_eq!(titles(&restored), ["title 2"]);
        assert_eq!(position, Duration::ZERO);

        let only_radio = parts(vec![radio], vec![0], 0, false);
        assert!(capture(&only_radio, Duration::ZERO).is_none());
    }

    #[test]
    fn a_position_at_the_end_of_the_track_restarts_it() {
        let original = parts(vec![track(1)], vec![0], 0, false);
        let saved = capture(&original, Duration::from_secs(200)).unwrap();
        let (_, position) = saved.restore(lookup(&library(&[1]))).unwrap();
        assert_eq!(position, Duration::ZERO);
    }

    #[test]
    fn a_file_of_another_version_or_with_broken_indices_is_not_restored() {
        let original = parts(vec![track(1), track(2)], vec![0, 1], 0, false);
        let saved = capture(&original, Duration::ZERO).unwrap();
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
        let saved = capture(&original, Duration::from_secs(3)).unwrap();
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
        let one = capture(&parts(vec![track(1)], vec![0], 0, false), Duration::ZERO).unwrap();
        let two = capture(&parts(vec![track(2)], vec![0], 0, false), Duration::ZERO).unwrap();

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
    #[test]
    fn a_server_library_is_recognized_by_what_the_session_says_not_by_name() {
        let mut named_like_one = track(1);
        named_like_one.provider_id = Arc::from("subsonic-gone");
        let mut server = track(2);
        server.provider_id = Arc::from("sub");
        server.path = "song-2".into();
        server.id = 0;
        let original = parts(vec![named_like_one, server], vec![0, 1], 1, false);
        let saved = capture(&original, Duration::ZERO).unwrap();
        // The unknown provider's track is not saved; the server's is, by
        // identity.
        let json = serde_json::to_string(&saved).unwrap();
        assert!(json.contains("\"provider\":\"sub\""), "{json}");
        assert!(!json.contains("subsonic-gone"), "{json}");
        assert_eq!(saved.track_count(), 1);
    }

    #[test]
    fn a_file_with_unknown_or_missing_fields_still_reads() {
        let saved: SavedQueue =
            serde_json::from_str(r#"{"version":1,"added_by_a_newer_build":[1,2]}"#).unwrap();
        assert_eq!(saved.version, VERSION);
        assert_eq!(saved.track_count(), 0);
        assert!(saved.restore(lookup(&library(&[1]))).is_none());
    }

    #[test]
    fn the_position_file_updates_the_position_without_touching_the_queue_file() {
        let path = scratch("position").join("queue.json");
        let store = QueueStore::at(path.clone());
        let original = parts(vec![track(1), track(2)], vec![0, 1], 0, false);
        let saved = capture(&original, Duration::from_secs(3))
            .unwrap()
            .with_id(7);
        store.write(store.ticket(), Some(&saved)).unwrap();
        // Marks the queue file: a rewrite would drop the trailing newline.
        let mut marked = std::fs::read(&path).unwrap();
        marked.push(b'\n');
        std::fs::write(&path, &marked).unwrap();

        let ticket = store.position_ticket();
        store
            .write_position(ticket, &SavedPosition::new(7, Duration::from_secs(90)))
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), marked);
        let (_, position) = store
            .load()
            .unwrap()
            .restore(lookup(&library(&[1, 2])))
            .unwrap();
        assert_eq!(position, Duration::from_secs(90));

        // A position of another write of the queue does not apply ...
        store
            .write_position(
                store.position_ticket(),
                &SavedPosition::new(8, Duration::from_secs(150)),
            )
            .unwrap();
        let (_, position) = store
            .load()
            .unwrap()
            .restore(lookup(&library(&[1, 2])))
            .unwrap();
        assert_eq!(position, Duration::from_secs(3));

        // ... nor does an older one replace a newer one.
        let stale = store.position_ticket();
        let newer = store.position_ticket();
        let at = |s| SavedPosition::new(7, Duration::from_secs(s));
        store.write_position(newer, &at(120)).unwrap();
        store.write_position(stale, &at(5)).unwrap();
        let (_, position) = store
            .load()
            .unwrap()
            .restore(lookup(&library(&[1, 2])))
            .unwrap();
        assert_eq!(position, Duration::from_secs(120));

        // Removing the queue takes the position with it.
        store.write(store.ticket(), None).unwrap();
        assert!(!path.exists());
        assert!(!path.with_extension(POSITION_EXTENSION).exists());
    }

    #[test]
    fn the_position_file_moves_the_current_track_without_rewriting_the_queue() {
        let path = scratch("index").join("queue.json");
        let store = QueueStore::at(path.clone());
        let original = parts(vec![track(1), track(2), track(3)], vec![0, 1, 2], 0, false);
        let saved = capture(&original, Duration::from_secs(3))
            .unwrap()
            .with_id(7);
        store.write(store.ticket(), Some(&saved)).unwrap();
        let restored = |store: &QueueStore| {
            let (parts, position) = store
                .load()
                .unwrap()
                .restore(lookup(&library(&[1, 2, 3])))
                .unwrap();
            (parts.index, position)
        };

        let at = |index| SavedPosition::new(7, Duration::from_secs(40)).at_index(index);
        store
            .write_position(store.position_ticket(), &at(2))
            .unwrap();
        assert_eq!(restored(&store), (2, Duration::from_secs(40)));

        // An index the queue does not have is ignored, with its position.
        store
            .write_position(store.position_ticket(), &at(9))
            .unwrap();
        assert_eq!(restored(&store), (0, Duration::from_secs(3)));

        // A position file of an older build (no index) leaves the queue's.
        let old = br#"{"queue_id":7,"position_ms":50000}"#;
        std::fs::write(path.with_extension(POSITION_EXTENSION), old).unwrap();
        assert_eq!(restored(&store), (0, Duration::from_secs(50)));
    }

    #[test]
    fn capture_maps_play_positions_to_saved_ones() {
        let mut gone = track(2);
        gone.provider_id = Arc::from("subsonic-gone");
        let original = parts(vec![track(1), gone, track(3)], vec![2, 1, 0], 0, false);
        let (queue, map) =
            SavedQueue::capture(&original, Duration::ZERO, |id| id == "sub").unwrap();
        assert_eq!(queue.track_count(), 2);
        assert_eq!(map, [Some(0), None, Some(1)]);
    }

    #[test]
    fn a_queue_of_a_newer_layout_is_neither_restored_nor_overwritten() {
        let path = scratch("newer").join("queue.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let future = br#"{"version":99,"tracks":"in a new shape"}"#;
        std::fs::write(&path, future).unwrap();
        let store = QueueStore::at(path.clone());
        assert!(store.load().is_none());

        let saved = capture(&parts(vec![track(1)], vec![0], 0, false), Duration::ZERO).unwrap();
        store.write(store.ticket(), Some(&saved)).unwrap();
        store.write(store.ticket(), None).unwrap();
        store
            .write_position(
                store.position_ticket(),
                &SavedPosition::new(0, Duration::from_secs(1)),
            )
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), future);
        assert!(!path.with_extension(POSITION_EXTENSION).exists());

        // Turning the feature off is the user's call and does remove it.
        store.remove().unwrap();
        assert!(!path.exists());
    }
}
