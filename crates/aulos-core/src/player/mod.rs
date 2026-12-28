// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Audio playback engine with pluggable backend support.

pub mod backend;
pub mod engine;
pub mod eq_presets;
pub mod eq_source;
pub mod equalizer;
pub mod extras;
pub(crate) mod gain;
#[cfg(not(target_arch = "wasm32"))]
mod hls;
#[cfg(not(target_arch = "wasm32"))]
mod icy_reader;
#[cfg(not(target_arch = "wasm32"))]
pub mod intro;
#[cfg(not(target_arch = "wasm32"))]
mod range_fetch;
// The browser's output is its own file behind the same module name.
#[cfg_attr(target_arch = "wasm32", path = "web_backend.rs")]
pub mod local_backend;
pub mod mpd_backend;
pub mod parametric;
pub mod party;
pub mod pcm;
#[cfg(all(feature = "visualizer", target_os = "linux"))]
pub mod pw_capture;
pub mod queue;
pub mod response;
pub mod saved_queue;
// The browser output's clock arithmetic; plain code, so it is tested natively.
#[cfg(any(target_arch = "wasm32", test))]
mod web_timeline;
// The same for the visualizer's tap on that output.
#[cfg(all(feature = "visualizer", any(target_arch = "wasm32", test)))]
mod web_tap;

use crate::config::{RepeatMode, ReplayGainMode};
use crate::library::{Track, TrackSource};
use backend::PlaybackBackend;
pub use eq_source::EqController;
use local_backend::LocalBackend;
use mpd_backend::MpdBackend;
use queue::{PlayQueue, PreviousAction};
use std::sync::Arc;
use std::time::Duration;

/// Represents the current playback state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

/// An audio output device the user can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputDevice {
    /// The value to store and hand to [`set_output_device`] (the backend's
    /// device id, e.g. the ALSA PCM name).
    pub id: String,
    /// What to show: the device's human-readable description.
    pub description: String,
}

/// The output devices of the audio host. May take a moment (the backends
/// probe every device): call it off the UI thread. The browser has no choice
/// to offer.
#[must_use]
pub fn list_output_devices() -> Vec<OutputDevice> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        engine::cpal_utils::list_output_devices()
    }
    #[cfg(target_arch = "wasm32")]
    {
        Vec::new()
    }
}

/// Plays through `device` (an id from [`list_output_devices`]) from the next
/// track opened on; `None` follows the system default.
pub fn set_output_device(device: Option<&str>) {
    #[cfg(not(target_arch = "wasm32"))]
    engine::cpal_utils::set_configured_device(device.map(str::to_owned));
    #[cfg(target_arch = "wasm32")]
    let _ = device;
}

/// Resolve a `Track` to its `TrackSource` based on the provider_id field.
///
/// This avoids coupling the Player to the ProviderRegistry.
pub(crate) fn resolve_track_source(track: &Track) -> TrackSource {
    if track.provider_id.starts_with("mpd") {
        TrackSource::MpdFile(track.source_uri.clone())
    } else if track.provider_id.starts_with("subsonic") {
        // The provider signs the stream URL now (a track holds no credential)
        // and says whether its server's certificate checks are off.
        crate::provider::subsonic::stream_source(track)
    } else if track.provider_id.starts_with("soulseek") {
        #[cfg(not(target_arch = "wasm32"))]
        {
            crate::provider::soulseek::stream_source(track)
        }
        #[cfg(target_arch = "wasm32")]
        {
            TrackSource::LiveStream(track.source_uri.clone())
        }
    } else if &*track.provider_id == "url" {
        // An `http(s)` URL opened ad hoc: seekable like any HTTP stream.
        TrackSource::HttpStream {
            url: track.source_uri.clone(),
            accept_invalid_certs: false,
            format_hint: Some(track.suffix.clone()).filter(|s| !s.is_empty()),
            progressive: false,
        }
    } else if track.provider_id.starts_with("radio") {
        TrackSource::LiveStream(track.source_uri.clone())
    } else if track.provider_id.starts_with("podcast") {
        if track.path.as_os_str().is_empty() {
            TrackSource::HttpStream {
                url: track.source_uri.clone(),
                accept_invalid_certs: false,
                format_hint: None,
                progressive: false,
            }
        } else {
            // A downloaded episode — play the local file instead of
            // streaming, but keep `source_uri` (checked elsewhere) intact.
            TrackSource::LocalFile(track.path.clone())
        }
    } else {
        // Default: local file
        TrackSource::LocalFile(track.path.clone())
    }
}

/// Which backend is currently active for playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveBackend {
    /// Local cpal-based playback (local files + HTTP streams).
    Local,
    /// MPD server playback.
    Mpd,
}

/// What a queue-list edit (`remove`/`insert_next`/`append`) did to
/// playback. Mirrors `queue::RemoveOutcome` but folded with the
/// backend-driving decision `Player` makes on top of it, so `update.rs`
/// gets one simple three-way result regardless of which edit caused it.
#[derive(Debug)]
// Short-lived return values, consumed immediately — boxing would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub enum QueueEditOutcome {
    /// The edit didn't touch the currently-playing entry.
    Unchanged,
    /// The currently-playing entry changed; the backend is now playing
    /// this track.
    NowPlaying(Track),
    /// The current entry was removed while nothing played: this track took
    /// its place as the current one and nothing was started.
    Selected(Track),
    /// The queue emptied out entirely; the backend is stopped.
    Stopped,
}

/// What `Player::previous` did — restarted the current track in place, or
/// moved to (and started playing) a different one.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum PreviousResult {
    /// Seeked back to the start of the current track.
    Restarted,
    /// Now playing this track.
    Track(Track),
}

/// What the pre-queued track was resolved from. A queue edit that leaves it
/// unchanged leaves the backend's look-ahead alone: the backend may already
/// have taken the track and be playing it in a crossfade.
#[derive(PartialEq)]
struct LookAhead {
    provider_id: Arc<str>,
    id: i64,
    source_uri: String,
    path: std::path::PathBuf,
    replay_gain_db: Option<f32>,
}

/// Core audio player that manages playback through concrete backends.
///
/// Instead of dynamic dispatch via `Box<dyn PlaybackBackend>`, we hold
/// each backend in a named field and switch via `active_backend`.
pub struct Player {
    local_backend: LocalBackend,
    mpd_backend: Option<MpdBackend>,
    active_backend: ActiveBackend,
    /// The play queue — the single source of truth for shuffle/repeat and
    /// "what plays next". See `queue::PlayQueue` for the actual logic.
    queue: PlayQueue,
    /// The token the next track was pre-queued with for gapless playback
    /// (see [`backend::PlaybackBackend::queue_next`]) and what was queued;
    /// `None` when nothing is queued in the backend. A gapless boundary is
    /// only taken for the queued track when the backend names this token.
    pre_queued: Option<(u64, LookAhead)>,
    /// Source of the tokens handed to the backend with a pre-queued track.
    next_token: u64,
    /// Replay gain mode for volume normalization.
    replay_gain_mode: ReplayGainMode,
    /// Stop (and park the queue on the next track) once the current track
    /// finishes on its own. Cleared by any explicit track change.
    stop_after_current: bool,
    /// Re-arm "stop after the current track" every time a local track
    /// starts (the persistent form of the setting).
    stop_after_each: bool,
    /// Pre-queue the next track so it follows without a gap.
    gapless: bool,
    /// Crossfade length in seconds; a crossfade needs the look-ahead too.
    crossfade_secs: f32,
    /// Where a restored queue (see [`Self::restore_queue`]) resumes in its
    /// current track. While set, nothing is loaded: the backend is stopped
    /// and the next play starts the track at this position. Any explicit
    /// start or stop of a track clears it.
    parked: Option<Duration>,
    /// [`Self::parked`] as it was before the last queue removal, for
    /// [`Self::queue_undo`].
    parked_before_removal: Option<Duration>,
}

impl Player {
    /// Create a new player instance.
    ///
    /// `mpd_backend` should be `Some(...)` when an MPD provider is active.
    pub fn new(mpd_backend: Option<MpdBackend>) -> Result<Self, String> {
        let local_backend = LocalBackend::new().map_err(|e| e.to_string())?;

        Ok(Self {
            local_backend,
            mpd_backend,
            active_backend: ActiveBackend::Local,
            queue: PlayQueue::new(),
            pre_queued: None,
            next_token: 0,
            replay_gain_mode: ReplayGainMode::Off,
            stop_after_current: false,
            stop_after_each: false,
            gapless: true,
            crossfade_secs: 0.0,
            parked: None,
            parked_before_removal: None,
        })
    }

    /// Set the shared PCM buffer on the local backend for visualizer audio tapping.
    #[cfg(feature = "visualizer")]
    pub fn set_pcm_buffer(
        &mut self,
        buffer: std::sync::Arc<std::sync::Mutex<crate::player::pcm::PcmBuffer>>,
    ) {
        self.local_backend.set_pcm_buffer(buffer);
    }

    /// Tells the local backend whether a visualizer is on screen and reads
    /// the PCM buffer: the browser output then taps its audio, and stops
    /// doing so (and costs nothing) when it no longer is.
    #[cfg(feature = "visualizer")]
    pub fn set_pcm_capture(&mut self, wanted: bool) {
        self.local_backend.set_pcm_capture(wanted);
    }

    /// Get a reference to the currently active backend.
    fn active(&self) -> &dyn PlaybackBackend {
        match self.active_backend {
            ActiveBackend::Local => &self.local_backend,
            ActiveBackend::Mpd => self
                .mpd_backend
                .as_ref()
                .expect("MPD backend not available"),
        }
    }

    /// Get a mutable reference to the currently active backend.
    fn active_mut(&mut self) -> &mut dyn PlaybackBackend {
        match self.active_backend {
            ActiveBackend::Local => &mut self.local_backend,
            ActiveBackend::Mpd => self
                .mpd_backend
                .as_mut()
                .expect("MPD backend not available"),
        }
    }

    /// Play a track by resolving its source.
    #[tracing::instrument(skip(self, track, source), level = "debug")]
    pub fn play_track(&mut self, track: &Track, source: TrackSource) -> Result<(), String> {
        // Any explicit start of a track supersedes a pending "stop after".
        self.set_stop_after_flag(false);
        // A failed start leaves the queue waiting where it was.
        let parked = self.parked.take();
        let previous = self.active_backend;
        // Select the appropriate backend based on the track source.
        match &source {
            TrackSource::LocalFile(_)
            | TrackSource::HttpStream { .. }
            | TrackSource::LiveStream(_) => {
                self.active_backend = ActiveBackend::Local;
                // Apply replay gain to the local backend before playing.
                let gain = self.compute_replay_gain(track);
                self.local_backend.set_replay_gain_db(gain);
            }
            TrackSource::MpdFile(_) => {
                if self.mpd_backend.is_none() {
                    self.parked = parked;
                    return Err("MPD backend not available for MpdFile source".into());
                }
                self.active_backend = ActiveBackend::Mpd;
            }
        }

        // Starting a track empties the engine's look-ahead slot.
        self.pre_queued = None;
        if let Err(e) = self.active_mut().play(source) {
            self.active_backend = previous;
            self.parked = parked;
            return Err(e.to_string());
        }
        if previous != self.active_backend {
            // Two sources must not play at once: the one left behind stops
            // (the MPD server by a command the session sends).
            match previous {
                ActiveBackend::Local => {
                    if let Err(e) = self.local_backend.stop() {
                        tracing::warn!("Stopping the local output failed: {e}");
                    }
                }
                ActiveBackend::Mpd => {
                    if let Some(mpd) = self.mpd_backend.as_mut() {
                        mpd.request_stop();
                    }
                }
            }
        }
        if self.stop_after_each && self.active_backend == ActiveBackend::Local {
            self.set_stop_after_flag(true);
        }
        Ok(())
    }

    /// Compute the replay gain adjustment for a track based on the current mode.
    fn compute_replay_gain(&self, track: &Track) -> Option<f32> {
        match self.replay_gain_mode {
            ReplayGainMode::Off => None,
            ReplayGainMode::Track => track.rg_track_gain,
            ReplayGainMode::Album => track.rg_album_gain.or(track.rg_track_gain),
            ReplayGainMode::Auto => {
                // Use album gain when playing tracks sequentially from the same album
                // (i.e. the queue appears to be an album playback), track gain otherwise.
                // A shuffled queue never plays an album as recorded.
                if self.is_playing_album_sequentially(track) {
                    track.rg_album_gain.or(track.rg_track_gain)
                } else {
                    track.rg_track_gain.or(track.rg_album_gain)
                }
            }
        }
    }

    /// Heuristic: check if we're playing tracks from the same album in order.
    fn is_playing_album_sequentially(&self, current: &Track) -> bool {
        if self.queue.len() < 2 || self.queue.shuffle_enabled() {
            return false;
        }
        // Check if a majority of the queue is from the same album.
        let album = &current.album;
        if album.is_empty() {
            return false;
        }
        let same_album_count = self
            .queue
            .order()
            .iter()
            .filter(|t| t.album == *album)
            .count();
        same_album_count > self.queue.len() / 2
    }

    /// Toggle play/pause.
    #[tracing::instrument(skip(self), level = "debug")]
    pub fn toggle_playback(&mut self) -> Result<(), String> {
        match self.active().state() {
            PlaybackState::Playing => self.active_mut().pause().map_err(|e| e.to_string()),
            PlaybackState::Paused => self.active_mut().resume().map_err(|e| e.to_string()),
            PlaybackState::Stopped => Ok(()),
        }
    }

    /// Stop playback entirely. Keeps the queue intact (position 0, state
    /// `Stopped`) so a later `resume_queue()` picks up
    /// exactly where the user left off — see the `Message::Stop` contract.
    pub fn stop(&mut self) -> Result<(), String> {
        self.parked = None;
        self.active_mut().stop().map_err(|e| e.to_string())?;
        self.invalidate_pre_queue();
        Ok(())
    }

    /// Set volume (0.0 - 1.0).
    pub fn set_volume(&mut self, volume: f32) -> Result<(), String> {
        let clamped = volume.clamp(0.0, 1.0);
        self.active_mut()
            .set_volume(clamped)
            .map_err(|e| e.to_string())
    }

    /// The active backend's volume (0.0 - 1.0).
    pub fn volume(&self) -> f32 {
        self.active().volume()
    }

    /// Seek to a position.
    #[tracing::instrument(skip(self), level = "debug")]
    pub fn seek(&mut self, position: Duration) -> Result<(), String> {
        if self.parked.is_some() {
            self.parked = Some(position);
            return Ok(());
        }
        self.active_mut().seek(position).map_err(|e| e.to_string())
    }

    /// Get the current playback position from the active backend.
    pub fn position(&self) -> Duration {
        if let Some(parked) = self.parked {
            return parked;
        }
        self.active().position()
    }

    /// Get the current playback state.
    pub fn state(&self) -> PlaybackState {
        self.active().state()
    }

    /// The next thing the active backend reports (see
    /// [`backend::PlaybackEvent`]), oldest first; call until `None`. A
    /// gapless boundary or a natural end is answered with
    /// [`Self::advance_on_finish`]; a failure leaves the backend stopped and
    /// the queue where it is.
    pub fn poll_event(&mut self) -> Option<backend::PlaybackEvent> {
        self.active_mut().poll_event()
    }

    // -- Queue management --

    /// Clear the engine's/local-backend's gapless look-ahead slot. Call
    /// after ANY queue edit, shuffle/repeat toggle, or jump — the upcoming
    /// track may no longer be what was pre-queued.
    fn invalidate_pre_queue(&mut self) {
        self.pre_queued = None;
        self.local_backend.clear_pre_queued();
    }

    /// Re-evaluate and (re-)install the gapless look-ahead slot for
    /// whatever `peek_next_auto()` now predicts. A no-op when nothing
    /// changed; called after every queue mutation so edits made mid-track
    /// don't leave a stale pre-queued track sitting in the engine.
    fn refresh_pre_queue(&mut self) {
        let wanted = self.look_ahead().map(|(_, wanted)| wanted);
        if wanted.is_some() && wanted.as_ref() == self.pre_queued.as_ref().map(|(_, q)| q) {
            return;
        }
        self.invalidate_pre_queue();
        self.pre_queue_next();
    }

    /// [`Self::refresh_pre_queue`] once a track is playing or paused (a
    /// stopped player has no look-ahead to maintain).
    fn refresh_pre_queue_if_playing(&mut self) {
        if self.state() != PlaybackState::Stopped {
            self.refresh_pre_queue();
        }
    }

    /// Play whatever the queue's current entry is, without changing queue
    /// position. Used by `set_queue`, `resume_queue`, and the
    /// was-queue-empty paths of `queue_append`/`queue_insert_next`.
    fn play_current(&mut self) -> Result<Option<Track>, String> {
        let Some(track) = self.queue.current().cloned() else {
            return Ok(None);
        };
        let source = resolve_track_source(&track);
        self.play_track(&track, source)?;
        self.pre_queue_next();
        Ok(Some(track))
    }

    /// Replace the queue with `tracks`, position at `start_index`
    /// (respecting the current shuffle setting), and start playing it.
    pub fn set_queue(
        &mut self,
        tracks: Vec<impl Into<Arc<Track>>>,
        start_index: usize,
    ) -> Result<Option<Track>, String> {
        self.queue.set(tracks, start_index);
        self.invalidate_pre_queue();
        self.play_current()
    }

    /// Resume playback of the queue's current entry (used when
    /// `TogglePlayback` fires from `Stopped` and the queue already holds
    /// something — e.g. after `Stop` or after the queue ran out under
    /// `RepeatMode::None`).
    pub fn resume_queue(&mut self) -> Result<Option<Track>, String> {
        let parked = self.parked;
        let track = self.play_current()?;
        // A restored queue resumes where it was left; a seek that fails only
        // costs the position.
        if let Some(position) = parked.filter(|p| !p.is_zero())
            && track.is_some()
            && let Err(e) = self.seek(position)
        {
            tracing::warn!("Could not seek to the restored position: {e}");
        }
        Ok(track)
    }

    /// Replaces the queue with `parts` (see [`queue::PlayQueue::restore`])
    /// without playing anything: its current track is selected and waits,
    /// stopped, to resume at `position` (see [`Self::is_parked`]). Returns
    /// that track, `None` when `parts` cannot make a queue.
    pub fn restore_queue(&mut self, parts: queue::QueueParts, position: Duration) -> Option<Track> {
        if !self.queue.restore(parts) {
            return None;
        }
        self.invalidate_pre_queue();
        let track = self.queue.current().cloned()?;
        self.parked = Some(position);
        Some(track)
    }

    /// Parks the queue's current track at `position` after the output failed
    /// under it (device unplugged, stream lost): playing again resumes from
    /// there instead of from the start. A no-op for an empty queue.
    pub fn park_current(&mut self, position: Duration) {
        if self.queue.current().is_some() {
            self.parked = Some(position);
        }
    }

    /// Whether the queue was restored and nothing was started since: the
    /// player is stopped but shows (and resumes) the saved track and
    /// position, like a paused one.
    pub fn is_parked(&self) -> bool {
        self.parked.is_some()
    }

    /// The play queue's change counter (see
    /// [`queue::PlayQueue::revision`]).
    pub fn queue_revision(&self) -> u64 {
        self.queue.revision()
    }

    /// The play queue, taken apart for saving.
    pub fn queue_parts(&self) -> queue::QueueParts {
        self.queue.parts()
    }

    /// Append tracks to the end of the queue. If the queue was empty,
    /// starts playing the first of them immediately (an empty "add to
    /// queue" would otherwise queue tracks nothing could ever reach).
    pub fn queue_append(
        &mut self,
        tracks: Vec<impl Into<Arc<Track>>>,
    ) -> Result<Option<Track>, String> {
        let was_empty = self.queue.is_empty();
        self.queue.append(tracks);
        if was_empty {
            return self.play_current();
        }
        self.refresh_pre_queue();
        Ok(None)
    }

    /// Insert tracks right after the currently-playing entry. If the queue
    /// was empty, starts playing the first of them immediately.
    pub fn queue_insert_next(
        &mut self,
        tracks: Vec<impl Into<Arc<Track>>>,
    ) -> Result<Option<Track>, String> {
        let was_empty = self.queue.is_empty();
        self.queue.insert_next(tracks);
        if was_empty {
            return self.play_current();
        }
        self.refresh_pre_queue();
        Ok(None)
    }

    /// Remove the entry at play-order index `play_idx`. If it was the
    /// currently-playing entry, plays whatever slid into its place, or
    /// stops if the queue is now empty.
    pub fn queue_remove(&mut self, play_idx: usize) -> Result<QueueEditOutcome, String> {
        self.parked_before_removal = self.parked;
        let Some(outcome) = self.queue.remove(play_idx) else {
            return Ok(QueueEditOutcome::Unchanged);
        };
        if !outcome.was_current {
            self.refresh_pre_queue_if_playing();
            return Ok(QueueEditOutcome::Unchanged);
        }
        self.invalidate_pre_queue();
        match outcome.new_current {
            // Removing the current entry of a stopped (or parked) queue only
            // moves the current track; playing is the user's call.
            Some(track) if self.active().state() == PlaybackState::Stopped => {
                if self.parked.is_some() {
                    self.parked = Some(Duration::ZERO);
                }
                Ok(QueueEditOutcome::Selected(track))
            }
            Some(track) => {
                let source = resolve_track_source(&track);
                self.play_track(&track, source)?;
                self.pre_queue_next();
                Ok(QueueEditOutcome::NowPlaying(track))
            }
            None => {
                // The parked position belonged to the removed entry.
                self.parked = None;
                self.active_mut().stop().map_err(|e| e.to_string())?;
                Ok(QueueEditOutcome::Stopped)
            }
        }
    }

    /// Move a queue entry from one play-order position to another.
    pub fn queue_move(&mut self, from: usize, to: usize) {
        self.queue.move_item(from, to);
        self.refresh_pre_queue();
    }

    /// Drop every queue entry except the one currently playing.
    pub fn queue_clear_upcoming(&mut self) {
        self.queue.clear_upcoming();
        // Only the current track remains — nothing left to pre-queue.
        self.invalidate_pre_queue();
    }

    /// Whether [`Self::queue_undo`] has something to put back.
    pub fn can_undo_queue(&self) -> bool {
        self.queue.can_undo_removal()
    }

    /// Puts back what the last removal or clear took out (see
    /// [`queue::PlayQueue::undo_removal`]); nothing starts or stops. `None`
    /// when there was nothing to put back. A stopped queue that lost its
    /// current entry gets it back as the current one, at its resume point:
    /// that track is returned.
    pub fn queue_undo(&mut self) -> Option<Option<Track>> {
        let former = self.queue.undo_removal()?;
        if self.state() == PlaybackState::Stopped
            && let Some(index) = former
        {
            self.queue.jump(index);
            self.parked = self.parked_before_removal;
            return Some(self.queue.current().cloned());
        }
        self.refresh_pre_queue_if_playing();
        Some(None)
    }

    /// Drops the pending undo: the queue was changed by something else than
    /// the user's removal.
    pub fn forget_queue_undo(&mut self) {
        self.queue.forget_removal();
    }

    /// Jump to and play the entry at play-order index `play_idx`.
    pub fn jump_to(&mut self, play_idx: usize) -> Result<Option<Track>, String> {
        if !self.queue.jump(play_idx) {
            return Ok(None);
        }
        self.invalidate_pre_queue();
        let track = self
            .queue
            .current()
            .cloned()
            .expect("jump succeeded, current must exist");
        let source = resolve_track_source(&track);
        self.play_track(&track, source)?;
        self.pre_queue_next();
        Ok(Some(track))
    }

    /// Whether the queue holds no tracks.
    pub fn queue_is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// The full queue in PLAY order (shuffle already applied).
    pub fn queue(&self) -> &[Arc<Track>] {
        self.queue.order()
    }

    /// Apply `f` to every queued copy of one track; see
    /// [`queue::PlayQueue::update_tracks`].
    pub fn update_queued_tracks(
        &mut self,
        provider_id: &str,
        track_id: &str,
        f: impl FnMut(&mut Track),
    ) {
        self.queue.update_tracks(provider_id, track_id, f);
    }

    /// Replaces queued tracks by the fresh copy `lookup` finds for them
    /// (`None`: keep); see [`queue::PlayQueue::refresh_tracks`].
    pub fn refresh_queue(&mut self, lookup: impl FnMut(&Track) -> Option<Arc<Track>>) {
        self.queue.refresh_tracks(lookup);
        // A renamed next track: the look-ahead still names the old file.
        self.refresh_pre_queue_if_playing();
    }

    /// Current position in PLAY order.
    pub fn queue_index(&self) -> usize {
        self.queue.index()
    }

    /// The entries after the current one, in runs of equal origin
    /// ("Play next" / the album the queue started from / "Add to queue").
    pub fn queue_groups(&self) -> Vec<queue::QueueGroup> {
        self.queue.upcoming_groups()
    }

    /// The album the queue was started from, when all its tracks share one.
    pub fn queue_context_label(&self) -> Option<&str> {
        self.queue.context_label()
    }

    /// Whether shuffle is currently enabled.
    pub fn shuffle_enabled(&self) -> bool {
        self.queue.shuffle_enabled()
    }

    /// Current repeat mode.
    pub fn repeat_mode(&self) -> RepeatMode {
        self.queue.repeat()
    }

    /// Whether an explicit "Next" has anywhere to go.
    pub fn has_next(&self) -> bool {
        self.queue.has_next()
    }

    /// Whether "Previous" has anywhere to go.
    pub fn has_previous(&self) -> bool {
        self.queue.has_previous()
    }

    /// Enable/disable shuffle for the play queue.
    pub fn set_shuffle(&mut self, enabled: bool) {
        self.queue.set_shuffle(enabled);
        self.refresh_pre_queue();
    }

    /// Change the repeat mode for the play queue.
    pub fn set_repeat_mode(&mut self, mode: RepeatMode) {
        self.queue.set_repeat(mode);
        self.refresh_pre_queue();
    }

    /// Advance the queue, either because the track ended naturally
    /// (`auto = true`) or because the user/MPRIS explicitly asked for the
    /// next track (`auto = false`). `boundary` is the token of a gapless
    /// boundary the backend reported crossing (see
    /// [`backend::PlaybackEvent::Advanced`]). Returns the new current
    /// track, or `None` only when the queue itself is empty — reaching the
    /// end under `RepeatMode::None` still returns `Some` (the backend
    /// stops, but the queue keeps its current entry per the
    /// `Message::Stop`-style contract).
    fn advance_track(
        &mut self,
        auto: bool,
        boundary: Option<u64>,
    ) -> Result<Option<Track>, String> {
        if self.queue.is_empty() {
            return Ok(None);
        }

        // "Stop after this track": the current one just ended on its own.
        // Park the queue on whatever would have played next, but stop
        // instead of starting it (the gapless look-ahead was suppressed in
        // `pre_queue_next` while the flag was set).
        if auto && self.stop_after_current {
            self.set_stop_after_flag(false);
            self.invalidate_pre_queue();
            let _ = self.queue.advance(true);
            self.active_mut().stop().map_err(|e| e.to_string())?;
            return Ok(self.queue.current().cloned());
        }

        // Gapless fast path: the backend moved on to the very track
        // `pre_queue_next` queued (it names that track's token) — on a
        // natural end this is exactly what `advance(true)` selects, so just
        // move the bookkeeping index/metadata instead of a full
        // `play_track()` (which would restart audio that's already
        // playing). A boundary with another token belongs to a prediction
        // that was replaced since: the backend is playing a track the queue
        // no longer expects, so it is started again properly below.
        if auto
            && self
                .pre_queued
                .as_ref()
                .is_some_and(|(token, _)| boundary == Some(*token))
        {
            self.pre_queued = None;
            if let Some(next) = self.queue.advance(true) {
                self.pre_queue_next();
                return Ok(Some(next));
            }
            // `peek_next_auto`/`advance` disagreed with what got
            // pre-queued — shouldn't happen, but stay safe and stop
            // cleanly using the same "queue finished" bookkeeping as the
            // non-preloaded path below.
            self.local_backend.clear_pre_queued();
            self.active_mut().stop().map_err(|e| e.to_string())?;
            return Ok(self.queue.current().cloned());
        }

        self.invalidate_pre_queue();
        match self.queue.advance(auto) {
            Some(track) => {
                let source = resolve_track_source(&track);
                self.play_track(&track, source)?;
                self.pre_queue_next();
                Ok(Some(track))
            }
            None => {
                // `RepeatMode::None` reached the end of the queue: stop
                // the backend but keep the queue intact
                // (`queue.advance` already rewound its index to 0) so a
                // later resume restarts the queue from the top.
                self.active_mut().stop().map_err(|e| e.to_string())?;
                Ok(self.queue.current().cloned())
            }
        }
    }

    /// Play the next track in the queue (explicit "Next" — user pressed
    /// next / MPRIS `Next`). See `advance_track`'s `auto` parameter.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<Track>, String> {
        self.advance_track(false, None)
    }

    /// Natural end-of-track advance: the active backend reports the track
    /// finished on its own. `boundary` is the token of the gapless boundary
    /// it crossed, `None` for a plain end. `RepeatMode::One` replays here
    /// only; explicit `next()` always moves on regardless of repeat mode.
    pub fn advance_on_finish(&mut self, boundary: Option<u64>) -> Result<Option<Track>, String> {
        self.advance_track(true, boundary)
    }

    /// Play the previous track, honoring the standard 3-second restart
    /// rule: `position` is how far into the current track playback has
    /// gotten.
    pub fn previous(&mut self, position: Duration) -> Result<Option<PreviousResult>, String> {
        if self.queue.is_empty() {
            return Ok(None);
        }
        match self.queue.previous(position) {
            Some(PreviousAction::Restart) => {
                self.seek(Duration::ZERO)?;
                Ok(Some(PreviousResult::Restarted))
            }
            Some(PreviousAction::Track(track)) => {
                self.invalidate_pre_queue();
                let source = resolve_track_source(&track);
                self.play_track(&track, source)?;
                self.pre_queue_next();
                Ok(Some(PreviousResult::Track(track)))
            }
            None => Ok(None),
        }
    }

    /// Pre-queue the predicted next track (per `peek_next_auto`, which
    /// honors shuffle/repeat) for gapless playback.
    ///
    /// Only works for `LocalBackend`; MPD's own backend has no gapless
    /// pre-queue support, and a queue entry resolving to an MPD source
    /// can't be gapless-preloaded through the local engine either.
    pub fn pre_queue_next(&mut self) {
        let Some((next_track, wanted)) = self.look_ahead() else {
            return;
        };
        let source = resolve_track_source(next_track);
        if matches!(source, TrackSource::MpdFile(_)) {
            return;
        }
        // The backend hands its replay gain to the engine with the queued
        // track, so it must be the *next* track's, not the current one's.
        // `play_track` sets it again for whatever plays next explicitly.
        self.local_backend.set_replay_gain_db(wanted.replay_gain_db);
        self.next_token += 1;
        let token = self.next_token;
        match self.local_backend.queue_next(source, token) {
            Ok(()) => self.pre_queued = Some((token, wanted)),
            Err(e) => {
                tracing::warn!("Failed to pre-queue next track: {e}");
                self.pre_queued = None;
            }
        }
    }

    /// The track the look-ahead slot should hold now, `None` for none.
    fn look_ahead(&self) -> Option<(&Track, LookAhead)> {
        if self.active_backend != ActiveBackend::Local {
            return None;
        }
        if self.stop_after_current || !(self.gapless || self.crossfade_secs > 0.0) {
            return None;
        }
        let next = self.queue.peek_next_auto()?;
        let wanted = LookAhead {
            provider_id: Arc::clone(&next.provider_id),
            id: next.id,
            source_uri: next.source_uri.clone(),
            path: next.path.clone(),
            replay_gain_db: self.compute_replay_gain(next),
        };
        Some((next, wanted))
    }

    /// Which backend type is currently active.
    pub fn active_backend_type(&self) -> ActiveBackend {
        self.active_backend
    }

    /// Get a reference to the MPD backend (if present).
    pub fn mpd_backend_ref(&self) -> Option<&MpdBackend> {
        self.mpd_backend.as_ref()
    }

    /// Get a mutable reference to the MPD backend (if present).
    pub fn mpd_backend_mut(&mut self) -> Option<&mut MpdBackend> {
        self.mpd_backend.as_mut()
    }

    /// Adopt a track MPD is already playing without Aulos having started it
    /// itself — e.g. right after switching to an MPD backend whose server
    /// was already mid-playback. Makes the MPD backend the active one and
    /// marks it as having been playing, so the backend doesn't immediately
    /// report the freshly-adopted track as ended. No-op if there is no MPD
    /// backend.
    pub fn adopt_mpd_track(&mut self) {
        let Some(mpd) = self.mpd_backend.as_mut() else {
            return;
        };
        mpd.mark_playing();
        self.active_backend = ActiveBackend::Mpd;
    }

    /// Get a reference to the local backend's EQ controller.
    pub fn eq_controller(&self) -> &EqController {
        self.local_backend.eq_controller()
    }

    /// Current ICY `StreamTitle` for a live radio stream, if the server
    /// sent embedded metadata. `None` for non-radio playback or stations
    /// that don't embed metadata.
    pub fn icy_title(&self) -> Option<String> {
        self.local_backend.icy_title()
    }

    /// Set crossfade duration on the local backend.
    pub fn set_crossfade(&mut self, secs: f32) {
        self.crossfade_secs = secs.max(0.0);
        self.local_backend.set_crossfade(secs);
        self.refresh_pre_queue_if_playing();
    }

    /// Turn gapless playback (pre-queueing the next track) on or off.
    pub fn set_gapless(&mut self, on: bool) {
        if self.gapless == on {
            return;
        }
        self.gapless = on;
        self.local_backend.set_gapless(on);
        self.refresh_pre_queue_if_playing();
    }

    /// Whether gapless playback is on.
    pub fn gapless(&self) -> bool {
        self.gapless
    }

    /// Stop after every local track instead of continuing with the queue
    /// (the persistent setting; [`Self::set_stop_after_current`] is the
    /// one-off form). Takes effect from the current track when turned on.
    pub fn set_stop_after_each(&mut self, on: bool) {
        self.stop_after_each = on;
        if on {
            if self.active_backend == ActiveBackend::Local && self.state() != PlaybackState::Stopped
            {
                self.set_stop_after_current(true);
            }
        } else {
            self.set_stop_after_current(false);
        }
    }

    /// Set the replay gain mode.
    pub fn set_replay_gain_mode(&mut self, mode: ReplayGainMode) {
        self.replay_gain_mode = mode;
    }

    /// Set the fade in/out duration (seconds, `0` = off) on the local
    /// backend.
    pub fn set_fade_secs(&mut self, secs: f32) {
        self.local_backend.set_fade_secs(secs);
    }

    /// Whether playback will stop after the current track finishes.
    pub fn stop_after_current(&self) -> bool {
        self.stop_after_current
    }

    /// Arm/disarm "stop after the current track". Armed, the gapless
    /// look-ahead is dropped so the engine really ends with this track.
    pub fn set_stop_after_current(&mut self, on: bool) {
        if self.stop_after_current == on {
            return;
        }
        self.set_stop_after_flag(on);
        self.refresh_pre_queue();
    }

    fn set_stop_after_flag(&mut self, on: bool) {
        self.stop_after_current = on;
    }

    /// Number of queued tracks after the current one (play order).
    pub fn upcoming_len(&self) -> usize {
        self.queue.len().saturating_sub(self.queue.index() + 1)
    }
}

/// Clamp a live-updating playback position display value to a track's
/// known duration. `Duration::ZERO` duration means "unknown/unbounded" —
/// a live radio track (whose `Track::duration` is always `Duration::ZERO`),
/// or any track whose duration genuinely hasn't been probed yet — never
/// "the track is zero seconds long", so it must not clamp in that case:
/// doing so would pin the seek-bar/position display at zero forever even
/// while a live stream keeps playing indefinitely.
#[must_use]
pub fn clamp_display_position(position: Duration, duration: Duration) -> Duration {
    if duration > Duration::ZERO && position > duration {
        duration
    } else {
        position
    }
}

#[cfg(test)]
mod display_position_tests {
    use super::*;

    #[test]
    fn zero_duration_live_track_position_is_never_clamped() {
        // A live radio track always reports `duration: Duration::ZERO` —
        // its ever-increasing playback position must never get clamped
        // back down to zero, or the UI would show 0:00 forever despite the
        // stream actually playing.
        let position = Duration::from_secs(3600);
        assert_eq!(clamp_display_position(position, Duration::ZERO), position);
    }

    #[test]
    fn known_duration_clamps_overshoot() {
        let duration = Duration::from_secs(180);
        let position = Duration::from_secs(181);
        assert_eq!(clamp_display_position(position, duration), duration);
    }

    #[test]
    fn known_duration_leaves_in_range_position_untouched() {
        let duration = Duration::from_secs(180);
        let position = Duration::from_secs(90);
        assert_eq!(clamp_display_position(position, duration), position);
    }
}

#[cfg(test)]
mod stop_after_tests {
    use super::*;
    use std::path::PathBuf;

    fn track(id: i64) -> Track {
        Track {
            id,
            path: PathBuf::from(format!("/nonexistent/{id}.flac")),
            title: format!("t{id}"),
            artist: "A".into(),
            album_artist: "A".into(),
            album: "X".into(),
            genre: String::new(),
            track_number: id as u32,
            disc_number: 1,
            year: 0,
            duration: Duration::from_secs(10),
            bitrate: 0,
            sample_rate: 44_100,
            provider_id: "local".into(),
            source_uri: String::new(),
            is_favorite: false,
            rating: None,
            rg_track_gain: None,
            rg_album_gain: None,
            bit_depth: 0,
            release_type: String::new(),
            suffix: String::new(),
            added_at: 0,
            favorited_at: 0,
        }
    }

    /// One test covering arming,
    /// disarming and the natural-end behaviour — no audio device involved:
    /// nothing is ever actually played.
    #[test]
    fn stop_after_parks_the_queue_on_the_next_track_and_clears_itself() {
        let mut p = Player::new(None).expect("player");
        assert!(!p.stop_after_current());
        assert_eq!(p.upcoming_len(), 0);

        p.set_stop_after_current(true);
        assert!(p.stop_after_current());
        p.set_stop_after_current(false);
        assert!(!p.stop_after_current());

        // Queue of three, "playing" the first (set directly: no engine).
        p.queue.set(vec![track(1), track(2), track(3)], 0);
        assert_eq!(p.upcoming_len(), 2);

        p.set_stop_after_current(true);
        let parked = p
            .advance_on_finish(None)
            .expect("advance ok")
            .expect("a track is returned");
        assert_eq!(
            parked.id, 2,
            "queue is parked on what would have played next"
        );
        assert_eq!(p.queue_index(), 1);
        assert_eq!(p.state(), PlaybackState::Stopped);
        assert!(!p.stop_after_current(), "the request is one-shot");
        assert_eq!(p.upcoming_len(), 1);
    }

    /// A restored queue shows its track and position without loading
    /// anything, and any explicit stop or seek keeps that consistent.
    #[test]
    fn a_failed_output_parks_the_current_track_where_it_was() {
        let mut p = Player::new(None).expect("player");
        p.park_current(Duration::from_secs(9));
        assert!(!p.is_parked(), "nothing to park in an empty queue");

        p.queue.set(vec![track(1), track(2)], 1);
        p.park_current(Duration::from_secs(9));
        assert!(p.is_parked());
        assert_eq!(p.queue_index(), 1);
        assert_eq!(p.position(), Duration::from_secs(9));
    }

    #[test]
    fn a_restored_queue_waits_parked_at_its_position() {
        let mut source = Player::new(None).expect("player");
        source.queue.set(vec![track(1), track(2), track(3)], 1);
        let parts = source.queue_parts();

        let mut p = Player::new(None).expect("player");
        let current = p
            .restore_queue(parts, Duration::from_secs(7))
            .expect("restored");
        assert_eq!(current.id, 2);
        assert!(p.is_parked());
        assert_eq!(p.state(), PlaybackState::Stopped);
        assert_eq!(p.queue_index(), 1);
        assert_eq!(p.position(), Duration::from_secs(7));

        // Seeking moves the parked position; nothing is loaded for it.
        p.seek(Duration::from_secs(3)).expect("seek while parked");
        assert_eq!(p.position(), Duration::from_secs(3));
        assert!(p.is_parked());

        // Stop gives up the position.
        p.stop().expect("stop");
        assert!(!p.is_parked());
        assert_eq!(p.position(), Duration::ZERO);
        assert_eq!(p.queue_index(), 1);
    }

    #[test]
    fn an_inconsistent_snapshot_restores_nothing() {
        let mut source = Player::new(None).expect("player");
        source.queue.set(vec![track(1)], 0);
        let mut parts = source.queue_parts();
        parts.index = 5;
        let mut p = Player::new(None).expect("player");
        assert!(p.restore_queue(parts, Duration::ZERO).is_none());
        assert!(!p.is_parked());
        assert!(p.queue_is_empty());
    }

    #[test]
    fn removing_the_current_entry_of_a_stopped_queue_does_not_start_it() {
        let mut p = Player::new(None).expect("player");
        p.queue.set(vec![track(1), track(2), track(3)], 1);
        p.parked = Some(Duration::from_secs(40));
        let outcome = p.queue_remove(1).expect("remove");
        assert!(matches!(outcome, QueueEditOutcome::Selected(ref t) if t.id == 3));
        assert_eq!(p.state(), PlaybackState::Stopped);
        assert_eq!(p.position(), Duration::ZERO, "the old position is moot");
        assert!(p.is_parked(), "still waiting, now on the next track");
    }

    #[test]
    fn removing_the_last_entry_of_a_parked_queue_forgets_its_position() {
        let mut p = Player::new(None).expect("player");
        p.queue.set(vec![track(1), track(2)], 1);
        p.parked = Some(Duration::from_secs(40));
        let outcome = p.queue_remove(1).expect("remove");
        assert!(matches!(outcome, QueueEditOutcome::Stopped));
        assert!(!p.is_parked(), "nothing left to resume at that position");
        assert_eq!(p.position(), Duration::ZERO);
    }

    #[test]
    fn a_failed_start_keeps_the_parked_queue_and_the_backend() {
        let mut p = Player::new(None).expect("player");
        p.queue.set(vec![track(1), track(2)], 0);
        p.parked = Some(Duration::from_secs(12));
        let missing = track(9);
        let result = p.play_track(&missing, TrackSource::MpdFile("nowhere/9.flac".into()));
        assert!(result.is_err());
        assert!(p.is_parked());
        assert_eq!(p.position(), Duration::from_secs(12));
    }

    #[test]
    fn auto_replay_gain_does_not_treat_a_shuffled_queue_as_an_album() {
        let mut p = Player::new(None).expect("player");
        p.queue.set(vec![track(1), track(2), track(3)], 0);
        let mut t = track(1);
        t.rg_track_gain = Some(-3.0);
        t.rg_album_gain = Some(-6.0);
        p.set_replay_gain_mode(ReplayGainMode::Auto);
        assert_eq!(p.compute_replay_gain(&t), Some(-6.0), "an album in order");
        p.queue.set_shuffle(true);
        assert_eq!(p.compute_replay_gain(&t), Some(-3.0), "shuffled: per track");
    }
}
