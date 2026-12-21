// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! "Remember queue on exit": keeps the play queue, the current track and the
//! position in it between runs (see [`crate::player::saved_queue`]) and puts
//! them back, paused, once the library of the next launch has loaded. A
//! queue mixing local and Subsonic sources (several servers included) loads
//! each provider's cached library rows off-thread and restores every entry,
//! rather than depending on which source became active first.
//!
//! The queue is written when its entries change (an edit, the shuffle
//! toggle); the position alone — with the current track's index — when the
//! track changes, when playback pauses or stops, after a seek and every
//! [`POSITION_SAVE_INTERVAL`] while music plays: the user actions of the
//! session ask for a save as they go, and the playback tick covers the time
//! in between. The two go to different files, so a track change or a
//! position update never rewrites the queue (which can hold tens of
//! thousands of entries).
//!
//! The saved file is protected until this launch replaces it: while the
//! player's queue is empty and nothing was ever put in it, an empty queue
//! (a restore that found nothing, an MPD source, a switch of source, a
//! library that has not loaded) is not written over it. Once the queue has
//! had entries, removing the last one is the user's doing and does delete the
//! file. Nothing is kept while an MPD source is in charge (the server holds
//! its own queue).

use super::Session;
use super::playback::{PlaybackEvent, PlaybackUpdate};
use crate::library::{LibraryDb, Track};
use crate::player::PlaybackState as PlayerState;
use crate::player::saved_queue::{QueueStore, SavedPosition, SavedQueue};
use crate::provider::ProviderType;
use crate::task::Effect;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use web_time::{Instant, SystemTime, UNIX_EPOCH};

/// Cached library tracks of every provider named by a saved queue entry,
/// keyed by provider and then path; loaded off-thread when the saved queue
/// spans more than the active provider.
pub(super) type RestoreSnapshot = HashMap<String, HashMap<PathBuf, Arc<Track>>>;

/// While music plays, the position is saved this often, so a crash or a
/// killed process loses little.
const POSITION_SAVE_INTERVAL: Duration = Duration::from_secs(30);

/// What the store holds of the live queue.
#[derive(Clone)]
struct Saved {
    /// The player's queue revision it was saved at.
    revision: u64,
    /// The play-order position of the current track saved last.
    index: usize,
    /// For every play-order position of the queue as it was saved: where that
    /// entry is in the stored queue (`None`: not stored). A move to another
    /// track is saved as this index alone.
    saved_index_of: Arc<[Option<usize>]>,
    /// The position saved last.
    position: Duration,
    /// The id the queue was written under; `None` when nothing in the queue
    /// is worth keeping, so nothing is stored.
    queue_id: Option<u64>,
}

/// One write to the store, decided on the session's thread and run
/// anywhere.
enum Write {
    Queue {
        ticket: u64,
        queue: Option<SavedQueue>,
    },
    Position {
        ticket: u64,
        position: SavedPosition,
    },
}

impl Write {
    fn run(self, store: &QueueStore) -> Result<(), String> {
        match self {
            Self::Queue { ticket, queue } => store.write(ticket, queue.as_ref()),
            Self::Position { ticket, position } => store.write_position(ticket, &position),
        }
    }
}

/// The bookkeeping of the saved queue.
pub struct QueueMemory {
    store: QueueStore,
    /// The launch has not looked at the saved queue to restore it yet.
    restore_pending: bool,
    /// Cached tracks of the providers named by the saved queue, loaded when
    /// it mixes sources so every entry resolves against its own provider.
    restore_snapshot: Option<Arc<RestoreSnapshot>>,
    /// The cached-track lookup is running off-thread.
    restore_loading: bool,
    /// The shared library database the lookup reads cached remote tracks
    /// from.
    catalog_path: PathBuf,
    /// The stored queue may be one of an earlier run that this launch has not
    /// replaced: an empty queue is not written over it.
    protected: bool,
    /// What the store holds of the live queue (`None`: unknown, so the next
    /// save writes the whole queue).
    saved: Option<Saved>,
    saved_at: Option<Instant>,
}

impl QueueMemory {
    pub(super) fn new(store: QueueStore) -> Self {
        Self::with_db(store, crate::paths::library_db_path())
    }

    fn with_db(store: QueueStore, catalog_path: PathBuf) -> Self {
        Self {
            store,
            restore_pending: true,
            restore_snapshot: None,
            restore_loading: false,
            catalog_path,
            protected: true,
            saved: None,
            saved_at: None,
        }
    }

    /// Whether the cached tracks of the saved queue's other providers are
    /// still loading off-thread.
    pub(super) fn restore_loading(&self) -> bool {
        self.restore_loading
    }

    /// The player was replaced by a new one (another source): its queue is
    /// empty and not the one that was saved, so the stored queue is kept
    /// until the user queues something.
    pub(super) fn player_replaced(&mut self) {
        self.protected = true;
        self.saved = None;
    }
}

/// Names a write of the queue: unique enough between runs and writes.
fn fresh_queue_id() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
}

impl Session {
    /// Whether the queue is kept right now: the setting is on and the source
    /// in charge is not an MPD server.
    fn remembers_queue(&self) -> bool {
        self.config.config.remember_queue
            && self
                .providers
                .registry
                .active()
                .is_none_or(|p| p.provider_type() != ProviderType::Mpd)
    }

    /// Turns "Remember queue on exit" on or off and saves it. Off removes
    /// the saved queue; on saves the current one with the next change.
    pub fn set_remember_queue(&mut self, on: bool) {
        self.config.config.remember_queue = on;
        self.config.save();
        let memory = &mut self.playback.queue_memory;
        // Whatever was saved is the user's to keep or drop from here on.
        memory.restore_pending = false;
        memory.restore_snapshot = None;
        memory.restore_loading = false;
        memory.protected = false;
        memory.saved = None;
        if !on && let Err(e) = memory.store.remove() {
            tracing::warn!("Could not remove the saved queue: {e}");
        }
    }

    /// Once the library of the launch is loaded: puts the saved queue back
    /// (see the module docs), the track current and paused at its saved
    /// position. A queue mixing sources resolves every library entry against
    /// its own provider's cached rows (off-thread) before restoring, so it
    /// is not tied to whichever source is active first. Does nothing a second
    /// time, when the setting is off, when the user already started
    /// something, or with nothing left to restore; in those cases the saved
    /// file stays as it is.
    pub(super) fn restore_queue_on_launch(&mut self) -> PlaybackUpdate {
        if !self.playback.queue_memory.restore_pending {
            return PlaybackUpdate::none();
        }
        if !self.remembers_queue() {
            // A source that keeps no saved queue: neither restore nor drop it.
            self.playback.queue_memory.restore_pending = false;
            return PlaybackUpdate::none();
        }
        let Some(player) = &self.playback.player else {
            return PlaybackUpdate::none();
        };
        if !player.queue_is_empty() || player.state() != PlayerState::Stopped {
            // The user got going before the saved queue came back.
            self.playback.queue_memory.restore_pending = false;
            return PlaybackUpdate::none();
        }
        let Some(saved) = self.playback.queue_memory.store.load() else {
            self.playback.queue_memory.restore_pending = false;
            return PlaybackUpdate::none();
        };
        let active = self.providers.registry.active_id().to_owned();
        let active_id = active.as_str();
        // The visible library can still belong to the previous provider
        // while a provider switch stages the next one; only use it for
        // `active_id` when it actually holds that provider's tracks.
        let active_library = !self.library.tracks.is_empty()
            && self
                .library
                .tracks
                .iter()
                .all(|track| track.provider_id.as_ref() == active_id);
        let snapshot_ready = self.playback.queue_memory.restore_snapshot.is_some();
        let needs_other_providers = saved
            .library_entries()
            .any(|(provider, _)| provider != active_id);
        if needs_other_providers && !snapshot_ready {
            if self.playback.queue_memory.restore_loading {
                return PlaybackUpdate::none();
            }
            self.playback.queue_memory.restore_loading = true;
            let wanted: Vec<(String, PathBuf)> = saved
                .library_entries()
                .map(|(provider, path)| (provider.to_owned(), path.to_path_buf()))
                .collect();
            let db_path = self.playback.queue_memory.catalog_path.clone();
            return PlaybackUpdate::effect(Effect::blocking(
                move || load_restore_snapshot(&db_path, &wanted),
                PlaybackEvent::QueueRestoreSnapshot,
            ));
        }
        let has_active_entries = saved
            .library_entries()
            .any(|(provider, _)| provider == active_id);
        if has_active_entries && !active_library && !snapshot_ready {
            // The active provider's library has not arrived yet.
            return PlaybackUpdate::none();
        }
        self.playback.queue_memory.restore_pending = false;
        self.playback.queue_memory.restore_loading = false;
        let memory = &mut self.playback.queue_memory;
        let Some(player) = &mut self.playback.player else {
            return PlaybackUpdate::none();
        };
        let by_path: HashMap<&Path, &Arc<Track>> = self
            .library
            .tracks
            .iter()
            .map(|t| (t.path.as_path(), t))
            .collect();
        let snapshot = memory.restore_snapshot.clone();
        let queue_id = saved.id();
        let saved_count = saved.track_count();
        let restored = saved.restore(|provider, path| {
            if provider == active_id && active_library {
                by_path.get(path).map(|&t| Arc::clone(t))
            } else {
                snapshot
                    .as_ref()
                    .and_then(|tracks| tracks.get(provider))
                    .and_then(|by_path| by_path.get(path))
                    .cloned()
            }
        });
        let Some((parts, position)) = restored else {
            return PlaybackUpdate::none();
        };
        let complete = parts.tracks.len() == saved_count;
        let Some(track) = player.restore_queue(parts, position) else {
            return PlaybackUpdate::none();
        };
        // The user's queue is back: what is stored is this queue's from now
        // on. When tracks were dropped it stays unknown, so the next save
        // writes the queue as it is (and not the position of a different
        // current track beside the longer stored queue).
        memory.protected = false;
        memory.saved = complete.then(|| Saved {
            revision: player.queue_revision(),
            index: player.queue_index(),
            // Nothing was dropped: play positions are the saved ones.
            saved_index_of: (0..saved_count).map(Some).collect(),
            position,
            queue_id: Some(queue_id),
        });

        self.playback.begin_track(track);
        self.playback.position = position;
        self.playback.reset_for_new_track();
        // No track notification: nothing started.
        let mut update = PlaybackUpdate::effect(self.publish_mpris());
        update.track_changed = true;
        update
    }

    /// Decides what to write now, if anything: the whole queue when it
    /// changed since the last save, else only the position when playback
    /// paused or stopped, `after_seek`, or [`POSITION_SAVE_INTERVAL`] passed
    /// while it plays. `None` when the store is up to date.
    fn plan_queue_write(&mut self, after_seek: bool) -> Option<(QueueStore, Write)> {
        if !self.remembers_queue() {
            return None;
        }
        let player = self.playback.player.as_ref()?;
        let memory = &mut self.playback.queue_memory;
        if memory.protected {
            if player.queue_is_empty() {
                return None;
            }
            // The user got going before (or instead of) the saved queue
            // coming back.
            memory.protected = false;
        }
        let revision = player.queue_revision();
        let position = self.playback.position;
        let store = memory.store.clone();
        let index = player.queue_index();
        let mut write = None;
        if let Some(saved) = memory
            .saved
            .as_mut()
            .filter(|saved| saved.revision == revision)
        {
            // The entries are as stored: the track and the position can have
            // moved.
            let queue_id = saved.queue_id?;
            let moved = index != saved.index;
            let playing = player.state() == PlayerState::Playing;
            let due = moved
                || (position != saved.position
                    && (!playing
                        || after_seek
                        || memory
                            .saved_at
                            .is_none_or(|t| t.elapsed() >= POSITION_SAVE_INTERVAL)));
            if !due {
                return None;
            }
            match saved.saved_index_of.get(index).copied().flatten() {
                Some(saved_index) => {
                    saved.index = index;
                    saved.position = position;
                    write = Some(Write::Position {
                        ticket: store.position_ticket(),
                        position: SavedPosition::new(queue_id, position).at_index(saved_index),
                    });
                }
                // The current track is not in the stored queue (it cannot be
                // saved): its position means nothing, and a move onto it
                // needs the queue rewritten around it.
                None if !moved => return None,
                None => {}
            }
        }
        let write = match write {
            Some(write) => write,
            None => {
                let registry = &self.providers.registry;
                let captured = SavedQueue::capture(&player.queue_parts(), position, |id| {
                    registry
                        .get(id)
                        .is_some_and(|p| p.provider_type() == ProviderType::Subsonic)
                })
                .map(|(queue, saved_index_of)| (queue.with_id(fresh_queue_id()), saved_index_of));
                let (queue, saved_index_of) = match captured {
                    Some((queue, map)) => (Some(queue), map),
                    None => (None, Vec::new()),
                };
                memory.saved = Some(Saved {
                    revision,
                    index,
                    saved_index_of: saved_index_of.into(),
                    position,
                    queue_id: queue.as_ref().map(SavedQueue::id),
                });
                Write::Queue {
                    ticket: store.ticket(),
                    queue,
                }
            }
        };
        memory.saved_at = Some(Instant::now());
        Some((store, write))
    }

    /// Saves what changed since the last save, in the background. Called
    /// after every user action that can change the queue, the playback state
    /// or the position, and on every playback tick; mostly does nothing.
    pub(super) fn save_queue_if_due(&mut self) -> Effect<PlaybackEvent> {
        self.queue_save_effect(false)
    }

    /// Like [`Self::save_queue_if_due`] after the position was moved on
    /// purpose, which is saved even while music plays.
    pub(super) fn save_queue_after_seek(&mut self) -> Effect<PlaybackEvent> {
        self.queue_save_effect(true)
    }

    fn queue_save_effect(&mut self, after_seek: bool) -> Effect<PlaybackEvent> {
        match self.plan_queue_write(after_seek) {
            Some((store, write)) => {
                Effect::blocking(move || write.run(&store), PlaybackEvent::QueueSaved)
            }
            None => Effect::none(),
        }
    }

    /// Writes what is due now, before the process ends (nothing is left to
    /// run a background write).
    pub fn save_queue_now(&mut self) {
        if let Some((store, write)) = self.plan_queue_write(true)
            && let Err(e) = write.run(&store)
        {
            tracing::warn!("Could not save the queue: {e}");
        }
    }

    /// Applies the cached tracks of the other providers named by the saved
    /// queue and retries the launch restore.
    pub(super) fn finish_queue_restore_snapshot(
        &mut self,
        result: Result<RestoreSnapshot, String>,
    ) -> PlaybackUpdate {
        if !self.playback.queue_memory.restore_pending {
            self.playback.queue_memory.restore_loading = false;
            return PlaybackUpdate::none();
        }
        match result {
            Ok(snapshot) => {
                self.playback.queue_memory.restore_loading = false;
                self.playback.queue_memory.restore_snapshot = Some(Arc::new(snapshot));
                let mut update = self.restore_queue_on_launch();
                update.merge(self.autoplay_on_launch());
                update
            }
            Err(e) => {
                tracing::warn!("Could not load the saved queue's cached tracks: {e}");
                self.playback.queue_memory.restore_loading = false;
                self.playback.queue_memory.restore_pending = false;
                self.autoplay_on_launch()
            }
        }
    }
}

/// Loads the cached library rows of every `(provider, path)` the saved queue
/// names, without depending on which provider is active.
fn load_restore_snapshot(
    db_path: &Path,
    wanted: &[(String, PathBuf)],
) -> Result<RestoreSnapshot, String> {
    let mut wanted_by_provider: HashMap<&str, HashSet<String>> = HashMap::new();
    for (provider, path) in wanted {
        wanted_by_provider
            .entry(provider.as_str())
            .or_default()
            .insert(path.to_string_lossy().into_owned());
    }
    let db = LibraryDb::open(db_path)?;
    let mut snapshot = RestoreSnapshot::new();
    for (provider, paths) in wanted_by_provider {
        let paths: Vec<String> = paths.into_iter().collect();
        let tracks = db.tracks_by_paths(provider, &paths)?;
        if tracks.is_empty() {
            continue;
        }
        let by_path = snapshot.entry(provider.to_owned()).or_default();
        for track in tracks {
            by_path.insert(track.path.clone(), Arc::new(track));
        }
    }
    Ok(snapshot)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::test_support::{session_with_two_sources, track};
    use super::*;
    use crate::player::Player;
    use crate::player::queue::{PlayQueue, QueueParts};
    use futures::StreamExt;

    fn scratch_store(name: &str) -> (QueueStore, std::path::PathBuf) {
        let path = std::env::temp_dir()
            .join(format!("aulos-queue-memory-{name}-{}", std::process::id()))
            .join("queue.json");
        let _ = std::fs::remove_file(&path);
        (QueueStore::at(path.clone()), path)
    }

    fn saved_queue(ids: &[i64], index: usize, position: Duration) -> SavedQueue {
        let mut queue = PlayQueue::new();
        queue.set(ids.iter().map(|&i| track(i)).collect(), index);
        let parts: QueueParts = queue.parts();
        SavedQueue::capture(&parts, position, |_| false).unwrap().0
    }

    /// A session with a player (the engine opens no device until it plays), the
    /// library `ids` loaded and `store` as its saved queue.
    fn session_with(store: QueueStore, ids: &[i64]) -> Session {
        let (mut session, _) = session_with_two_sources();
        session.playback.player = Some(Player::new(None).unwrap());
        session.playback.queue_memory = QueueMemory::new(store);
        session.library.tracks = ids.iter().map(|&i| Arc::new(track(i))).collect();
        session
    }

    /// Runs what an action asked for, as the UI would. The test is not
    /// async: the player owns a runtime, which cannot be dropped inside one.
    fn collect(update: PlaybackUpdate) -> Vec<PlaybackEvent> {
        let Some(mut events) = update.effect.into_stream() else {
            return Vec::new();
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut out = Vec::new();
                while let Some(event) = events.next().await {
                    out.push(event);
                }
                out
            })
    }

    fn run(update: PlaybackUpdate) {
        drop(collect(update));
    }

    /// Runs an update's effects and feeds their playback events back to the
    /// session, as the UI would.
    fn run_and_apply(session: &mut Session, update: PlaybackUpdate) {
        for event in collect(update) {
            let follow_up = session.apply_playback_event(event);
            run(follow_up);
        }
    }

    fn remote_track(provider: &str, song_id: &str, title: &str) -> Track {
        let mut t = track(0);
        t.provider_id = provider.into();
        t.path = PathBuf::from(song_id);
        t.title = title.into();
        t.source_uri = format!("subsonic://{provider}/{song_id}");
        t.suffix = "flac".into();
        t
    }

    fn saved_mixed(tracks: Vec<Track>, index: usize, position: Duration) -> SavedQueue {
        let mut queue = PlayQueue::new();
        queue.set(tracks, index);
        SavedQueue::capture(&queue.parts(), position, |provider| {
            provider.starts_with("subsonic") || provider == "sub"
        })
        .unwrap()
        .0
    }

    /// A scratch library database with `tracks` cached under their provider.
    fn snapshot_db(name: &str, tracks: &[Track]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aulos-queue-memory-db-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.db");
        let db = crate::library::LibraryDb::open(&path).unwrap();
        for track in tracks {
            if &*track.provider_id == "local" {
                db.upsert_track(track, 1).unwrap();
            }
        }
        let remote: Vec<Track> = tracks
            .iter()
            .filter(|t| &*t.provider_id != "local")
            .cloned()
            .collect();
        if !remote.is_empty() {
            db.upsert_remote_tracks(&remote).unwrap();
        }
        path
    }

    fn session_with_db(
        name: &str,
        saved: &SavedQueue,
        db_path: std::path::PathBuf,
        local_ids: &[i64],
    ) -> (Session, QueueStore, std::path::PathBuf) {
        let (store, path) = scratch_store(name);
        store.write(store.ticket(), Some(saved)).unwrap();
        let mut session = session_with(store.clone(), local_ids);
        session.playback.queue_memory = QueueMemory::with_db(store.clone(), db_path);
        (session, store, path)
    }

    /// The titles of the stored queue in play order, its shuffle flag and
    /// position.
    fn stored(store: &QueueStore, ids: &[i64]) -> Option<(Vec<String>, bool, Duration)> {
        let (parts, position) = store.load()?.restore(|_, path| {
            ids.iter()
                .map(|&i| track(i))
                .find(|t| t.path == path)
                .map(Arc::new)
        })?;
        let titles = parts
            .order
            .iter()
            .map(|&i| parts.tracks[i].title.clone())
            .collect();
        Some((titles, parts.shuffled, position))
    }

    /// The title of the current track of the stored queue.
    fn stored_current(store: &QueueStore, ids: &[i64]) -> Option<String> {
        let (parts, _) = store.load()?.restore(|_, path| {
            ids.iter()
                .map(|&i| track(i))
                .find(|t| t.path == path)
                .map(Arc::new)
        })?;
        Some(parts.tracks[parts.order[parts.index]].title.clone())
    }

    /// A session whose queue holds `ids` (stopped), saved with `position`.
    fn session_with_saved_queue(
        name: &str,
        ids: &[i64],
        position: Duration,
    ) -> (Session, QueueStore, std::path::PathBuf) {
        let (store, path) = scratch_store(name);
        let mut session = session_with(store.clone(), ids);
        session
            .playback
            .player
            .as_mut()
            .unwrap()
            .queue_append(ids.iter().map(|&i| track(i)).collect())
            .ok();
        session.playback.position = position;
        run(PlaybackUpdate::effect(session.save_queue_if_due()));
        assert!(path.exists(), "the queue was saved");
        (session, store, path)
    }

    /// Marks the queue file so that a rewrite shows (the marker is whitespace
    /// JSON ignores).
    fn mark(path: &std::path::Path) -> Vec<u8> {
        let mut bytes = std::fs::read(path).unwrap();
        bytes.push(b'\n');
        std::fs::write(path, &bytes).unwrap();
        bytes
    }

    #[test]
    fn queue_edits_while_stopped_are_saved() {
        let (mut session, store, _) = session_with_saved_queue("edits", &[1, 2, 3], Duration::ZERO);
        assert_eq!(
            stored(&store, &[1, 2, 3]).unwrap().0,
            ["title 1", "title 2", "title 3"]
        );

        run(session.queue_move(2, 1));
        assert_eq!(
            stored(&store, &[1, 2, 3]).unwrap().0,
            ["title 1", "title 3", "title 2"]
        );

        let removed = session.queue_remove(1);
        run(removed);
        assert_eq!(
            stored(&store, &[1, 2, 3]).unwrap().0,
            ["title 1", "title 2"]
        );
    }

    #[test]
    fn the_shuffle_toggle_is_saved() {
        let (mut session, store, _) =
            session_with_saved_queue("shuffle", &[1, 2, 3], Duration::ZERO);
        assert!(!stored(&store, &[1, 2, 3]).unwrap().1);
        run(session.toggle_shuffle());
        assert!(stored(&store, &[1, 2, 3]).unwrap().1);
    }

    #[test]
    fn stopping_saves_the_position_and_not_the_queue_again() {
        let (mut session, store, path) =
            session_with_saved_queue("stop", &[1, 2], Duration::from_secs(42));
        assert_eq!(stored(&store, &[1, 2]).unwrap().2, Duration::from_secs(42));
        let marked = mark(&path);

        run(session.stop());

        assert_eq!(stored(&store, &[1, 2]).unwrap().2, Duration::ZERO);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            marked,
            "queue file rewritten"
        );
    }

    #[test]
    fn seeking_a_restored_queue_saves_the_position() {
        let (store, path) = scratch_store("seek");
        store
            .write(
                store.ticket(),
                Some(&saved_queue(&[1, 2], 0, Duration::from_secs(10))),
            )
            .unwrap();
        let mut session = session_with(store.clone(), &[1, 2]);
        assert!(session.restore_queue_on_launch().track_changed);
        assert!(session.playback.is_parked());
        let marked = mark(&path);

        run(session.seek_to(Duration::from_secs(80)));

        assert_eq!(stored(&store, &[1, 2]).unwrap().2, Duration::from_secs(80));
        assert_eq!(
            std::fs::read(&path).unwrap(),
            marked,
            "queue file rewritten"
        );
        // Nothing moved since: nothing to write.
        assert!(session.save_queue_if_due().is_none());
    }

    #[test]
    fn emptying_the_queue_removes_the_saved_one() {
        let (mut session, _, path) = session_with_saved_queue("empty", &[1], Duration::ZERO);
        run(session.queue_remove(0));
        assert!(session.playback.player.as_ref().unwrap().queue_is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn a_new_player_does_not_wipe_the_saved_queue() {
        let (mut session, _, path) = session_with_saved_queue("recreate", &[1, 2], Duration::ZERO);
        // A switch of source: the player (and its queue) is replaced.
        session.recreate_player();
        assert!(session.save_queue_if_due().is_none());
        session.save_queue_now();
        assert!(path.exists());
    }

    #[test]
    fn the_saved_queue_comes_back_paused_at_its_position() {
        let (store, _) = scratch_store("restore");
        let saved = saved_queue(&[1, 2, 3, 4], 2, Duration::from_secs(42));
        let ticket = store.ticket();
        store.write(ticket, Some(&saved)).unwrap();
        // Track 2 left the library; the saved current track (3) is still there.
        let mut session = session_with(store, &[1, 3, 4]);

        let update = session.restore_queue_on_launch();

        assert!(update.track_changed);
        let player = session.playback.player.as_ref().unwrap();
        assert_eq!(player.state(), PlayerState::Stopped);
        assert!(player.is_parked());
        assert_eq!(player.queue().len(), 3);
        assert_eq!(player.queue_index(), 1);
        assert_eq!(
            session.playback.current_track.as_ref().unwrap().title,
            "title 3"
        );
        assert_eq!(session.playback.position, Duration::from_secs(42));
        assert_eq!(player.position(), Duration::from_secs(42));
        assert!(!session.playback.is_playing());
        // Only the first look counts.
        assert!(!session.restore_queue_on_launch().track_changed);
    }

    #[test]
    fn tracks_of_another_source_without_a_library_cache_are_not_restored() {
        let saved = saved_queue(&[1], 0, Duration::ZERO);
        let db_path = snapshot_db("empty-source-cache", &[]);
        let (mut session, store, path) = session_with_db("source", &saved, db_path, &[1]);
        // The library on screen belongs to the Subsonic source now, and
        // its cache has no copy of the saved local track.
        assert!(session.providers.registry.set_active("sub"));
        let update = session.restore_queue_on_launch();
        assert!(!update.track_changed);
        assert!(session.playback.queue_memory.restore_pending);
        run_and_apply(&mut session, update);
        assert!(session.playback.player.as_ref().unwrap().queue_is_empty());
        assert!(!session.playback.queue_memory.restore_pending);
        assert!(path.exists(), "the unresolvable saved queue is kept");
        assert!(stored(&store, &[1]).is_some());
    }

    #[test]
    fn a_mixed_queue_restores_every_source_from_its_own_provider_cache() {
        let local = track(1);
        let saved = saved_mixed(
            vec![
                local.clone(),
                remote_track("subsonic-0", "42", "old A"),
                remote_track("subsonic-1", "42", "old B"),
            ],
            1,
            Duration::from_secs(42),
        );
        let db_path = snapshot_db(
            "mixed",
            &[
                local,
                remote_track("subsonic-0", "42", "fresh A"),
                remote_track("subsonic-1", "42", "fresh B"),
            ],
        );
        let (mut session, _, _) = session_with_db("mixed", &saved, db_path, &[1]);

        let update = session.restore_queue_on_launch();
        assert!(!update.track_changed);
        assert!(
            session.playback.queue_memory.restore_pending,
            "the restore waits for the other providers' cached tracks"
        );
        run_and_apply(&mut session, update);

        let player = session.playback.player.as_ref().unwrap();
        assert_eq!(player.state(), PlayerState::Stopped);
        assert!(player.is_parked());
        let queue = player.queue();
        let titles: Vec<&str> = queue.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["title 1", "fresh A", "fresh B"]);
        // Both servers have the same song id, kept apart by provider.
        assert_eq!(&*queue[1].provider_id, "subsonic-0");
        assert_eq!(&*queue[2].provider_id, "subsonic-1");
        assert_eq!(player.queue_index(), 1);
        assert_eq!(
            session.playback.current_track.as_ref().unwrap().title,
            "fresh A"
        );
        assert_eq!(session.playback.position, Duration::from_secs(42));
        assert_eq!(player.position(), Duration::from_secs(42));
        assert!(!session.playback.queue_memory.restore_pending);
    }

    #[test]
    fn a_subsonic_queue_restores_when_the_launch_starts_on_the_local_library() {
        let saved_track = remote_track("subsonic-0", "song-1", "cached song");
        let saved = saved_mixed(vec![saved_track.clone()], 0, Duration::from_secs(12));
        let db_path = snapshot_db("keyring", &[saved_track]);
        // The local library loaded first while the keyring-backed Subsonic
        // provider was still being registered.
        let (mut session, _, _) = session_with_db("keyring", &saved, db_path, &[1]);
        assert_eq!(session.providers.registry.active_id(), "local");

        let update = session.restore_queue_on_launch();
        assert!(!update.track_changed);
        assert!(session.playback.queue_memory.restore_pending);
        run_and_apply(&mut session, update);

        let player = session.playback.player.as_ref().unwrap();
        let queue = player.queue();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].title, "cached song");
        assert_eq!(&*queue[0].provider_id, "subsonic-0");
        assert_eq!(player.queue_index(), 0);
        assert_eq!(
            session.playback.current_track.as_ref().unwrap().title,
            "cached song"
        );
        assert_eq!(session.playback.position, Duration::from_secs(12));
        assert!(!session.playback.queue_memory.restore_pending);
    }

    #[test]
    fn a_provider_switch_before_the_snapshot_does_not_use_the_previous_library() {
        let saved_track = remote_track("sub", "7", "old remote");
        let saved = saved_mixed(vec![saved_track.clone()], 0, Duration::from_secs(9));
        let db_path = snapshot_db("stale-library", &[remote_track("sub", "7", "fresh remote")]);
        let (mut session, _, _) = session_with_db("stale-library", &saved, db_path, &[1]);

        // The keyring password arrives while the local library is still on
        // screen: the Subsonic provider becomes active before its own
        // tracks replace the staged local ones.
        let update = session.restore_queue_on_launch();
        assert!(session.providers.registry.set_active("sub"));
        run_and_apply(&mut session, update);

        let player = session.playback.player.as_ref().unwrap();
        let queue = player.queue();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].title, "fresh remote");
        assert_eq!(&*queue[0].provider_id, "sub");
        assert_eq!(session.playback.position, Duration::from_secs(9));
        assert!(!session.playback.queue_memory.restore_pending);
    }

    #[test]
    fn restore_waits_when_the_active_library_is_still_another_providers() {
        let saved = saved_mixed(
            vec![remote_track("sub", "7", "remote")],
            0,
            Duration::from_secs(3),
        );
        let db_path = snapshot_db("wait-stale", &[]);
        let (mut session, _, _) = session_with_db("wait-stale", &saved, db_path, &[1]);
        assert!(session.providers.registry.set_active("sub"));

        let update = session.restore_queue_on_launch();
        assert!(!update.track_changed);
        assert!(session.playback.queue_memory.restore_pending);
        assert!(session.playback.player.as_ref().unwrap().queue_is_empty());

        // Once the active provider's library arrives, the queue restores.
        session.library.tracks = vec![Arc::new(remote_track("sub", "7", "remote"))];
        assert!(session.restore_queue_on_launch().track_changed);
        assert_eq!(
            session.playback.player.as_ref().unwrap().queue()[0].title,
            "remote"
        );
    }

    #[test]
    fn autoplay_waits_for_the_mixed_queue_snapshot_and_then_resumes_it() {
        let saved_track = remote_track("subsonic-0", "song-1", "cached song");
        let saved = saved_mixed(vec![saved_track.clone()], 0, Duration::from_secs(12));
        let db_path = snapshot_db("autoplay", &[saved_track]);
        let (mut session, _, _) = session_with_db("autoplay", &saved, db_path, &[1]);
        session.playback.autoplay_pending = true;

        let restore = session.restore_queue_on_launch();
        drop(session.autoplay_on_launch());
        assert!(
            session.playback.autoplay_pending,
            "autoplay waits while the cached tracks load"
        );
        run_and_apply(&mut session, restore);
        assert!(!session.playback.autoplay_pending);
        let player = session.playback.player.as_ref().unwrap();
        assert!(!player.queue_is_empty(), "the restored queue was resumed");
        assert_eq!(player.queue()[0].title, "cached song");
    }

    #[test]
    fn a_removed_providers_saved_tracks_are_dropped_but_other_sources_restore() {
        let saved = saved_mixed(
            vec![
                track(1),
                remote_track("subsonic-gone", "7", "gone"),
                remote_track("subsonic-0", "42", "fresh"),
            ],
            2,
            Duration::from_secs(5),
        );
        let db_path = snapshot_db(
            "removed",
            &[track(1), remote_track("subsonic-0", "42", "fresh")],
        );
        let (mut session, _, path) = session_with_db("removed", &saved, db_path, &[1]);

        let update = session.restore_queue_on_launch();
        run_and_apply(&mut session, update);

        let player = session.playback.player.as_ref().unwrap();
        let queue = player.queue();
        let titles: Vec<&str> = queue.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["title 1", "fresh"]);
        assert_eq!(player.queue_index(), 1);
        assert_eq!(session.playback.position, Duration::from_secs(5));
        assert!(!session.playback.queue_memory.restore_pending);
        assert!(
            path.exists(),
            "the saved file stays until the queue changes"
        );
    }

    #[test]
    fn nothing_is_restored_before_the_library_has_tracks() {
        let (store, _) = scratch_store("wait");
        store
            .write(store.ticket(), Some(&saved_queue(&[1], 0, Duration::ZERO)))
            .unwrap();
        let mut session = session_with(store, &[]);
        assert!(!session.restore_queue_on_launch().track_changed);
        session.library.tracks = vec![Arc::new(track(1))];
        assert!(session.restore_queue_on_launch().track_changed);
    }

    #[test]
    fn a_queue_the_user_already_started_is_left_alone() {
        let (store, path) = scratch_store("busy");
        store
            .write(
                store.ticket(),
                Some(&saved_queue(&[1, 2], 0, Duration::ZERO)),
            )
            .unwrap();
        let mut session = session_with(store, &[1, 2, 3]);
        session
            .playback
            .player
            .as_mut()
            .unwrap()
            .queue_append(vec![track(3)])
            .ok();
        assert!(!session.restore_queue_on_launch().track_changed);
        assert_eq!(session.playback.player.as_ref().unwrap().queue().len(), 1);
        assert!(path.exists());
    }

    #[test]
    fn nothing_is_restored_or_saved_when_the_setting_is_off() {
        let (store, path) = scratch_store("off");
        store
            .write(store.ticket(), Some(&saved_queue(&[1], 0, Duration::ZERO)))
            .unwrap();
        let mut session = session_with(store, &[1]);
        session.config.config.remember_queue = false;
        assert!(!session.restore_queue_on_launch().track_changed);
        assert!(session.save_queue_if_due().is_none());
        session.save_queue_now();
        assert!(
            path.exists(),
            "turning the setting off elsewhere keeps the file"
        );

        // Turning it off in the settings drops what was saved.
        session.set_remember_queue(false);
        assert!(!path.exists());
    }

    #[test]
    fn a_launch_that_restored_nothing_does_not_wipe_the_saved_queue() {
        let (store, path) = scratch_store("keep");
        store
            .write(store.ticket(), Some(&saved_queue(&[1], 0, Duration::ZERO)))
            .unwrap();
        // The library is not loaded; the queue is empty.
        let mut session = session_with(store, &[]);
        assert!(session.save_queue_if_due().is_none());
        session.save_queue_now();
        assert!(path.exists());
    }

    #[test]
    fn a_restore_that_resolved_nothing_keeps_the_file_until_the_user_queues_something() {
        let (store, path) = scratch_store("unresolved");
        store
            .write(store.ticket(), Some(&saved_queue(&[9], 0, Duration::ZERO)))
            .unwrap();
        // The library loaded, but the saved track is not in it.
        let mut session = session_with(store.clone(), &[1]);
        assert!(!session.restore_queue_on_launch().track_changed);
        assert!(!session.playback.queue_memory.restore_pending);

        assert!(session.save_queue_if_due().is_none());
        session.save_queue_now();
        assert!(path.exists(), "an empty queue replaced the saved one");

        // The user queues something: that is the queue to keep now.
        session
            .playback
            .player
            .as_mut()
            .unwrap()
            .queue_append(vec![track(1)])
            .ok();
        session.save_queue_now();
        assert_eq!(stored(&store, &[1]).unwrap().0, ["title 1"]);
    }

    #[test]
    fn a_changed_queue_is_saved_and_an_unchanged_one_is_not() {
        let (store, path) = scratch_store("save");
        let mut session = session_with(store.clone(), &[1, 2]);
        session.playback.queue_memory.restore_pending = false;
        session
            .playback
            .player
            .as_mut()
            .unwrap()
            .queue_append(vec![track(1), track(2)])
            .ok();

        let write = session.save_queue_if_due();
        assert!(!write.is_none());
        run(PlaybackUpdate::effect(write));
        assert_eq!(stored(&store, &[1, 2]).unwrap().0.len(), 2);
        assert!(path.exists());
        // Nothing moved, nothing is playing: no second write.
        assert!(session.save_queue_if_due().is_none());
        let marked = mark(&path);
        session.save_queue_now();
        assert_eq!(std::fs::read(&path).unwrap(), marked);
    }

    #[test]
    fn a_track_change_saves_the_index_and_not_the_queue_again() {
        let (mut session, store, path) =
            session_with_saved_queue("index", &[1, 2, 3], Duration::ZERO);
        assert_eq!(stored_current(&store, &[1, 2, 3]).unwrap(), "title 1");
        let marked = mark(&path);

        // The engine has no device here, so the jump fails after moving.
        let _ = session.playback.player.as_mut().unwrap().jump_to(2);
        run(PlaybackUpdate::effect(session.save_queue_if_due()));

        assert_eq!(stored_current(&store, &[1, 2, 3]).unwrap(), "title 3");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            marked,
            "queue file rewritten"
        );
        // Nothing moved since: nothing is written.
        assert!(session.save_queue_if_due().is_none());
    }

    #[test]
    fn a_big_queue_is_written_once_however_often_the_track_changes() {
        let ids: Vec<i64> = (1..=2000).collect();
        let (mut session, store, path) = session_with_saved_queue("big", &ids, Duration::ZERO);
        let marked = mark(&path);
        for to in [5, 900, 1999, 0] {
            let _ = session.playback.player.as_mut().unwrap().jump_to(to);
            run(PlaybackUpdate::effect(session.save_queue_if_due()));
            assert_eq!(
                stored_current(&store, &ids).unwrap(),
                format!("title {}", to + 1)
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), marked);
    }
}
