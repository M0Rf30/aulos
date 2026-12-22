// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! A pure, backend-free playback queue model.
//!
//! [`PlayQueue`] owns everything about "what plays next" — the track list
//! in play order, the current position, shuffle state, and repeat mode —
//! with zero knowledge of any actual audio backend. [`super::Player`]
//! drives a real backend based on what this type reports; that split keeps
//! the actually-tricky queue logic (shuffle bookkeeping, repeat-mode edge
//! cases, index adjustment on edits) unit-testable without spinning up any
//! audio device.
//!
//! # Shuffle bookkeeping
//!
//! Three parallel vectors describe the queue:
//! - `unshuffled`: the canonical (never-shuffled) track order — what
//!   turning shuffle back off restores.
//! - `order`: the actual current PLAY order (materialized, so
//!   `Player::queue()` can still hand back a plain slice). Identical
//!   in content and sequence to `unshuffled` whenever `shuffle` is `false`.
//! - `origin`: same length as `order`; `origin[i]` is the index into
//!   `unshuffled` that `order[i]` corresponds to. Lets `set_shuffle(false)`
//!   relocate the current track back into canonical order by position,
//!   with no need to compare `Track`s by value (the type has no
//!   `PartialEq` and duplicate tracks in one queue are legal).
//!
//! `append` extends all three in lockstep (new tracks land at the end of
//! `unshuffled`); `remove` shrinks all three and shifts every `origin`
//! value past the removed canonical index down by one. While shuffle is
//! off, `insert_next` and `move_item` edit `unshuffled` as well (and keep
//! `origin` the identity mapping), so the edit survives a shuffle on/off
//! cycle. While shuffle is on, `insert_next` adds its entries at the end
//! of `unshuffled` and `move_item` only touches `order` + `origin` —
//! reordering the shuffled play sequence shouldn't redefine what
//! "unshuffled" means.

use super::party::Rng;
use crate::config::RepeatMode;
use crate::fl;
use crate::format::format_duration_coarse;
use crate::library::Track;
use std::sync::Arc;
use std::time::Duration;

/// Restart the current track instead of moving to the previous one when
/// more than this much of it has already played — matches the "previous
/// track" convention almost every media player uses.
const RESTART_THRESHOLD: Duration = Duration::from_secs(3);

/// What [`PlayQueue::remove`] did, from the caller's perspective.
#[derive(Debug, Clone)]
pub struct RemoveOutcome {
    /// The track that was removed.
    pub removed: Track,
    /// Whether the removed entry was the currently-playing one.
    pub was_current: bool,
    /// The new current track after the removal (`None` if the queue is
    /// now empty). Only meaningful when `was_current` is `true` — when
    /// it's `false` the currently-playing track didn't change.
    pub new_current: Option<Track>,
}

/// What [`PlayQueue::previous`] wants the caller to do.
#[derive(Debug, Clone)]
// Short-lived return value, consumed immediately — boxing would only add an allocation.
#[allow(clippy::large_enum_variant)]
pub enum PreviousAction {
    /// Seek the current track back to the start rather than changing
    /// tracks (played > 3s in, or at the queue's start with no repeat).
    Restart,
    /// Move to (and play) this track.
    Track(Track),
}

/// An entry taken out of the queue, and where it was.
#[derive(Debug, Clone)]
struct Removed {
    play: usize,
    canonical: usize,
    track: Arc<Track>,
    kind: QueueOrigin,
}

/// What the last removal took out; good while the queue is at `revision`.
#[derive(Debug, Clone)]
struct Undo {
    entries: Vec<Removed>,
    /// Play-order index of the entry that was current, if it was removed.
    current: Option<usize>,
    revision: u64,
}

/// Why a track is in the queue: what the queue sheet groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum QueueOrigin {
    /// Part of the list the queue was started from (an album, a playlist…).
    Context,
    /// Added with "Play next".
    PlayNext,
    /// Added with "Add to queue".
    Added,
}

/// A run of consecutive upcoming entries that share one [`QueueOrigin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueGroup {
    /// What put these entries in the queue.
    pub origin: QueueOrigin,
    /// Play-order index of the first entry.
    pub start: usize,
    /// Number of entries in the run.
    pub len: usize,
    /// The run is the start of the queue replayed after its end under
    /// [`RepeatMode::All`]: every entry before the current one, as one run
    /// (`origin` is then the first entry's).
    pub wrapped: bool,
}

/// A queue taken apart, to save it and to rebuild it with
/// [`PlayQueue::restore`].
#[derive(Debug, Clone)]
pub struct QueueParts {
    /// The tracks in canonical (never-shuffled) order.
    pub tracks: Vec<Arc<Track>>,
    /// Why each of `tracks` is queued.
    pub kinds: Vec<QueueOrigin>,
    /// The play order: `order[i]` is the index into `tracks` of the `i`-th
    /// track to play.
    pub order: Vec<usize>,
    /// The current position in play order.
    pub index: usize,
    /// Whether `order` is a shuffle (otherwise it is `0..tracks.len()`).
    pub shuffled: bool,
    /// See [`PlayQueue`]'s context label.
    pub context_label: Option<String>,
}

/// A pure, backend-free playback queue: tracks in play order, the current
/// position, shuffle state (with the pre-shuffle order preserved for
/// un-shuffling), and repeat mode.
#[derive(Debug, Clone)]
pub struct PlayQueue {
    /// Shared with the library: queueing the whole library is a pointer copy per entry,
    /// not a deep copy of every tag string.
    unshuffled: Vec<Arc<Track>>,
    order: Vec<Arc<Track>>,
    /// `origin[i]` = index into `unshuffled` that `order[i]` came from.
    origin: Vec<usize>,
    /// `kinds[c]` = why `unshuffled[c]` is queued; same length as
    /// `unshuffled`, looked up through `origin` for play order.
    kinds: Vec<QueueOrigin>,
    /// Album name shared by every [`QueueOrigin::Context`] entry the queue
    /// was started with (`None` when they come from several albums).
    context_label: Option<String>,
    index: usize,
    shuffle: bool,
    repeat: RepeatMode,
    rng: Rng,
    /// Bumped by every edit of the entries, their order or the shuffle mode
    /// (not by moving along the queue), so a caller can tell cheaply whether
    /// the queue changed since it last looked (see [`Self::revision`]).
    revision: u64,
    undo: Option<Undo>,
}

impl Default for PlayQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayQueue {
    /// An empty queue with shuffle off and no repeat.
    pub fn new() -> Self {
        Self {
            unshuffled: Vec::new(),
            order: Vec::new(),
            origin: Vec::new(),
            kinds: Vec::new(),
            context_label: None,
            index: 0,
            shuffle: false,
            repeat: RepeatMode::None,
            rng: Rng::seeded(),
            revision: 0,
            undo: None,
        }
    }

    // -- Accessors --

    /// Whether the queue holds no tracks.
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Number of tracks in the queue (play order length == canonical
    /// length, always).
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Current position in PLAY order.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The currently-playing (or about-to-play) track.
    pub fn current(&self) -> Option<&Track> {
        self.order.get(self.index).map(|t| &**t)
    }

    /// The full queue in PLAY order (shuffle already applied).
    pub fn order(&self) -> &[Arc<Track>] {
        &self.order
    }

    /// Track at a given PLAY-order position.
    pub fn get(&self, play_idx: usize) -> Option<&Track> {
        self.order.get(play_idx).map(|t| &**t)
    }

    /// Whether shuffle is currently enabled.
    pub fn shuffle_enabled(&self) -> bool {
        self.shuffle
    }

    /// Why the entry at PLAY-order position `play_idx` is queued.
    pub fn origin_of(&self, play_idx: usize) -> Option<QueueOrigin> {
        let canonical = *self.origin.get(play_idx)?;
        self.kinds.get(canonical).copied()
    }

    /// The album the queue was started from, when all its starting tracks
    /// share one.
    pub fn context_label(&self) -> Option<&str> {
        self.context_label.as_deref()
    }

    /// The entries after the current one, split into runs of equal origin
    /// (in play order, so "Play next" items sit before the rest of the
    /// album and "Add to queue" items after it). Under [`RepeatMode::All`]
    /// the entries before the current one follow as one `wrapped` run, since
    /// they play again once the queue loops.
    pub fn upcoming_groups(&self) -> Vec<QueueGroup> {
        let mut groups: Vec<QueueGroup> = Vec::new();
        for idx in (self.index + 1)..self.order.len() {
            let Some(origin) = self.origin_of(idx) else {
                continue;
            };
            match groups.last_mut() {
                Some(g) if g.origin == origin => g.len += 1,
                _ => groups.push(QueueGroup {
                    origin,
                    start: idx,
                    len: 1,
                    wrapped: false,
                }),
            }
        }
        if self.repeat == RepeatMode::All
            && self.index > 0
            && let Some(origin) = self.origin_of(0)
        {
            groups.push(QueueGroup {
                origin,
                start: 0,
                len: self.index,
                wrapped: true,
            });
        }
        groups
    }

    /// Current repeat mode.
    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    /// Whether an explicit "Next" has anywhere to go (used for MPRIS
    /// `can_go_next` and to gray out the transport button).
    pub fn has_next(&self) -> bool {
        if self.order.is_empty() {
            return false;
        }
        self.index + 1 < self.order.len() || self.repeat != RepeatMode::None
    }

    /// Whether "Previous" has anywhere to go — with the 3s-restart rule,
    /// this is just "is there a current track at all".
    pub fn has_previous(&self) -> bool {
        !self.order.is_empty()
    }

    /// A counter that changes whenever the queue's entries, order or shuffle
    /// mode do; two equal readings mean the same queue. The current position
    /// moves without it (see [`Self::index`]): saving it must not mean
    /// rewriting every entry.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The queue as [`QueueParts`], for saving it.
    pub fn parts(&self) -> QueueParts {
        QueueParts {
            tracks: self.unshuffled.clone(),
            kinds: self.kinds.clone(),
            order: self.origin.clone(),
            index: self.index,
            shuffled: self.shuffle,
            context_label: self.context_label.clone(),
        }
    }

    /// Replaces the queue with `parts` (see [`Self::parts`]), keeping the
    /// queue's own shuffle and repeat mode: a saved shuffled order is used
    /// only while shuffle is on, otherwise the canonical order is restored
    /// with the same track current; a saved plain order under shuffle is
    /// shuffled around the current track. Returns `false`, leaving the queue
    /// as it was, when `parts` is inconsistent (lengths differ, `order` is
    /// not a permutation, `index` is out of range) or empty.
    pub fn restore(&mut self, parts: QueueParts) -> bool {
        let QueueParts {
            tracks,
            kinds,
            order,
            index,
            shuffled,
            context_label,
        } = parts;
        let len = tracks.len();
        if len == 0 || kinds.len() != len || order.len() != len || index >= len {
            return false;
        }
        let mut seen = vec![false; len];
        for &canonical in &order {
            match seen.get_mut(canonical) {
                Some(slot) if !*slot => *slot = true,
                _ => return false,
            }
        }
        self.revision += 1;
        self.context_label = context_label;
        self.kinds = kinds;
        if shuffled == self.shuffle {
            self.order = order.iter().map(|&c| Arc::clone(&tracks[c])).collect();
            self.origin = order;
            self.index = index;
            self.unshuffled = tracks;
        } else {
            // Canonical order, with the track that was current still current.
            self.index = if shuffled { order[index] } else { index };
            self.order = tracks.clone();
            self.unshuffled = tracks;
            self.origin = (0..len).collect();
            if self.shuffle {
                self.reshuffle_pinning_current();
            }
        }
        true
    }

    // -- Mutating: replace / add / remove / reorder --

    /// Apply `f` to every queued track whose provider is `provider_id` and
    /// whose key is `track_id`, in both play and unshuffled order, so an
    /// edit (a rating, a favourite) survives moving back and forth through
    /// the queue.
    pub fn update_tracks(
        &mut self,
        provider_id: &str,
        track_id: &str,
        mut f: impl FnMut(&mut Track),
    ) {
        let mut touched = false;
        for track in &mut self.unshuffled {
            if &*track.provider_id == provider_id && track.has_key(track_id) {
                f(Arc::make_mut(track));
                touched = true;
            }
        }
        if touched {
            self.share_canonical_entries();
        }
    }

    /// Replaces entries by the track `lookup` returns for them (`None`:
    /// keep). The library's rescan or a tag edit hands the queue the fresh
    /// copy, so Previous/Next do not bring back stale tags.
    pub fn refresh_tracks(&mut self, mut lookup: impl FnMut(&Track) -> Option<Arc<Track>>) {
        let mut touched = false;
        for track in &mut self.unshuffled {
            if let Some(fresh) = lookup(track)
                && !Arc::ptr_eq(&fresh, track)
            {
                *track = fresh;
                touched = true;
            }
        }
        if touched {
            self.share_canonical_entries();
        }
    }

    /// Points every play-order entry at its canonical track again, so the
    /// two lists share one allocation per track after an edit of either.
    fn share_canonical_entries(&mut self) {
        for (slot, &canonical) in self.order.iter_mut().zip(&self.origin) {
            *slot = Arc::clone(&self.unshuffled[canonical]);
        }
    }

    /// Replace the queue with `tracks`, positioned at `start` (clamped to
    /// the last valid index). If shuffle is currently enabled, the new
    /// queue is immediately shuffled with the `start` entry pinned as the
    /// current one.
    pub fn set(&mut self, tracks: Vec<impl Into<Arc<Track>>>, start: usize) {
        self.revision += 1;
        let tracks: Vec<Arc<Track>> = tracks.into_iter().map(Into::into).collect();
        self.context_label = common_album(&tracks);
        self.kinds = vec![QueueOrigin::Context; tracks.len()];
        self.unshuffled = tracks.clone();
        self.order = tracks;
        self.origin = (0..self.order.len()).collect();
        self.index = 0;
        if self.order.is_empty() {
            return;
        }
        self.index = start.min(self.order.len() - 1);
        if self.shuffle {
            self.reshuffle_pinning_current();
        }
    }

    /// Append tracks to the end of the queue (both play order and
    /// canonical order — appending has one unambiguous meaning regardless
    /// of shuffle state).
    pub fn append(&mut self, new: Vec<impl Into<Arc<Track>>>) {
        self.revision += 1;
        let new: Vec<Arc<Track>> = new.into_iter().map(Into::into).collect();
        if new.is_empty() {
            return;
        }
        let base = self.unshuffled.len();
        self.unshuffled.extend(new.iter().cloned());
        self.kinds
            .extend(std::iter::repeat_n(QueueOrigin::Added, new.len()));
        self.origin.extend(base..base + new.len());
        self.order.extend(new);
    }

    /// Insert tracks right after the currently-playing entry in PLAY
    /// order. Falls back to [`Self::append`] when the queue is empty (no
    /// "current" to insert after).
    pub fn insert_next(&mut self, new: Vec<impl Into<Arc<Track>>>) {
        self.revision += 1;
        let new: Vec<Arc<Track>> = new.into_iter().map(Into::into).collect();
        if new.is_empty() {
            return;
        }
        if self.order.is_empty() {
            return self.append(new);
        }
        let insert_at = self.index + 1;
        if !self.shuffle {
            // Play order is the canonical order: insert into both so the
            // entries keep their place after a shuffle on/off cycle.
            let count = new.len();
            self.unshuffled
                .splice(insert_at..insert_at, new.iter().cloned());
            self.kinds.splice(
                insert_at..insert_at,
                std::iter::repeat_n(QueueOrigin::PlayNext, count),
            );
            self.order.splice(insert_at..insert_at, new);
            self.origin = (0..self.order.len()).collect();
            return;
        }
        let base = self.unshuffled.len();
        self.unshuffled.extend(new.iter().cloned());
        self.kinds
            .extend(std::iter::repeat_n(QueueOrigin::PlayNext, new.len()));
        let origins: Vec<usize> = (base..base + new.len()).collect();
        self.order.splice(insert_at..insert_at, new);
        self.origin.splice(insert_at..insert_at, origins);
    }

    /// Remove the entry at PLAY-order index `play_idx`. Returns `None` if
    /// out of bounds.
    pub fn remove(&mut self, play_idx: usize) -> Option<RemoveOutcome> {
        self.revision += 1;
        if play_idx >= self.order.len() {
            return None;
        }
        let was_current = play_idx == self.index;
        let track = self.order.remove(play_idx);
        let canonical_idx = self.origin.remove(play_idx);
        self.unshuffled.remove(canonical_idx);
        let kind = self.kinds.remove(canonical_idx);
        self.undo = Some(Undo {
            entries: vec![Removed {
                play: play_idx,
                canonical: canonical_idx,
                track: Arc::clone(&track),
                kind,
            }],
            current: was_current.then_some(play_idx),
            revision: self.revision,
        });
        let removed = Arc::unwrap_or_clone(track);
        for o in &mut self.origin {
            if *o > canonical_idx {
                *o -= 1;
            }
        }
        if self.order.is_empty() {
            self.index = 0;
        } else if play_idx < self.index {
            self.index -= 1;
        } else if was_current && self.index >= self.order.len() {
            // The last entry was playing: this is the end of the queue, so
            // behave like an explicit `advance` there — rewind to the top,
            // which only keeps playing when a repeat mode is set.
            self.index = 0;
            if self.repeat == RepeatMode::None {
                return Some(RemoveOutcome {
                    removed,
                    was_current,
                    new_current: None,
                });
            }
        }
        let new_current = self.order.get(self.index).map(|t| Track::clone(t));
        Some(RemoveOutcome {
            removed,
            was_current,
            new_current,
        })
    }

    /// Move a PLAY-order entry from one position to another, adjusting
    /// the current index so it keeps pointing at the same *track* (not
    /// the same numeric slot) when the move crosses it.
    pub fn move_item(&mut self, from: usize, to: usize) {
        self.revision += 1;
        let len = self.order.len();
        if from == to || from >= len || to >= len {
            return;
        }
        let track = self.order.remove(from);
        self.order.insert(to, track);
        if self.shuffle {
            let origin = self.origin.remove(from);
            self.origin.insert(to, origin);
        } else {
            // Play order is the canonical order: move it there too (and
            // its kind) so the reorder survives a shuffle on/off cycle.
            // `origin` stays the identity mapping.
            let track = self.unshuffled.remove(from);
            self.unshuffled.insert(to, track);
            let kind = self.kinds.remove(from);
            self.kinds.insert(to, kind);
        }
        self.index = if self.index == from {
            to
        } else if from < self.index && to >= self.index {
            self.index - 1
        } else if from > self.index && to <= self.index {
            self.index + 1
        } else {
            self.index
        };
    }

    /// Drop every entry except the currently-playing one (which becomes
    /// the sole, canonical entry at index 0).
    pub fn clear_upcoming(&mut self) {
        self.revision += 1;
        self.undo = None;
        if self.order.is_empty() {
            return;
        }
        if self.order.len() > 1 {
            let entries = (0..self.order.len())
                .filter(|&play| play != self.index)
                .map(|play| Removed {
                    play,
                    canonical: self.origin[play],
                    track: Arc::clone(&self.order[play]),
                    kind: self.kinds[self.origin[play]],
                })
                .collect();
            self.undo = Some(Undo {
                entries,
                current: None,
                revision: self.revision,
            });
        }
        let current = self.order[self.index].clone();
        self.unshuffled = vec![current.clone()];
        self.order = vec![current];
        self.origin = vec![0];
        self.kinds = vec![QueueOrigin::Context];
        self.index = 0;
    }

    /// Whether [`Self::undo_removal`] has something to put back: the queue
    /// was not edited since the last removal.
    pub fn can_undo_removal(&self) -> bool {
        self.undo
            .as_ref()
            .is_some_and(|u| u.revision == self.revision)
    }

    /// Puts what the last [`Self::remove`] or [`Self::clear_upcoming`] took
    /// out back where it was; the current entry stays current. `None` when
    /// there is nothing to put back, else the play-order index of the
    /// restored entry that was current when it was removed, if any.
    pub fn undo_removal(&mut self) -> Option<Option<usize>> {
        if !self.can_undo_removal() {
            return None;
        }
        let Undo {
            mut entries,
            current,
            ..
        } = self.undo.take()?;
        let was_empty = self.order.is_empty();
        // Ascending, so each insertion index is already the final one.
        entries.sort_unstable_by_key(|e| e.canonical);
        for e in &entries {
            for o in &mut self.origin {
                if *o >= e.canonical {
                    *o += 1;
                }
            }
            self.unshuffled.insert(e.canonical, Arc::clone(&e.track));
            self.kinds.insert(e.canonical, e.kind);
        }
        entries.sort_unstable_by_key(|e| e.play);
        for e in entries {
            self.order.insert(e.play, e.track);
            self.origin.insert(e.play, e.canonical);
            if !was_empty && e.play <= self.index {
                self.index += 1;
            }
        }
        self.revision += 1;
        Some(current)
    }

    /// Gives up the pending [`Self::undo_removal`].
    pub fn forget_removal(&mut self) {
        self.undo = None;
    }

    /// Jump to a PLAY-order position directly (no reordering). Returns
    /// `false` if out of bounds.
    pub fn jump(&mut self, play_idx: usize) -> bool {
        if play_idx >= self.order.len() {
            return false;
        }
        self.index = play_idx;
        true
    }

    // -- Transport --

    /// Advance the queue. `auto == true` means "the track ended on its
    /// own"; `auto == false` means "the user/MPRIS explicitly asked for
    /// the next track". The distinction only matters for
    /// [`RepeatMode::One`]: it replays the same track only on a natural
    /// end, never on an explicit Next.
    ///
    /// At the end of the queue: [`RepeatMode::All`] (and, for an explicit
    /// Next past a repeat-one track, anything other than `None`) wraps to
    /// the start; [`RepeatMode::None`] returns `None` and rewinds the
    /// index to `0` so a later resume restarts the queue from the top.
    pub fn advance(&mut self, auto: bool) -> Option<Track> {
        if self.order.is_empty() {
            return None;
        }
        if auto && self.repeat == RepeatMode::One {
            return self.order.get(self.index).map(|t| Track::clone(t));
        }
        let len = self.order.len();
        if self.index + 1 < len {
            self.index += 1;
            return self.order.get(self.index).map(|t| Track::clone(t));
        }
        self.index = 0;
        if self.repeat == RepeatMode::None {
            None
        } else {
            self.order.first().map(|t| Track::clone(t))
        }
    }

    /// What [`Self::advance`] with `auto = true` *would* return, without
    /// mutating anything — used to gapless pre-queue the predicted next
    /// track.
    pub fn peek_next_auto(&self) -> Option<&Track> {
        if self.order.is_empty() {
            return None;
        }
        if self.repeat == RepeatMode::One {
            return self.order.get(self.index).map(|t| &**t);
        }
        let len = self.order.len();
        if self.index + 1 < len {
            self.order.get(self.index + 1).map(|t| &**t)
        } else if self.repeat == RepeatMode::None {
            None
        } else {
            self.order.first().map(|t| &**t)
        }
    }

    /// "Previous" with the standard 3-second restart rule: past
    /// `RESTART_THRESHOLD` into the current track, restart it in place
    /// rather than changing tracks. At the very start of the queue with
    /// no wraparound repeat, restart too (there's nothing "before" the
    /// first track).
    pub fn previous(&mut self, position: Duration) -> Option<PreviousAction> {
        if self.order.is_empty() {
            return None;
        }
        if position > RESTART_THRESHOLD {
            return Some(PreviousAction::Restart);
        }
        if self.index == 0 {
            return if self.repeat == RepeatMode::All && self.order.len() > 1 {
                self.index = self.order.len() - 1;
                self.order
                    .get(self.index)
                    .map(|t| PreviousAction::Track(Track::clone(t)))
            } else {
                Some(PreviousAction::Restart)
            };
        }
        self.index -= 1;
        self.order
            .get(self.index)
            .map(|t| PreviousAction::Track(Track::clone(t)))
    }

    // -- Shuffle / repeat toggles --

    /// Enable/disable shuffle. Turning it on reshuffles the entries other
    /// than the current one (Fisher-Yates), pinning the current track at
    /// PLAY-order position 0. Turning it off restores the canonical order
    /// and relocates the current track back to its original position.
    pub fn set_shuffle(&mut self, enabled: bool) {
        self.revision += 1;
        if self.shuffle == enabled {
            return;
        }
        self.shuffle = enabled;
        if self.order.is_empty() {
            return;
        }
        if enabled {
            self.reshuffle_pinning_current();
        } else {
            let canonical_idx = self.origin[self.index];
            self.order = self.unshuffled.clone();
            self.origin = (0..self.order.len()).collect();
            self.index = canonical_idx;
        }
    }

    /// Change the repeat mode. Takes effect starting at the next
    /// `advance`/`peek_next_auto`/`previous` call.
    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    /// Reshuffle `order`/`origin` in place, keeping whatever is currently
    /// at `self.index` pinned at position 0.
    fn reshuffle_pinning_current(&mut self) {
        let len = self.order.len();
        if len == 0 {
            self.index = 0;
            return;
        }
        self.order.swap(0, self.index);
        self.origin.swap(0, self.index);
        fisher_yates_range(&mut self.order, &mut self.origin, 1, len, &mut self.rng);
        self.index = 0;
    }
}

/// The album every non-empty-album track of `tracks` shares, if any.
fn common_album(tracks: &[Arc<Track>]) -> Option<String> {
    let first = tracks.first()?.album.as_str();
    (!first.is_empty() && tracks.iter().all(|t| t.album == first)).then(|| first.to_owned())
}

/// Fisher-Yates shuffle of the half-open range `[lo, hi)`, applied in
/// lockstep to two same-length slices (keeps `order`/`origin` in sync).
fn fisher_yates_range<T, U>(a: &mut [T], b: &mut [U], lo: usize, hi: usize, rng: &mut Rng) {
    if hi <= lo + 1 || hi > a.len() || hi > b.len() {
        return;
    }
    for i in (lo + 1..hi).rev() {
        let span = i - lo + 1;
        let j = lo + rng.below(span);
        a.swap(i, j);
        b.swap(i, j);
    }
}

/// How many already-played entries stay visible above the current one, for
/// context (like "recently played").
const LOOKBACK: usize = 10;
/// How many upcoming entries render at most below the current one.
const MAX_UPCOMING: usize = 200;

/// The `[start, end)` slice of a `queue_len`-long queue to actually render
/// around `current` — never the whole queue (it can be the entire library).
#[must_use]
pub fn visible_window(queue_len: usize, current: usize) -> std::ops::Range<usize> {
    if queue_len == 0 {
        return 0..0;
    }
    let current = current.min(queue_len - 1);
    let start = current.saturating_sub(LOOKBACK);
    let end = (current + 1 + MAX_UPCOMING).min(queue_len);
    start..end
}

/// Localized "Up next · N tracks · duration" section label.
#[must_use]
pub fn up_next_label(count: usize, duration: Duration) -> String {
    let duration = format_duration_coarse(duration.as_secs());
    if count == 1 {
        fl!(
            "queue-up-next-one",
            count = count.to_string(),
            duration = duration
        )
    } else {
        fl!(
            "queue-up-next-other",
            count = count.to_string(),
            duration = duration
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn track(id: i64) -> Track {
        Track {
            id,
            path: PathBuf::from(format!("/music/{id}.flac")),
            title: format!("Track {id}"),
            artist: "Artist".into(),
            album_artist: "Artist".into(),
            album: "Album".into(),
            genre: String::new(),
            track_number: id as u32,
            disc_number: 1,
            year: 2020,
            duration: Duration::from_secs(200),
            bitrate: 320,
            sample_rate: 44100,
            provider_id: "local".into(),
            source_uri: format!("/music/{id}.flac"),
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

    fn tracks(ids: &[i64]) -> Vec<Track> {
        ids.iter().map(|&id| track(id)).collect()
    }

    fn ids(q: &PlayQueue) -> Vec<i64> {
        q.order().iter().map(|t| t.id).collect()
    }

    // -- sharing with the library --

    /// Queueing library tracks shares them (no deep copy of the tags), and an in-queue edit
    /// leaves the library's copy alone.
    #[test]
    fn queued_library_tracks_are_shared_until_edited() {
        let library: Vec<Arc<Track>> = (1..=3).map(|id| Arc::new(track(id))).collect();
        let mut q = PlayQueue::new();
        q.set(library.clone(), 0);
        assert!(
            q.order()
                .iter()
                .zip(&library)
                .all(|(queued, lib)| Arc::ptr_eq(queued, lib))
        );
        let key = library[1].id.to_string();
        q.update_tracks("local", &key, |t| t.rating = Some(5));
        assert_eq!(q.get(1).and_then(|t| t.rating), Some(5));
        assert_eq!(library[1].rating, None);
        assert!(Arc::ptr_eq(&q.order()[0], &library[0]));
    }

    // -- in-place updates --

    /// Issue #38: a rating given while playing must still be there after
    /// Next then Previous, shuffled or not.
    #[test]
    fn updated_tracks_keep_their_edit_when_revisited() {
        for shuffle in [false, true] {
            let mut q = PlayQueue::new();
            q.set_shuffle(shuffle);
            q.set((1..=4).map(track).collect(), 0);
            let rated = q.current().unwrap().id.to_string();
            q.update_tracks("local", &rated, |t| t.rating = Some(4));
            q.update_tracks("other", &rated, |t| t.rating = Some(1));

            q.advance(false).unwrap();
            let Some(PreviousAction::Track(back)) = q.previous(Duration::ZERO) else {
                panic!("Previous goes back a track");
            };
            assert_eq!(back.id.to_string(), rated);
            assert_eq!(back.rating, Some(4), "shuffle={shuffle}");
            q.set_shuffle(!shuffle);
            let copies = q.order().iter().filter(|t| t.id.to_string() == rated);
            assert!(copies.into_iter().all(|t| t.rating == Some(4)));
            assert!(q.order().iter().filter(|t| t.rating.is_some()).count() == 1);
        }
    }

    // -- empty queue --

    #[test]
    fn empty_queue_is_inert() {
        let mut q = PlayQueue::new();
        assert!(q.is_empty());
        assert_eq!(q.len(), 0);
        assert!(q.current().is_none());
        assert!(!q.has_next());
        assert!(!q.has_previous());
        assert!(q.advance(true).is_none());
        assert!(q.advance(false).is_none());
        assert!(q.peek_next_auto().is_none());
        assert!(q.previous(Duration::ZERO).is_none());
        assert!(q.remove(0).is_none());
        assert!(!q.jump(0));
        q.move_item(0, 1); // no-op, must not panic
        q.clear_upcoming(); // no-op, must not panic
    }

    #[test]
    fn set_on_empty_queue_then_populate() {
        let mut q = PlayQueue::new();
        q.set(Vec::<Track>::new(), 0);
        assert!(q.is_empty());
        q.append(tracks(&[1]));
        assert_eq!(ids(&q), vec![1]);
        assert_eq!(q.current().unwrap().id, 1);
    }

    // -- basic set / single item --

    #[test]
    fn set_clamps_start_index() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 99);
        assert_eq!(q.index(), 2);
        assert_eq!(q.current().unwrap().id, 3);
    }

    #[test]
    fn single_item_repeat_none_stops_on_natural_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1]), 0);
        q.set_repeat(RepeatMode::None);
        assert!(!q.has_next());
        assert!(q.peek_next_auto().is_none());
        assert!(q.advance(true).is_none());
        // Index rewound to the start so a later resume restarts cleanly.
        assert_eq!(q.index(), 0);
        assert_eq!(q.current().unwrap().id, 1);
    }

    #[test]
    fn single_item_repeat_all_wraps_to_itself() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1]), 0);
        q.set_repeat(RepeatMode::All);
        assert!(q.has_next());
        assert_eq!(q.peek_next_auto().unwrap().id, 1);
        assert_eq!(q.advance(true).unwrap().id, 1);
        assert_eq!(q.index(), 0);
    }

    // -- repeat modes on a multi-track queue --

    #[test]
    fn repeat_none_explicit_next_stops_at_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2); // already at the last entry
        q.set_repeat(RepeatMode::None);
        assert!(!q.has_next());
        assert!(q.advance(false).is_none());
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn repeat_all_wraps_at_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2);
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.advance(true).unwrap().id, 1);
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn repeat_one_replays_only_on_natural_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.set_repeat(RepeatMode::One);
        // Natural end: stays on the same track.
        assert_eq!(q.advance(true).unwrap().id, 1);
        assert_eq!(q.index(), 0);
        assert_eq!(q.peek_next_auto().unwrap().id, 1);
        // Explicit Next: still advances normally.
        assert_eq!(q.advance(false).unwrap().id, 2);
        assert_eq!(q.index(), 1);
    }

    #[test]
    fn repeat_one_explicit_next_wraps_past_true_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2);
        q.set_repeat(RepeatMode::One);
        // At the true end, an explicit Next still has somewhere to go
        // (repeat != None), so it wraps rather than stopping dead.
        assert_eq!(q.advance(false).unwrap().id, 1);
        assert_eq!(q.index(), 0);
    }

    // -- previous / restart rule --

    #[test]
    fn previous_restarts_past_threshold() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 1);
        assert!(matches!(
            q.previous(Duration::from_secs(4)),
            Some(PreviousAction::Restart)
        ));
        assert_eq!(q.index(), 1); // unchanged
    }

    #[test]
    fn previous_moves_back_within_threshold() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2);
        match q.previous(Duration::from_secs(1)) {
            Some(PreviousAction::Track(t)) => assert_eq!(t.id, 2),
            other => panic!("expected Track(2), got {other:?}"),
        }
        assert_eq!(q.index(), 1);
    }

    #[test]
    fn previous_at_start_without_repeat_restarts() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        assert!(matches!(
            q.previous(Duration::from_secs(1)),
            Some(PreviousAction::Restart)
        ));
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn previous_at_start_with_repeat_all_wraps() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.set_repeat(RepeatMode::All);
        match q.previous(Duration::from_secs(1)) {
            Some(PreviousAction::Track(t)) => assert_eq!(t.id, 3),
            other => panic!("expected Track(3), got {other:?}"),
        }
        assert_eq!(q.index(), 2);
    }

    // -- jump --

    #[test]
    fn jump_valid_and_invalid() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        assert!(q.jump(2));
        assert_eq!(q.index(), 2);
        assert!(!q.jump(10));
        assert_eq!(q.index(), 2); // unchanged on failure
    }

    // -- remove --

    #[test]
    fn remove_before_current_shifts_index() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 2); // current = id 3
        let outcome = q.remove(0).unwrap();
        assert_eq!(outcome.removed.id, 1);
        assert!(!outcome.was_current);
        assert_eq!(q.index(), 1);
        assert_eq!(q.current().unwrap().id, 3);
    }

    #[test]
    fn remove_after_current_leaves_index() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 1); // current = id 2
        let outcome = q.remove(3).unwrap();
        assert_eq!(outcome.removed.id, 4);
        assert!(!outcome.was_current);
        assert_eq!(q.index(), 1);
        assert_eq!(q.current().unwrap().id, 2);
    }

    #[test]
    fn remove_current_middle_slides_next_into_place() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 1); // current = id 2
        let outcome = q.remove(1).unwrap();
        assert!(outcome.was_current);
        assert_eq!(outcome.new_current.as_ref().unwrap().id, 3);
        assert_eq!(q.current().unwrap().id, 3);
    }

    #[test]
    fn remove_current_last_ends_the_queue_without_repeat() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2); // current = id 3, last entry
        let outcome = q.remove(2).unwrap();
        assert!(outcome.was_current);
        assert!(outcome.new_current.is_none());
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn remove_current_last_wraps_with_repeat_all() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 2);
        q.set_repeat(RepeatMode::All);
        let outcome = q.remove(2).unwrap();
        assert_eq!(outcome.new_current.as_ref().unwrap().id, 1);
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn reorder_with_shuffle_off_survives_shuffle_cycle() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 0);
        q.move_item(3, 1);
        assert_eq!(ids(&q), [1, 4, 2, 3]);
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(ids(&q), [1, 4, 2, 3]);
    }

    #[test]
    fn play_next_with_shuffle_off_survives_shuffle_cycle() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.insert_next(tracks(&[9]));
        assert_eq!(ids(&q), [1, 9, 2, 3]);
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(ids(&q), [1, 9, 2, 3]);
        assert_eq!(q.origin_of(1), Some(QueueOrigin::PlayNext));
    }

    #[test]
    fn remove_only_item_empties_queue() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1]), 0);
        let outcome = q.remove(0).unwrap();
        assert!(outcome.was_current);
        assert!(outcome.new_current.is_none());
        assert!(q.is_empty());
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn remove_out_of_bounds_is_none() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2]), 0);
        assert!(q.remove(5).is_none());
    }

    // -- move --

    #[test]
    fn move_current_item_follows_it() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 1); // current = id 2
        q.move_item(1, 3);
        assert_eq!(q.index(), 3);
        assert_eq!(q.current().unwrap().id, 2);
        assert_eq!(ids(&q), vec![1, 3, 4, 2]);
    }

    #[test]
    fn move_across_current_forward_shifts_index_back() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 2); // current = id 3, index 2
        q.move_item(0, 3); // move id 1 from front to back, crossing current
        assert_eq!(q.index(), 1);
        assert_eq!(q.current().unwrap().id, 3);
    }

    #[test]
    fn move_across_current_backward_shifts_index_forward() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 1); // current = id 2, index 1
        q.move_item(3, 0); // move id 4 from back to front, crossing current
        assert_eq!(q.index(), 2);
        assert_eq!(q.current().unwrap().id, 2);
    }

    #[test]
    fn move_noop_out_of_bounds() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.move_item(0, 0);
        q.move_item(0, 99);
        assert_eq!(ids(&q), vec![1, 2, 3]);
    }

    // -- append / insert_next / clear_upcoming --

    #[test]
    fn append_adds_to_end_regardless_of_current() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2]), 0);
        q.append(tracks(&[3, 4]));
        assert_eq!(ids(&q), vec![1, 2, 3, 4]);
        assert_eq!(q.index(), 0);
    }

    #[test]
    fn insert_next_lands_right_after_current() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.insert_next(tracks(&[10, 11]));
        assert_eq!(ids(&q), vec![1, 10, 11, 2, 3]);
        assert_eq!(q.current().unwrap().id, 1);
    }

    #[test]
    fn insert_next_on_empty_queue_falls_back_to_append() {
        let mut q = PlayQueue::new();
        q.insert_next(tracks(&[1, 2]));
        assert_eq!(ids(&q), vec![1, 2]);
    }

    #[test]
    fn clear_upcoming_keeps_only_current() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 2); // current = id 3
        q.clear_upcoming();
        assert_eq!(ids(&q), vec![3]);
        assert_eq!(q.index(), 0);
        assert_eq!(q.current().unwrap().id, 3);
    }

    // -- shuffle --

    #[test]
    fn shuffle_pins_current_at_front_and_preserves_multiset() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4, 5]), 2); // current = id 3
        q.set_shuffle(true);
        assert_eq!(q.index(), 0);
        assert_eq!(q.current().unwrap().id, 3);
        let mut got = ids(&q);
        got.sort_unstable();
        assert_eq!(got, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn unshuffle_restores_original_order_and_current() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4, 5]), 2); // current = id 3, index 2
        q.set_shuffle(true);
        q.set_shuffle(false);
        assert_eq!(ids(&q), vec![1, 2, 3, 4, 5]);
        assert_eq!(q.index(), 2);
        assert_eq!(q.current().unwrap().id, 3);
    }

    #[test]
    fn shuffle_toggle_is_idempotent_when_already_in_that_state() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 1);
        q.set_shuffle(false); // already off — no-op
        assert_eq!(ids(&q), vec![1, 2, 3]);
        assert_eq!(q.index(), 1);
    }

    #[test]
    fn set_while_shuffled_pins_the_given_start() {
        let mut q = PlayQueue::new();
        q.set_shuffle(true);
        q.set(tracks(&[1, 2, 3, 4]), 3); // current = id 4
        assert_eq!(q.index(), 0);
        assert_eq!(q.current().unwrap().id, 4);
        let mut got = ids(&q);
        got.sort_unstable();
        assert_eq!(got, vec![1, 2, 3, 4]);
    }

    #[test]
    fn shuffle_survives_a_queue_edit_and_unshuffle_still_recovers_canonical_order() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 0);
        q.set_shuffle(true);
        q.append(tracks(&[5]));
        // Newly appended track must be reachable and present exactly once.
        let mut got = ids(&q);
        got.sort_unstable();
        assert_eq!(got, vec![1, 2, 3, 4, 5]);
        q.set_shuffle(false);
        // Canonical order: original four, then the appended one at the end.
        assert_eq!(ids(&q), vec![1, 2, 3, 4, 5]);
    }

    // -- has_next / has_previous --

    #[test]
    fn has_next_reflects_repeat_mode_at_end() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2]), 1); // at the last entry
        q.set_repeat(RepeatMode::None);
        assert!(!q.has_next());
        q.set_repeat(RepeatMode::All);
        assert!(q.has_next());
        q.set_repeat(RepeatMode::One);
        assert!(q.has_next());
    }

    #[test]
    fn has_previous_true_whenever_nonempty() {
        let mut q = PlayQueue::new();
        assert!(!q.has_previous());
        q.set(tracks(&[1]), 0);
        assert!(q.has_previous());
    }

    #[test]
    fn empty_queue_yields_empty_window() {
        assert_eq!(visible_window(0, 0), 0..0);
    }

    #[test]
    fn small_queue_window_covers_the_whole_queue() {
        assert_eq!(visible_window(5, 2), 0..5);
    }

    #[test]
    fn window_clamps_lookback_at_the_start() {
        // current=3, lookback=10 -> start would be negative; clamps to 0.
        assert_eq!(visible_window(500, 3), 0..204);
    }

    #[test]
    fn window_clamps_upcoming_at_the_end() {
        // current near the end: end can't exceed queue_len.
        assert_eq!(visible_window(500, 490), 480..500);
    }

    #[test]
    fn large_queue_window_is_bounded_on_both_sides() {
        // Deep in a huge (whole-library) queue: window stays small.
        let window = visible_window(50_000, 25_000);
        assert_eq!(window, 24_990..25_201);
        assert_eq!(window.len(), 211);
    }

    #[test]
    fn current_index_past_queue_end_is_clamped() {
        // Defensive: a stale/out-of-range index (e.g. mid-mutation) must
        // never panic on the `queue_len - 1` subtraction.
        assert_eq!(visible_window(10, 999), 0..10);
    }

    // -- origins --

    #[test]
    fn origins_group_play_next_context_and_added() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 0);
        q.insert_next(tracks(&[10]));
        q.append(tracks(&[20, 21]));
        assert_eq!(ids(&q), [1, 10, 2, 3, 4, 20, 21]);
        assert_eq!(q.context_label(), Some("Album"));
        assert_eq!(
            q.upcoming_groups(),
            [
                QueueGroup {
                    origin: QueueOrigin::PlayNext,
                    start: 1,
                    len: 1,
                    wrapped: false,
                },
                QueueGroup {
                    origin: QueueOrigin::Context,
                    start: 2,
                    len: 3,
                    wrapped: false,
                },
                QueueGroup {
                    origin: QueueOrigin::Added,
                    start: 5,
                    len: 2,
                    wrapped: false,
                },
            ]
        );
    }

    #[test]
    fn origins_follow_entries_through_shuffle_remove_and_move() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.append(tracks(&[20]));
        q.set_shuffle(true);
        let added = q.order().iter().position(|t| t.id == 20).unwrap();
        assert_eq!(q.origin_of(added), Some(QueueOrigin::Added));
        q.move_item(added, q.len() - 1);
        assert_eq!(q.origin_of(q.len() - 1), Some(QueueOrigin::Added));
        q.remove(q.len() - 1);
        assert!(
            (0..q.len()).all(|i| q.origin_of(i) == Some(QueueOrigin::Context)),
            "removing the added entry leaves only context entries"
        );
        q.set_shuffle(false);
        assert_eq!(ids(&q), [1, 2, 3]);
        assert_eq!(q.origin_of(1), Some(QueueOrigin::Context));
    }

    #[test]
    fn clear_upcoming_and_set_reset_origins() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2]), 0);
        q.append(tracks(&[3]));
        q.clear_upcoming();
        assert!(q.upcoming_groups().is_empty());
        q.set(tracks(&[5, 6]), 0);
        assert_eq!(q.upcoming_groups().len(), 1);
    }

    #[test]
    fn context_label_requires_a_shared_album() {
        let mut mixed = tracks(&[1, 2]);
        mixed[1].album = "Other".into();
        let mut q = PlayQueue::new();
        q.set(mixed, 0);
        assert_eq!(q.context_label(), None);
    }

    #[test]
    fn repeat_all_lists_played_entries_after_the_upcoming_ones() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3, 4]), 2);
        assert_eq!(q.upcoming_groups().len(), 1, "no repeat: only what follows");
        q.set_repeat(RepeatMode::One);
        assert_eq!(q.upcoming_groups().len(), 1, "repeat one: unchanged");
        q.set_repeat(RepeatMode::All);
        let groups = q.upcoming_groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(
            (groups[0].start, groups[0].len, groups[0].wrapped),
            (3, 1, false)
        );
        assert_eq!(
            (groups[1].start, groups[1].len, groups[1].wrapped),
            (0, 2, true)
        );
        // At the last entry everything else is the wrapped run; at the first, nothing wraps.
        q.jump(3);
        assert_eq!(
            q.upcoming_groups(),
            [QueueGroup {
                origin: QueueOrigin::Context,
                start: 0,
                len: 3,
                wrapped: true
            }]
        );
        q.jump(0);
        assert!(q.upcoming_groups().iter().all(|g| !g.wrapped));
    }

    fn play_titles(q: &PlayQueue) -> Vec<String> {
        q.order().iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn restore_brings_back_a_shuffled_queue_exactly() {
        let mut q = PlayQueue::new();
        q.set_shuffle(true);
        q.set(tracks(&[1, 2, 3, 4, 5, 6]), 2);
        q.insert_next(tracks(&[9]));
        q.jump(3);
        let parts = q.parts();

        let mut fresh = PlayQueue::new();
        fresh.set_shuffle(true);
        assert!(fresh.restore(parts));
        assert_eq!(play_titles(&fresh), play_titles(&q));
        assert_eq!(fresh.index(), q.index());
        assert_eq!(fresh.current().map(|t| t.id), q.current().map(|t| t.id));
        // The play-next entry keeps its group, and un-shuffling still works.
        assert_eq!(fresh.upcoming_groups(), q.upcoming_groups());
        let current = fresh.current().map(|t| t.id);
        fresh.set_shuffle(false);
        assert_eq!(fresh.current().map(|t| t.id), current);
        assert_eq!(fresh.len(), 7);
    }

    #[test]
    fn restore_follows_the_queues_own_shuffle_mode() {
        let mut shuffled = PlayQueue::new();
        shuffled.set_shuffle(true);
        shuffled.set(tracks(&[1, 2, 3, 4, 5]), 3);
        shuffled.advance(false);
        let current = shuffled.current().map(|t| t.id);

        // Saved shuffled, restored with shuffle off: canonical order, same track.
        let mut plain = PlayQueue::new();
        assert!(plain.restore(shuffled.parts()));
        assert_eq!(plain.current().map(|t| t.id), current);
        let ids: Vec<i64> = plain.order().iter().map(|t| t.id).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);

        // Saved plain, restored with shuffle on: shuffled around the same track.
        let mut again = PlayQueue::new();
        again.set_shuffle(true);
        assert!(again.restore(plain.parts()));
        assert_eq!(again.current().map(|t| t.id), current);
        assert_eq!(again.index(), 0);
        assert_eq!(again.len(), 5);
    }

    #[test]
    fn restore_refuses_parts_that_do_not_fit() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 1);
        let good = q.parts();
        let before = q.revision();

        let mut bad_index = good.clone();
        bad_index.index = 3;
        let mut repeated = good.clone();
        repeated.order = vec![0, 0, 2];
        let mut out_of_range = good.clone();
        out_of_range.order = vec![0, 1, 3];
        let mut short_kinds = good.clone();
        short_kinds.kinds.pop();
        let mut empty = good;
        empty.tracks.clear();
        empty.kinds.clear();
        empty.order.clear();
        empty.index = 0;

        for parts in [bad_index, repeated, out_of_range, short_kinds, empty] {
            assert!(!q.restore(parts));
        }
        assert_eq!(play_titles(&q), ["Track 1", "Track 2", "Track 3"]);
        assert_eq!(q.index(), 1);
        assert_eq!(q.revision(), before);
    }

    #[test]
    fn revision_moves_with_every_queue_change() {
        let mut q = PlayQueue::new();
        let mut last = q.revision();
        let mut changed = |q: &PlayQueue| {
            let moved = q.revision() != last;
            last = q.revision();
            moved
        };
        q.set(tracks(&[1, 2, 3]), 0);
        assert!(changed(&q));
        q.append(tracks(&[4]));
        assert!(changed(&q));
        q.advance(false);
        assert!(!changed(&q), "moving along the queue keeps the entries");
        assert!(q.jump(0));
        q.previous(Duration::ZERO);
        assert!(!changed(&q));
        q.move_item(0, 2);
        assert!(changed(&q));
        q.set_shuffle(true);
        assert!(changed(&q));
        q.remove(0);
        assert!(changed(&q));
        assert!(!changed(&q), "reading changes nothing");
    }

    #[test]
    fn an_edit_of_a_queued_track_keeps_one_allocation_per_entry() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.set_shuffle(true);
        q.update_tracks("local", "2", |t| t.rating = Some(5));
        let edited: Vec<_> = q.order().iter().filter(|t| t.id == 2).collect();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0].rating, Some(5));
        q.set_shuffle(false);
        let canonical = q.order().iter().find(|t| t.id == 2).unwrap();
        assert_eq!(canonical.rating, Some(5), "both orders saw the edit");
        assert_eq!(Arc::strong_count(canonical), 2, "queue lists share it");
    }

    #[test]
    fn refresh_swaps_in_the_libraries_copies_in_both_orders() {
        let mut q = PlayQueue::new();
        q.set(tracks(&[1, 2, 3]), 0);
        q.set_shuffle(true);
        let mut fresh = track(2);
        fresh.title = "Retagged".into();
        let fresh = Arc::new(fresh);
        q.refresh_tracks(|t| (t.id == 2).then(|| Arc::clone(&fresh)));
        assert!(q.order().iter().any(|t| Arc::ptr_eq(t, &fresh)));
        q.set_shuffle(false);
        assert_eq!(play_titles(&q), ["Track 1", "Retagged", "Track 3"]);
        // A lookup that finds nothing changes nothing.
        let before = q.revision();
        q.refresh_tracks(|_| None);
        assert_eq!(play_titles(&q), ["Track 1", "Retagged", "Track 3"]);
        assert_eq!(q.revision(), before);
    }
}
