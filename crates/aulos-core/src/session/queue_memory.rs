// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! "Remember queue on exit": keeps the play queue, the current track and the
//! position in it between runs (see [`crate::player::saved_queue`]) and puts
//! them back, paused, once the library of the next launch has loaded.
//!
//! Nothing is kept while an MPD source is in charge (the server holds its own
//! queue), and a launch that restored nothing leaves the saved file alone
//! until the user starts something else.

use super::Session;
use super::playback::{PlaybackEvent, PlaybackUpdate};
use crate::library::Track;
use crate::player::PlaybackState as PlayerState;
use crate::player::saved_queue::{QueueStore, SavedQueue};
use crate::provider::ProviderType;
use crate::task::Effect;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

/// While music plays, the position is saved this often, so a crash or a
/// killed process loses little.
const POSITION_SAVE_INTERVAL: Duration = Duration::from_secs(30);

/// The bookkeeping of the saved queue.
pub struct QueueMemory {
    store: QueueStore,
    /// The launch has not looked at the saved queue yet; until it does, an
    /// empty queue is not written over it.
    restore_pending: bool,
    /// The queue's change counter at the last save (`None`: save at the
    /// next chance).
    saved_revision: Option<u64>,
    /// Whether music was playing at the last look, to catch a pause.
    was_playing: bool,
    saved_at: Option<Instant>,
}

impl QueueMemory {
    pub(super) fn new(store: QueueStore) -> Self {
        Self {
            store,
            restore_pending: true,
            saved_revision: None,
            was_playing: false,
            saved_at: None,
        }
    }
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
    /// the saved queue; on saves the current one at the next tick.
    pub fn set_remember_queue(&mut self, on: bool) {
        self.config.config.remember_queue = on;
        self.config.save();
        let memory = &mut self.playback.queue_memory;
        // Whatever was saved is the user's to keep or drop from here on.
        memory.restore_pending = false;
        memory.saved_revision = None;
        if !on {
            let ticket = memory.store.ticket();
            if let Err(e) = memory.store.write(ticket, None) {
                tracing::warn!("Could not remove the saved queue: {e}");
            }
        }
    }

    /// Once the library of the launch is loaded: puts the saved queue back
    /// (see the module docs), the track current and paused at its saved
    /// position. Does nothing a second time, when the setting is off, when
    /// the user already started something, or with nothing left to restore.
    pub(super) fn restore_queue_on_launch(&mut self) -> PlaybackUpdate {
        if !self.playback.queue_memory.restore_pending {
            return PlaybackUpdate::none();
        }
        if !self.remembers_queue() {
            // A source that keeps no saved queue: neither restore nor drop it.
            self.playback.queue_memory.restore_pending = false;
            return PlaybackUpdate::none();
        }
        // A library that has not arrived (yet) has nothing to find tracks in.
        if self.library.tracks.is_empty() {
            return PlaybackUpdate::none();
        }
        let memory = &mut self.playback.queue_memory;
        memory.restore_pending = false;
        let Some(player) = &mut self.playback.player else {
            return PlaybackUpdate::none();
        };
        if !player.queue_is_empty() || player.state() != PlayerState::Stopped {
            return PlaybackUpdate::none();
        }
        let Some(saved) = memory.store.load() else {
            return PlaybackUpdate::none();
        };

        let active = self.providers.registry.active_id();
        let by_path: HashMap<&Path, &Arc<Track>> = self
            .library
            .tracks
            .iter()
            .map(|t| (t.path.as_path(), t))
            .collect();
        let restored = saved.restore(|provider, path| {
            if provider == active {
                by_path.get(path).map(|&t| Arc::clone(t))
            } else {
                None
            }
        });
        let Some((parts, position)) = restored else {
            return PlaybackUpdate::none();
        };
        let Some(track) = player.restore_queue(parts, position) else {
            return PlaybackUpdate::none();
        };
        memory.saved_revision = Some(player.queue_revision());

        self.playback.begin_track(track);
        self.playback.position = position;
        self.playback.reset_for_new_track();
        // No track notification: nothing started.
        let mut update = PlaybackUpdate::effect(self.publish_mpris());
        update.track_changed = true;
        update
    }

    /// Saves the queue when it changed since the last save, when playback
    /// just paused or stopped, and every [`POSITION_SAVE_INTERVAL`] while it
    /// plays. Called on every playback tick; mostly does nothing.
    pub(super) fn save_queue_if_due(&mut self) -> Effect<PlaybackEvent> {
        if !self.remembers_queue() {
            return Effect::none();
        }
        let Some(player) = &self.playback.player else {
            return Effect::none();
        };
        let memory = &mut self.playback.queue_memory;
        if memory.restore_pending {
            if player.queue_is_empty() {
                return Effect::none();
            }
            // The user got going before the saved queue came back.
            memory.restore_pending = false;
        }
        let revision = player.queue_revision();
        let playing = player.state() == PlayerState::Playing;
        let paused = memory.was_playing && !playing;
        memory.was_playing = playing;
        let periodic = playing
            && memory
                .saved_at
                .is_none_or(|t| t.elapsed() >= POSITION_SAVE_INTERVAL);
        if memory.saved_revision == Some(revision) && !paused && !periodic {
            return Effect::none();
        }
        memory.saved_revision = Some(revision);
        memory.saved_at = Some(Instant::now());

        let parts = player.queue_parts();
        let position = self.playback.position;
        let store = memory.store.clone();
        let ticket = store.ticket();
        Effect::blocking(
            move || store.write(ticket, SavedQueue::capture(&parts, position).as_ref()),
            PlaybackEvent::QueueSaved,
        )
    }

    /// Writes the queue now, before the process ends (nothing is left to run
    /// a background write).
    pub fn save_queue_now(&mut self) {
        if !self.remembers_queue() {
            return;
        }
        let Some(player) = &self.playback.player else {
            return;
        };
        let memory = &self.playback.queue_memory;
        // The saved queue never came back and nothing replaced it.
        if memory.restore_pending && player.queue_is_empty() {
            return;
        }
        let saved = SavedQueue::capture(&player.queue_parts(), self.playback.position);
        let ticket = memory.store.ticket();
        if let Err(e) = memory.store.write(ticket, saved.as_ref()) {
            tracing::warn!("Could not save the queue: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{session_with_two_sources, track};
    use super::*;
    use crate::player::Player;
    use crate::player::queue::{PlayQueue, QueueParts};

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
        SavedQueue::capture(&parts, position).unwrap()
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
    fn tracks_of_another_source_are_not_restored() {
        let (store, _) = scratch_store("source");
        store
            .write(store.ticket(), Some(&saved_queue(&[1], 0, Duration::ZERO)))
            .unwrap();
        let mut session = session_with(store, &[1]);
        // The library on screen belongs to the Subsonic source now.
        assert!(session.providers.registry.set_active("sub"));
        assert!(!session.restore_queue_on_launch().track_changed);
        assert!(session.playback.player.as_ref().unwrap().queue_is_empty());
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

        assert!(!session.save_queue_if_due().is_none());
        // Nothing moved, nothing is playing: no second write.
        assert!(session.save_queue_if_due().is_none());

        session.save_queue_now();
        let saved = store.load().unwrap();
        let (parts, _) = saved
            .restore(|_, p| {
                session
                    .library
                    .tracks
                    .iter()
                    .find(|t| t.path == p)
                    .map(Arc::clone)
            })
            .unwrap();
        assert_eq!(parts.tracks.len(), 2);
        assert!(path.exists());
    }
}
