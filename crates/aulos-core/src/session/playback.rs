// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

use super::queue_memory::{QueueMemory, RestoreSnapshot};
use crate::config::Config;
use crate::desktop::inhibit::InhibitToken;
use crate::library::{Lyrics, LyricsProvider, LyricsQuery, Track};
use crate::mpris::MprisHandle;
use crate::online::scrobble::ScrobbleController;
use crate::online::store::Episode;
#[cfg(not(target_arch = "wasm32"))]
use crate::player::ActiveBackend;
use crate::player::extras::PlaybackExtrasState;
use crate::player::saved_queue::QueueStore;
use crate::player::{Player, clamp_display_position};
use crate::task::Effect;
#[cfg(feature = "visualizer")]
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use std::time::Duration;

/// Asynchronous results of the playback workflows; feed each to
/// [`Session::apply_playback_event`](super::Session::apply_playback_event).
#[derive(Debug, Clone)]
pub enum PlaybackEvent {
    /// A command sent to the MPD server finished. After an `Ok` the session
    /// runs a playback tick right away so the position/state catches up; the
    /// status poll corrects it otherwise.
    MpdCommand(Result<(), String>),
    /// The command list that starts a track on the MPD server failed (the
    /// server refused the file, or the connection dropped midway): the
    /// optimistic "playing" state is withdrawn and the failure reported,
    /// instead of the next status poll taking the idle server for a track
    /// that ended and skipping through the queue.
    MpdPlayFailed(String),
    /// The audio output devices a scan found (see
    /// [`Session::scan_output_devices`](super::Session::scan_output_devices)).
    OutputDevices(Vec<crate::player::OutputDevice>),
    /// A play was written to the library history (nothing to do beyond
    /// refreshing what depends on it).
    PlayRecorded,
    /// The MPRIS cover-art URL of a track was resolved off-thread (`None`:
    /// no art).
    MprisArt {
        art_key: String,
        art_url: Option<String>,
    },
    /// A lyrics lookup for the track `source_uri` finished (the track may have
    /// changed since: see [`PlaybackState::lyrics_loading`]).
    Lyrics {
        source_uri: String,
        lyrics: Option<Lyrics>,
    },
    /// The tags of the audio files of one
    /// [`Session::open_files`](super::Session::open_files) call were read
    /// (unreadable files are skipped); `seq` is the call's number.
    FilesRead { seq: u64, tracks: Vec<Track> },
    /// The stored episode behind the podcast track `source_uri` was looked
    /// up (see [`Session::follow_episode`](super::Session)); `None` when no
    /// subscription has it.
    EpisodeFound {
        source_uri: String,
        episode: Option<Episode>,
    },
    /// A podcast position write finished (nothing to do).
    PodcastPositionSaved,
    /// A write of the saved queue finished (see
    /// [`QueueMemory`](super::QueueMemory)); a failure is logged.
    QueueSaved(Result<(), String>),
    /// The cached library tracks of the other providers named by a saved
    /// queue were loaded for launch restore (a failure is logged and the
    /// saved queue left untouched).
    QueueRestoreSnapshot(Result<RestoreSnapshot, String>),
    /// A Subsonic server's now-playing / scrobble request finished (nothing
    /// to do; failures are logged where they happen).
    ServerScrobbled,
    /// An inhibit request finished; `None` when it failed.
    InhibitAcquired(Option<InhibitToken>),
    /// A released inhibit lock is gone (nothing to do).
    InhibitReleased,
    /// A track notification was sent; the server's id, to replace it next time.
    NotificationSent(Option<u32>),
}

/// Something the UI should tell the user about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackNotice {
    /// This many tracks were queued behind the current one (nothing started).
    Queued(usize),
    /// None of the opened files could be played.
    OpenFilesFailed,
    /// The backend could not play a track after accepting it (a file or
    /// server that cannot be read, an undecodable format); the reason.
    PlayFailed(String),
}

/// Where [`Session::queue_tracks`](super::Session::queue_tracks) inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePlacement {
    /// Right after the current track ("play next").
    Next,
    /// At the end of the queue.
    End,
}

/// What a playback workflow asks of the UI.
#[must_use = "run the effect and refresh the track-dependent presentation"]
pub struct PlaybackUpdate {
    /// The current track changed. The session already did its half (lyrics
    /// and scrobble reset, MPRIS, the track notification); the UI refreshes
    /// what depends on the track (cover backdrop, visualizer metadata).
    pub track_changed: bool,
    pub notice: Option<PlaybackNotice>,
    pub effect: Effect<PlaybackEvent>,
}

impl PlaybackUpdate {
    /// Nothing to do.
    pub fn none() -> Self {
        Self::effect(Effect::none())
    }

    pub(super) fn effect(effect: Effect<PlaybackEvent>) -> Self {
        Self {
            track_changed: false,
            notice: None,
            effect,
        }
    }

    /// Folds a later `other` into this update: the track changed if either
    /// says so, the later notice wins, both effects run.
    pub(super) fn merge(&mut self, other: PlaybackUpdate) {
        self.track_changed |= other.track_changed;
        if other.notice.is_some() {
            self.notice = other.notice;
        }
        let first = std::mem::replace(&mut self.effect, Effect::none());
        self.effect = Effect::batch([first, other.effect]);
    }

    /// Also run `effect`.
    pub(super) fn also(mut self, effect: Effect<PlaybackEvent>) -> Self {
        self.effect = Effect::batch([self.effect, effect]);
        self
    }
}

/// What to do with the tracks of finished [`Session::open_files`] reads.
///
/// [`Session::open_files`]: super::Session::open_files
#[derive(Debug)]
pub(super) enum OpenOutcome {
    /// Nothing is ready to play yet, or nothing is left to do.
    Pending,
    /// First tracks of a burst of opens: they replace the queue.
    Replace(Vec<Track>),
    /// Later tracks of the burst: they join the queue.
    Append(Vec<Track>),
    /// The whole burst had no readable file.
    NoneReadable,
}

/// Orders the asynchronous reads of a burst of
/// [`Session::open_files`](super::Session::open_files) calls (a file manager
/// hands several files to a running instance one by one). The reads finish
/// in any order, but their tracks are applied in call order: the first
/// replaces the queue and the rest of the burst joins it, instead of each
/// replacing the previous one. The burst ends once every call was applied.
#[derive(Debug, Default)]
pub(super) struct OpenFilesBatch {
    /// The number the next call gets.
    next_call: u64,
    /// The number of the next call to apply.
    next_apply: u64,
    /// Finished reads waiting for an earlier call.
    ready: std::collections::BTreeMap<u64, Vec<Track>>,
    /// Whether this burst already replaced the queue.
    replaced: bool,
}

impl OpenFilesBatch {
    /// Registers a call; the number to tag its result with.
    pub(super) fn begin(&mut self) -> u64 {
        let seq = self.next_call;
        self.next_call += 1;
        seq
    }

    /// Takes the finished read of call `seq`.
    pub(super) fn finish(&mut self, seq: u64, tracks: Vec<Track>) -> OpenOutcome {
        self.ready.insert(seq, tracks);
        let mut applicable = Vec::new();
        while let Some(tracks) = self.ready.remove(&self.next_apply) {
            self.next_apply += 1;
            applicable.extend(tracks);
        }
        let burst_over = self.next_apply == self.next_call;
        let replaced = self.replaced;
        if burst_over {
            self.replaced = false;
        }
        if !applicable.is_empty() {
            self.replaced = !burst_over;
            return if replaced {
                OpenOutcome::Append(applicable)
            } else {
                OpenOutcome::Replace(applicable)
            };
        }
        if burst_over && !replaced {
            OpenOutcome::NoneReadable
        } else {
            OpenOutcome::Pending
        }
    }
}

/// `position` as displayed: capped at the duration of `track`.
pub(super) fn capped_position(position: Duration, track: Option<&Track>) -> Duration {
    match track {
        Some(track) => clamp_display_position(position, track.duration),
        None => position,
    }
}

/// The audio player and what is currently playing.
pub struct PlaybackState {
    pub player: Option<Player>,
    pub position: Duration,
    pub current_track: Option<Track>,
    /// MPRIS2 D-Bus handle, once the session-bus server has started (see
    /// [`crate::mpris::mpris_stream`]). `None` before `Ready` arrives or if
    /// no session bus is available — media-key integration degrades quietly.
    pub mpris: Option<MprisHandle>,
    /// Volume level captured when the mute shortcut silenced playback, so
    /// unmuting restores it instead of a fixed default. `None` whenever
    /// audio is not muted-by-shortcut.
    pub pre_mute_volume: Option<f32>,
    /// Multi-service scrobbling (ListenBrainz / Last.fm / Libre.fm) state.
    pub scrobble: ScrobbleController,
    pub lyrics: Option<Lyrics>,
    pub lyrics_loading: bool,
    /// The audio output devices of the last scan; `None` before the first.
    pub output_devices: Option<Vec<crate::player::OutputDevice>>,
    /// A device scan is running.
    pub(super) output_devices_scanning: bool,
    /// When the last scan finished (never set in the browser, which has no
    /// devices to scan).
    pub(super) output_devices_at: Option<std::time::Instant>,
    /// Ordering of the reads of files opened from outside the library.
    pub(super) open_files: OpenFilesBatch,
    /// Runtime state of the playback/desktop extras (auto-play RNG,
    /// inhibit lock, notification bookkeeping).
    pub extras: PlaybackExtrasState,
    /// Whether the UI window has focus (see
    /// [`Session::set_window_focused`](super::Session::set_window_focused));
    /// track-change notifications are only shown while it has not.
    pub window_focused: bool,
    /// Whether the user is dragging the seek slider (see
    /// [`Session::set_seeking`](super::Session::set_seeking)); the displayed
    /// position is left alone meanwhile.
    pub seeking: bool,
    /// The launch still has to start playback ("auto-play on launch");
    /// consumed when the library has loaded.
    pub autoplay_pending: bool,
    /// The queue kept between runs (see [`QueueMemory`]).
    pub(super) queue_memory: QueueMemory,
    /// The PCM tap the audio engine writes the visualizer's samples to (and
    /// the MPD capture thread, `player::pw_capture`); it
    /// follows the player across [`Session::recreate_player`](super::Session::recreate_player).
    #[cfg(feature = "visualizer")]
    pub pcm_buffer: Arc<Mutex<crate::player::pcm::PcmBuffer>>,
    /// Whether MPD itself reports `Playing`, mirrored from every applied
    /// status. The MPD capture thread reads it to gate writes made while it
    /// falls back to the default-sink monitor (no MPD stream on the audio
    /// graph yet), so other applications' audio does not drive the
    /// visualizer while MPD is paused or stopped.
    #[cfg(feature = "visualizer")]
    pub mpd_playing: Arc<AtomicBool>,
    /// Whether the UI shows a visualizer that wants audio right now (set via
    /// [`Session::set_visualizer_capture`](super::Session::set_visualizer_capture)).
    /// Gates the MPD PipeWire capture background stream.
    #[cfg(feature = "visualizer")]
    pub capture_wanted: bool,
}

impl PlaybackState {
    /// Whether the player is currently playing.
    pub fn is_playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|p| p.state() == crate::player::PlaybackState::Playing)
    }

    /// Whether the player holds a restored queue that has not started yet:
    /// stopped, but showing its track and position like a paused one (see
    /// [`Player::restore_queue`]).
    pub fn is_parked(&self) -> bool {
        self.player.as_ref().is_some_and(Player::is_parked)
    }

    /// The MPD client, if the active backend is MPD.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn mpd_client(&self) -> Option<super::mpd::Client> {
        let player = self.player.as_ref()?;
        if player.active_backend_type() != ActiveBackend::Mpd {
            return None;
        }
        Some(player.mpd_backend_ref()?.client())
    }

    /// There is no MPD backend in the browser.
    #[cfg(target_arch = "wasm32")]
    pub fn mpd_client(&self) -> Option<super::mpd::Client> {
        None
    }

    /// Makes `track` the current one, from the start.
    pub(super) fn begin_track(&mut self, track: Track) {
        self.current_track = Some(track);
        self.position = Duration::ZERO;
    }

    /// Clears the per-track state (lyrics) when the current track changed. A
    /// lookup still running for the old track is ignored when it ends.
    pub(super) fn reset_for_new_track(&mut self) {
        self.lyrics = None;
        self.lyrics_loading = false;
    }

    /// Starts the track the optimistic MPD backend is waiting to play (see
    /// [`Self::mpd_play`]).
    // The browser build has no MPD client: it is `()` there.
    #[cfg_attr(target_arch = "wasm32", allow(clippy::unit_arg))]
    pub(super) fn mpd_after_play(&mut self) -> Effect<PlaybackEvent> {
        if let Some(player) = &mut self.player
            && let Some(mpd) = player.mpd_backend_mut()
        {
            // The player went on to another source: the server keeps playing
            // until told otherwise (the active client is not MPD's then).
            if mpd.take_stop_pending() {
                return super::mpd::stop(mpd.client());
            }
            if let Some(uri) = mpd.take_play_uri() {
                return self.mpd_play(uri);
            }
        }
        Effect::none()
    }

    /// Sends MPD the command that plays `uri` (see [`super::mpd::play`]).
    fn mpd_play(&self, uri: String) -> Effect<PlaybackEvent> {
        match self.mpd_client() {
            Some(client) => super::mpd::play(client, uri),
            None => Effect::none(),
        }
    }

    /// Looks the current track's lyrics up online; the result arrives as
    /// [`PlaybackEvent::Lyrics`].
    pub fn fetch_lyrics_online(&mut self) -> Effect<PlaybackEvent> {
        let Some(track) = &self.current_track else {
            return Effect::none();
        };
        self.lyrics_loading = true;
        let query = LyricsQuery::from_track(track);
        let source_uri = track.source_uri.clone();
        Effect::future(async move {
            PlaybackEvent::Lyrics {
                source_uri,
                lyrics: LyricsProvider::fetch_online(&query).await,
            }
        })
    }

    /// Creates the audio player (absent when the audio device cannot be
    /// opened) with the persisted master volume applied.
    pub(super) fn new(config: &Config) -> Self {
        #[cfg(feature = "visualizer")]
        let pcm_buffer = Arc::new(Mutex::new(crate::player::pcm::PcmBuffer::new(8192)));
        let player = match Player::new(None) {
            #[allow(unused_mut)]
            Ok(mut p) => {
                // `Player::new` hardcodes 0.8 internally, so without this
                // every launch would ignore the saved level.
                if let Err(e) = p.set_volume(config.volume) {
                    tracing::warn!("Failed to apply saved volume: {e}");
                }
                p.set_fade_secs(config.fade_duration_secs);
                super::preferences::apply_playback_settings(&mut p, config);
                #[cfg(feature = "visualizer")]
                p.set_pcm_buffer(Arc::clone(&pcm_buffer));
                Some(p)
            }
            Err(e) => {
                tracing::error!("Failed to initialize audio player: {e}");
                None
            }
        };
        Self {
            player,
            position: Duration::ZERO,
            current_track: None,
            mpris: None,
            pre_mute_volume: None,
            scrobble: ScrobbleController::new(config),
            lyrics: None,
            lyrics_loading: false,
            output_devices: None,
            output_devices_scanning: false,
            output_devices_at: None,
            open_files: OpenFilesBatch::default(),
            extras: PlaybackExtrasState::default(),
            window_focused: false,
            seeking: false,
            autoplay_pending: config.auto_play_on_launch,
            queue_memory: QueueMemory::new(QueueStore::standard()),
            #[cfg(feature = "visualizer")]
            pcm_buffer,
            #[cfg(feature = "visualizer")]
            mpd_playing: Arc::new(AtomicBool::new(false)),
            #[cfg(feature = "visualizer")]
            capture_wanted: false,
        }
    }
}
