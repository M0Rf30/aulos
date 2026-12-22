// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Scans directories for audio files and extracts metadata via symphonia
//! (see `super::tags`).
//!
//! Tags are read with Symphonia, the decoder the player already links,
//! which gives the duration, bitrate and bit depth in the same pass; the
//! tag editor reads and writes tags with tagcore, which the scanner does
//! not need: it never writes, and a second tag parser would only be a second
//! place for the two to disagree about a file.
//!
//! A scan never deletes: a file that is gone is marked missing in the
//! database (see `db::missing`) and a moved one takes over its old entry.

use super::Track;
use super::db::Upserted;
use super::db::{FileStamp, KnownFile, LibraryDb, MAX_AUTO_PURGE_SHARE, MISSING_RETENTION_SECS};
use super::scan_progress::{RootReport, RootStatus, ScanProgress, ScanReport};
use super::tags;
use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use walkdir::WalkDir;
use web_time::Instant;

/// Scans music directories and populates the library database.
pub struct LibraryScanner;

/// Upserts per transaction.
const UPSERT_BATCH: usize = 200;

/// A batch this old is stored even when not full, so the library and the
/// progress keep up with a slow drive.
const BATCH_WAIT: Duration = Duration::from_secs(1);

/// A folder with at least this many tracks is held to [`MASS_GONE_SHARE`].
const MASS_GONE_MIN_TRACKS: usize = 20;

/// When more than this share of a folder's tracks is not found at once, a
/// scan does not believe it (a drive half mounted, a share that dropped
/// out) and waits for a second scan to say the same.
const MASS_GONE_SHARE: f64 = 0.5;

/// A file's modification time as Unix milliseconds, `0` when the platform
/// cannot say. This is the stamp stored with each track to tell whether the
/// file changed since it was read; whole seconds would skip a retag that
/// lands in the same second as the previous one.
fn modified_millis(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or(0)
}

fn stamp_of(metadata: &std::fs::Metadata) -> FileStamp {
    FileStamp {
        mtime: modified_millis(metadata),
        size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
    }
}

/// [`stamp_of`] for the metadata a directory walk read.
fn walked_stamp(metadata: &walkdir::Metadata) -> FileStamp {
    FileStamp {
        mtime: metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or(0),
        size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
    }
}

/// What a file's stored entry says of it given what the file system says now.
fn is_unchanged(known: &KnownFile, stamp: FileStamp) -> bool {
    known.mtime == stamp.mtime && (known.size == stamp.size || known.size == 0)
}

/// Identity of a directory, so one reached twice (through symlinks) is
/// walked once.
#[cfg(unix)]
type DirId = (u64, u64);
#[cfg(not(unix))]
type DirId = PathBuf;

#[cfg(unix)]
fn dir_id(entry: &walkdir::DirEntry) -> Option<DirId> {
    use walkdir::os::unix::MetadataExt;
    entry.metadata().ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn dir_id(entry: &walkdir::DirEntry) -> Option<DirId> {
    std::fs::canonicalize(entry.path()).ok()
}

/// The directories a scan has walked, each with the music folder that
/// reached it first.
type Visited = HashMap<DirId, PathBuf>;

/// How a walk of a music folder ended.
enum Walked {
    /// Every directory could be read.
    Complete,
    /// Some part could not be read: what is under these paths is unknown.
    /// `None` when a failure does not say where it happened.
    Incomplete(Option<Vec<PathBuf>>),
    /// The folder is one an earlier folder already walked (a symlink).
    Within(PathBuf),
}

/// A file to read the tags of.
struct Pending {
    path: PathBuf,
    stamp: FileStamp,
    /// Index of the music folder it is in (`0` for a watcher's batch).
    root: usize,
}

/// What reading a [`Pending`] came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Added,
    Updated,
    Relocated(i64),
    Unreadable,
}

impl LibraryScanner {
    /// Scan the given directories and bring the database in line with them.
    ///
    /// `progress` is reset, then filled with the number of audio files found
    /// and advanced as each one is processed; the outcome is left in it too
    /// (see [`ScanProgress::last_report`]).
    #[tracing::instrument(skip(db, progress), level = "debug")]
    pub fn scan(
        db: &LibraryDb,
        dirs: &[PathBuf],
        progress: &ScanProgress,
    ) -> Result<ScanReport, String> {
        Self::scan_with(db, dirs, progress, &Self::read_metadata)
    }

    /// [`Self::scan`] reading tags with `probe`.
    fn scan_with(
        db: &LibraryDb,
        dirs: &[PathBuf],
        progress: &ScanProgress,
        probe: &(dyn Fn(&Path) -> Result<Track, String> + Sync),
    ) -> Result<ScanReport, String> {
        progress.reset();
        let mut report = ScanReport::default();
        let known = db.known_files()?;
        let failures = db.probe_failures()?;

        // Phase 1: walk every folder once, sorting each file into
        // unchanged, to bring back, or to read.
        let mut visited = Visited::new();
        let mut seen: HashSet<i64> = HashSet::new();
        let mut todo: Vec<Pending> = Vec::new();
        let mut revive: Vec<(i64, usize)> = Vec::new();
        let mut backfill: Vec<(i64, i64)> = Vec::new();
        let mut failed_seen: HashSet<String> = HashSet::new();
        // The folders that may have tracks marked missing, each with the
        // paths inside it that could not be read (their tracks are kept).
        let mut retiring: Vec<(usize, Vec<PathBuf>)> = Vec::new();

        for dir in dirs {
            if let Some(parent) = dirs
                .iter()
                .find(|other| *other != dir && dir.starts_with(other))
            {
                let status = RootStatus::NestedIn(parent.clone());
                report.roots.push(RootReport::new(dir.clone(), status));
                continue;
            }
            if !Self::is_usable_root(dir) {
                let status = RootStatus::Unavailable;
                report.roots.push(RootReport::new(dir.clone(), status));
                continue;
            }
            let index = report.roots.len();
            report
                .roots
                .push(RootReport::new(dir.clone(), RootStatus::Scanned));
            progress.set_root(dir);
            let todo_before = todo.len();
            let mut files = 0;
            let walked = Self::walk(dir, &mut visited, |path, stamp| {
                files += 1;
                let key = path.to_string_lossy();
                if let Some(known) = known.get(key.as_ref()) {
                    seen.insert(known.id);
                    if is_unchanged(known, stamp) {
                        if known.missing {
                            revive.push((known.id, index));
                        } else if known.size == 0 && stamp.size != 0 {
                            backfill.push((known.id, stamp.size));
                        }
                        return;
                    }
                }
                if let Some(failure) = failures.get(key.as_ref()) {
                    failed_seen.insert(key.into_owned());
                    if failure.mtime == stamp.mtime && failure.size == stamp.size {
                        report.roots[index].unreadable += 1;
                        return;
                    }
                }
                todo.push(Pending {
                    path: path.to_path_buf(),
                    stamp,
                    root: index,
                });
            });
            let root = &mut report.roots[index];
            root.files = files;
            match walked {
                Walked::Within(owner) => root.status = RootStatus::NestedIn(owner),
                Walked::Incomplete(unread) => {
                    root.status = RootStatus::Incomplete;
                    // With no audio at all it may as well be unmounted.
                    if let Some(unread) = unread
                        && files > 0
                    {
                        retiring.push((index, unread));
                    }
                }
                Walked::Complete if files == 0 => {
                    // An existing root with no audio at all is most likely
                    // an unmounted drive or share: leave its tracks alone.
                    tracing::warn!(
                        "Music root {} has no audio files; keeping its tracks",
                        dir.display()
                    );
                    root.status = RootStatus::Empty;
                }
                Walked::Complete => retiring.push((index, Vec::new())),
            }
            progress.add_total(files);
            // Files that need no reading are done already.
            progress.advance_by(files - (todo.len() - todo_before));
        }

        // Phase 2: retire what is gone before reading what arrived, so a
        // moved file finds the entry it takes over.
        let mut marked: HashMap<i64, usize> = HashMap::new();
        // Per folder that is not believed: the sizes of the files not found.
        let mut distrusted: HashMap<usize, HashSet<i64>> = HashMap::new();
        for (index, unread) in &retiring {
            let index = *index;
            let root = &mut report.roots[index];
            let live: Vec<(i64, i64)> = known
                .iter()
                .filter(|(path, k)| {
                    let path = Path::new(path.as_str());
                    !k.missing
                        && path.starts_with(&root.path)
                        && !unread.iter().any(|skipped| path.starts_with(skipped))
                })
                .map(|(_, k)| (k.id, k.size))
                .collect();
            let gone: Vec<i64> = live
                .iter()
                .map(|&(id, _)| id)
                .filter(|id| !seen.contains(id))
                .collect();
            if gone.is_empty() {
                continue;
            }
            let confirmed = db.awaits_confirmation(&root.path)?;
            if live.len() >= MASS_GONE_MIN_TRACKS
                && gone.len() as f64 > live.len() as f64 * MASS_GONE_SHARE
                && !confirmed
            {
                tracing::warn!(
                    "{} of {} tracks of {} were not found; keeping them until the next scan agrees",
                    gone.len(),
                    live.len(),
                    root.path.display()
                );
                root.status = RootStatus::MostlyGone {
                    gone: gone.len(),
                    known: live.len(),
                };
                let sizes = live.iter().filter(|(id, _)| !seen.contains(id));
                distrusted.insert(index, sizes.map(|&(_, size)| size).collect());
                continue;
            }
            root.missing = db.mark_missing(&gone)?;
            marked.extend(gone.iter().map(|&id| (id, index)));
        }
        // Stored, so the next scan confirms even after a restart; any other
        // outcome for the folder starts over.
        for root in &report.roots {
            let waiting = matches!(root.status, RootStatus::MostlyGone { .. });
            db.set_awaits_confirmation(&root.path, waiting)?;
        }
        for &(_, index) in &revive {
            report.roots[index].revived += 1;
        }
        db.revive(&revive.iter().map(|&(id, _)| id).collect::<Vec<_>>())?;
        db.backfill_sizes(&backfill)?;

        // A new file that may be one of those moved (the size relocation
        // matches on) waits for the confirming scan: read now, it would be a
        // second entry, and the old one (ratings, plays, playlists) could no
        // longer be moved over to it. Everything else is read at once.
        if !distrusted.is_empty() {
            let before = todo.len();
            todo.retain(|pending| {
                distrusted.get(&pending.root).is_none_or(|sizes| {
                    // A size of 0 is unknown: it could be any file.
                    !(sizes.contains(&pending.stamp.size) || sizes.contains(&0))
                        || known.contains_key(pending.path.to_string_lossy().as_ref())
                })
            });
            progress.advance_by(before - todo.len());
        }

        // Phase 3: read what is new or changed.
        let mut readable: HashSet<String> = HashSet::new();
        Self::ingest(db, &todo, Some(progress), probe, |pending, outcome| {
            let root = &mut report.roots[pending.root];
            match outcome {
                Outcome::Added => root.added += 1,
                Outcome::Updated => root.updated += 1,
                Outcome::Relocated(id) => {
                    root.relocated += 1;
                    // A row retired by this very scan and taken over again
                    // is not a missing track.
                    if let Some(from) = marked.remove(&id) {
                        report.roots[from].missing -= 1;
                    }
                }
                Outcome::Unreadable => {
                    root.unreadable += 1;
                    failed_seen.insert(pending.path.to_string_lossy().into_owned());
                    return;
                }
            }
            let key = pending.path.to_string_lossy();
            if failures.contains_key(key.as_ref()) {
                readable.insert(key.into_owned());
            }
        })?;

        // Phase 4: tidy up.
        report.removed_folders = db.mark_missing_outside(dirs)?;
        report.purged = db.purge_stale_missing(MISSING_RETENTION_SECS, MAX_AUTO_PURGE_SHARE)?;
        db.retain_probe_failures(&failed_seen, &readable)?;
        report.finished_at = crate::unix_now();
        if report.changed() > 0 {
            db.optimize();
        }
        if report.missing() > 0 {
            tracing::info!("Marked {} tracks missing", report.missing());
        }
        progress.set_report(report.clone());
        Ok(report)
    }

    /// Walks `root` once, calling `each` with every audio file and its
    /// metadata. A directory reached a second time (a symlink to one already
    /// walked) is skipped, so its files are not indexed under two paths.
    fn walk(root: &Path, visited: &mut Visited, mut each: impl FnMut(&Path, FileStamp)) -> Walked {
        let mut unread: Vec<PathBuf> = Vec::new();
        // A failure that does not name a path could be hiding anything.
        let mut unlocated = false;
        let mut entries = WalkDir::new(root).follow_links(true).into_iter();
        while let Some(entry) = entries.next() {
            let entry = match entry {
                Ok(entry) => entry,
                // A symlink back to an ancestor: nothing to read there.
                Err(error) if error.loop_ancestor().is_some() => continue,
                Err(error) => {
                    tracing::warn!(
                        "Failed to traverse music directory {}: {error}",
                        root.display()
                    );
                    match error.path() {
                        Some(path) => unread.push(path.to_path_buf()),
                        None => unlocated = true,
                    }
                    continue;
                }
            };
            if entry.file_type().is_dir() {
                let Some(id) = dir_id(&entry) else { continue };
                match visited.get(&id) {
                    Some(owner) if entry.depth() == 0 => return Walked::Within(owner.clone()),
                    Some(_) => entries.skip_current_dir(),
                    None => {
                        visited.insert(id, root.to_path_buf());
                    }
                }
            } else if Self::is_audio_file(entry.path()) {
                match entry.metadata() {
                    Ok(metadata) => each(entry.path(), walked_stamp(&metadata)),
                    // Gone since the walk listed it.
                    Err(error)
                        if error
                            .io_error()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
                    Err(error) => {
                        tracing::warn!("Cannot access track {}: {error}", entry.path().display());
                        unread.push(entry.path().to_path_buf());
                    }
                }
            }
        }
        if unread.is_empty() && !unlocated {
            Walked::Complete
        } else {
            Walked::Incomplete((!unlocated).then_some(unread))
        }
    }

    /// Reads the tags of `todo` on a few worker threads (probing is IO- and
    /// parse-bound) and stores each result as it arrives, committing every
    /// [`UPSERT_BATCH`] files; `done` hears of every file's outcome. A file
    /// that cannot be read (or whose reading panics) is remembered, so it is
    /// not read again until it changes.
    fn ingest(
        db: &LibraryDb,
        todo: &[Pending],
        progress: Option<&ScanProgress>,
        probe: &(dyn Fn(&Path) -> Result<Track, String> + Sync),
        mut done: impl FnMut(&Pending, Outcome),
    ) -> Result<(), String> {
        if todo.is_empty() {
            return Ok(());
        }
        let workers = std::thread::available_parallelism()
            .map_or(2, std::num::NonZero::get)
            .clamp(1, 8)
            .min(todo.len());
        let next = AtomicUsize::new(0);
        let (sender, receiver) =
            std::sync::mpsc::sync_channel::<(usize, Result<Track, String>)>(workers * 8);
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let sender = sender.clone();
                let next = &next;
                scope.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(pending) = todo.get(i) else { break };
                        let result =
                            std::panic::catch_unwind(AssertUnwindSafe(|| probe(&pending.path)))
                                .unwrap_or_else(|panic| {
                                    Err(format!(
                                        "reading the tags panicked: {}",
                                        panic_message(&panic)
                                    ))
                                });
                        if sender.send((i, result)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(sender);

            // The write lock is taken only once a batch of results is in
            // hand: holding it while a slow drive is being read would make
            // every other writer (a rating, a play count) give up.
            let mut batch = Vec::with_capacity(UPSERT_BATCH.min(todo.len()));
            let mut batch_started = Instant::now();
            let mut results = receiver.into_iter();
            loop {
                let next = results.next();
                let last = next.is_none();
                if let Some(next) = next {
                    if batch.is_empty() {
                        batch_started = Instant::now();
                    }
                    batch.push(next);
                }
                let due = batch.len() >= UPSERT_BATCH || batch_started.elapsed() >= BATCH_WAIT;
                if !batch.is_empty() && (last || due) {
                    db.begin_batch()?;
                    for (i, result) in batch.drain(..) {
                        let pending = &todo[i];
                        let outcome = match result {
                            Ok(track) => match db.upsert_scanned(&track, pending.stamp) {
                                Ok(Upserted::Inserted(_)) => Outcome::Added,
                                Ok(Upserted::Updated(_)) => Outcome::Updated,
                                Ok(Upserted::Relocated(id)) => Outcome::Relocated(id),
                                Err(e) => {
                                    tracing::error!(
                                        "Failed to insert track {}: {e}",
                                        pending.path.display()
                                    );
                                    Outcome::Unreadable
                                }
                            },
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to read metadata for {}: {e}",
                                    pending.path.display()
                                );
                                if let Err(e) = db.record_probe_failure(
                                    &pending.path.to_string_lossy(),
                                    pending.stamp.mtime,
                                    pending.stamp.size,
                                    &e,
                                ) {
                                    tracing::error!("Failed to remember an unreadable file: {e}");
                                }
                                Outcome::Unreadable
                            }
                        };
                        done(pending, outcome);
                        if let Some(progress) = progress {
                            progress.advance();
                        }
                    }
                    db.commit_batch()?;
                }
                if last {
                    break;
                }
            }
            Ok(())
        })
    }

    /// Whether `dir` can be walked: it exists and is a directory.
    fn is_usable_root(dir: &Path) -> bool {
        match std::fs::metadata(dir) {
            Ok(metadata) if metadata.is_dir() => true,
            Ok(_) => {
                tracing::warn!("Music root is not a directory: {}", dir.display());
                false
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!("Music directory does not exist: {}", dir.display());
                false
            }
            Err(error) => {
                tracing::warn!("Cannot access music directory {}: {error}", dir.display());
                false
            }
        }
    }

    /// Incremental scan of specific paths.
    ///
    /// Unlike `scan()` which walks entire directories, this method processes
    /// only the given paths — typically received from a filesystem watcher.
    /// For each path:
    /// - If the file exists and is a supported audio file, upsert it (add/update).
    /// - If the file no longer exists, mark it missing in the database.
    ///
    /// Returns the number of tracks added, updated, or removed.
    #[tracing::instrument(skip(db), level = "debug")]
    pub fn scan_paths(db: &LibraryDb, paths: &[PathBuf]) -> Result<usize, String> {
        Self::scan_paths_changed(db, paths).map(|changed| changed.len())
    }

    /// [`Self::scan_paths`], returning the path of every track that was
    /// added, updated or removed.
    pub fn scan_paths_changed(db: &LibraryDb, paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        Self::scan_paths_with(db, paths, &Self::read_metadata)
    }

    /// [`Self::scan_paths_changed`] reading tags with `probe`.
    fn scan_paths_with(
        db: &LibraryDb,
        paths: &[PathBuf],
        probe: &(dyn Fn(&Path) -> Result<Track, String> + Sync),
    ) -> Result<Vec<PathBuf>, String> {
        let mut changed: Vec<PathBuf> = Vec::new();

        // A renamed folder arrives as a gone dir plus a new one: re-point the
        // tracks first so they keep their ids (playlists, favorites, history).
        changed.extend(Self::relocate_renamed(db, paths));

        // What went away first, so a file that moved finds its old entry.
        for path in paths.iter().filter(|p| !p.exists()) {
            if Self::is_audio_file(path) {
                let key = path.to_string_lossy();
                if db.known_file(&key)?.is_some_and(|k| !k.missing) {
                    db.mark_missing_path(&key)?;
                    changed.push(path.clone());
                }
            } else if db.mark_missing_under(path, &[])? > 0 {
                // A deleted or moved-away folder; it stands for the tracks
                // beneath it.
                changed.push(path.clone());
            }
        }

        // Then what arrived: files, and the audio beneath new folders.
        let mut todo: Vec<Pending> = Vec::new();
        let mut revive: Vec<i64> = Vec::new();
        let mut backfill: Vec<(i64, i64)> = Vec::new();
        let mut visited = Visited::new();
        let mut consider =
            |path: &Path, stamp: FileStamp| match db.known_file(&path.to_string_lossy()) {
                Ok(Some(known)) if is_unchanged(&known, stamp) => {
                    if known.missing {
                        revive.push(known.id);
                        changed.push(path.to_path_buf());
                    } else if known.size == 0 && stamp.size != 0 {
                        backfill.push((known.id, stamp.size));
                    }
                }
                _ => todo.push(Pending {
                    path: path.to_path_buf(),
                    stamp,
                    root: 0,
                }),
            };
        for path in paths {
            let Ok(metadata) = std::fs::metadata(path) else {
                continue;
            };
            if metadata.is_dir() {
                Self::walk(path, &mut visited, &mut consider);
            } else if Self::is_audio_file(path) {
                consider(path, stamp_of(&metadata));
            }
        }
        db.revive(&revive)?;
        db.backfill_sizes(&backfill)?;
        Self::ingest(db, &todo, None, probe, |pending, outcome| {
            if outcome != Outcome::Unreadable {
                changed.push(pending.path.clone());
            }
        })?;
        Ok(changed)
    }

    /// Re-point the tracks of folders renamed within this batch (see
    /// [`LibraryDb::relocate_renamed_tracks`]); returns their new paths.
    fn relocate_renamed(db: &LibraryDb, paths: &[PathBuf]) -> Vec<PathBuf> {
        let gone: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !p.exists() && !Self::is_audio_file(p))
            .cloned()
            .collect();
        let arrived_dirs: Vec<PathBuf> = paths.iter().filter(|p| p.is_dir()).cloned().collect();
        if gone.is_empty() || arrived_dirs.is_empty() {
            return Vec::new();
        }
        let mut arrived: Vec<(PathBuf, i64)> = Vec::new();
        let mut visited = Visited::new();
        for dir in &arrived_dirs {
            Self::walk(dir, &mut visited, |file, stamp| {
                if db.get_track_mtime(&file.to_string_lossy()).is_none() {
                    arrived.push((file.to_path_buf(), stamp.mtime));
                }
            });
        }
        db.relocate_renamed_tracks(&gone, &arrived_dirs, &arrived)
            .unwrap_or_else(|e| {
                tracing::error!("Failed to re-point renamed tracks: {e}");
                Vec::new()
            })
    }

    /// Check if a path is a supported audio file.
    pub(crate) fn is_audio_file(path: &Path) -> bool {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(playcore::format::is_audio_only_extension)
    }

    /// Read metadata from an audio file via symphonia (see `super::tags`).
    pub fn read_metadata(path: &Path) -> Result<Track, String> {
        let probed = tags::probe(path, false).ok_or_else(|| "Cannot probe file".to_string())?;
        Ok(Self::track_from_probed(path, probed))
    }

    /// An ad-hoc track for an `http(s)` audio URL (outside any library), as handed to the
    /// running instance by an MPRIS `OpenUri`. The title is the last path segment; the
    /// decoder probes the format and the length when it is played.
    #[must_use]
    pub fn url_track(url: &str) -> Track {
        let name = url
            .split(['?', '#'])
            .next()
            .and_then(|u| u.rsplit('/').find(|s| !s.is_empty()))
            .unwrap_or(url);
        Track {
            id: 0,
            path: PathBuf::new(),
            title: name.to_owned(),
            artist: String::new(),
            album_artist: String::new(),
            album: String::new(),
            genre: String::new(),
            track_number: 0,
            disc_number: 0,
            year: 0,
            duration: Duration::ZERO,
            bitrate: 0,
            sample_rate: 0,
            bit_depth: 0,
            provider_id: Arc::from("url"),
            source_uri: url.to_owned(),
            is_favorite: false,
            rating: None,
            rg_track_gain: None,
            rg_album_gain: None,
            release_type: String::new(),
            suffix: super::suffix_of(name),
            added_at: 0,
            favorited_at: 0,
        }
    }

    /// The library [`Track`] of the file `path` (the title falls back to the
    /// file name) from what probing it found. Shared by the native scan and
    /// the browser's, which probes through other means.
    pub(crate) fn track_from_probed(path: &Path, probed: tags::ProbedFile) -> Track {
        let t = probed.tags;

        // Use filename as title if tag is missing.
        let title = t.title.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown")
                .to_string()
        });

        let artist = t.artist.unwrap_or_default();

        // Fall back album_artist -> artist.
        let album_artist = t.album_artist.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            if t.compilation {
                super::compilations::VARIOUS_ARTISTS.to_string()
            } else {
                artist.clone()
            }
        });

        let source_uri = path.to_string_lossy().to_string();
        Track {
            id: 0,
            path: path.to_path_buf(),
            title,
            artist,
            album_artist,
            album: t.album.unwrap_or_default(),
            genre: t.genre.unwrap_or_default(),
            track_number: t.track_number.unwrap_or(0),
            disc_number: t.disc_number.unwrap_or(0),
            year: t.year.unwrap_or(0),
            duration: probed.properties.duration,
            bitrate: probed.properties.bitrate,
            sample_rate: probed.properties.sample_rate,
            bit_depth: probed.properties.bit_depth,
            provider_id: Arc::from("local"),
            source_uri,
            is_favorite: false,
            rating: None,
            rg_track_gain: t.rg_track_gain,
            rg_album_gain: t.rg_album_gain,
            release_type: t.release_type,
            suffix: super::suffix_of(&path.to_string_lossy()),
            added_at: 0,
            favorited_at: 0,
        }
    }
}

/// The message a panic carried, when it was a string.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown cause")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn temp_root(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "aulos-scanner-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn local_track(path: PathBuf) -> Track {
        Track {
            id: 0,
            path: path.clone(),
            title: String::new(),
            artist: String::new(),
            album_artist: String::new(),
            album: String::new(),
            genre: String::new(),
            track_number: 0,
            disc_number: 0,
            year: 0,
            duration: Duration::ZERO,
            bitrate: 0,
            sample_rate: 0,
            provider_id: Arc::from("local"),
            source_uri: path.to_string_lossy().into_owned(),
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

    #[test]
    fn an_http_url_becomes_a_streamed_track_named_after_its_file() {
        let track = LibraryScanner::url_track("http://127.0.0.1:5030/stream/abc123?token=x#t");
        assert_eq!(&*track.provider_id, "url");
        assert_eq!(track.title, "abc123");
        assert_eq!(
            track.source_uri,
            "http://127.0.0.1:5030/stream/abc123?token=x#t"
        );
        assert!(matches!(
            crate::player::resolve_track_source(&track),
            crate::library::TrackSource::HttpStream {
                progressive: false,
                ..
            }
        ));
        let flac = LibraryScanner::url_track("https://h/a/Tone.flac");
        assert_eq!(
            (flac.title.as_str(), flac.suffix.as_str()),
            ("Tone.flac", "flac")
        );
    }

    #[test]
    fn modification_stamp_tells_two_writes_within_one_second_apart() {
        let root = temp_root("stamp");
        let path = root.join("a.mp3");
        let file = fs::File::create(&path).unwrap();
        let second = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let stamp = |offset_ms: u64| {
            file.set_modified(second + Duration::from_millis(offset_ms))
                .unwrap();
            modified_millis(&fs::metadata(&path).unwrap())
        };
        let (first, later) = (stamp(250), stamp(750));
        assert_eq!(first, 1_700_000_000_250);
        assert_eq!(later, 1_700_000_000_750);
        fs::remove_dir_all(root).unwrap();
    }

    /// Reads a test file's "tags": `title|artist|album|seconds`; `panic`
    /// panics, anything else that does not parse is unreadable.
    fn fake_probe(path: &Path) -> Result<Track, String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        if text == "panic" {
            panic!("the decoder blew up");
        }
        let fields: Vec<&str> = text.split('|').collect();
        let [title, artist, album, seconds] = fields[..] else {
            return Err("not audio".to_string());
        };
        let mut track = local_track(path.to_path_buf());
        track.title = title.into();
        track.artist = artist.into();
        track.album_artist = artist.into();
        track.album = album.into();
        track.duration = Duration::from_secs(seconds.parse().map_err(|_| "bad duration")?);
        Ok(track)
    }

    fn write_track(path: &Path, title: &str, artist: &str, album: &str, secs: u64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{title}|{artist}|{album}|{secs}")).unwrap();
    }

    fn scan(db: &LibraryDb, dirs: &[PathBuf], progress: &ScanProgress) -> ScanReport {
        LibraryScanner::scan_with(db, dirs, progress, &fake_probe).unwrap()
    }

    #[test]
    fn unavailable_root_preserves_existing_tracks() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("missing-root");
        db.upsert_track(&local_track(root.join("gone.mp3")), 0)
            .unwrap();
        fs::remove_dir_all(&root).unwrap();

        let report =
            LibraryScanner::scan(&db, std::slice::from_ref(&root), &ScanProgress::default())
                .unwrap();
        assert_eq!(report.changed(), 0);
        assert_eq!(report.roots[0].status, RootStatus::Unavailable);
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
    }

    #[test]
    fn empty_root_preserves_existing_tracks() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("empty-root");
        db.upsert_track(&local_track(root.join("gone.mp3")), 0)
            .unwrap();

        let report = scan(&db, std::slice::from_ref(&root), &ScanProgress::default());
        assert_eq!(report.roots[0].status, RootStatus::Empty);
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_deleted_file_is_marked_missing_not_deleted() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("deleted-track");
        write_track(&root.join("keep.mp3"), "Keep", "A", "Alb", 100);
        write_track(&root.join("gone.mp3"), "Gone", "A", "Alb", 120);
        let progress = ScanProgress::default();
        let first = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!((first.added(), first.changed()), (2, 2));

        fs::remove_file(root.join("gone.mp3")).unwrap();
        let second = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!((second.missing(), second.changed()), (1, 1));
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
        assert_eq!(db.missing_count(), 1);
        assert_eq!(progress.last_report(), Some(second));

        // Nothing changes on a third scan.
        let third = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!(third.changed(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_moved_file_keeps_its_row_favourite_rating_and_playlists() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("moved-track");
        write_track(
            &root.join("a").join("song.mp3"),
            "Song",
            "Artist",
            "Album",
            200,
        );
        write_track(
            &root.join("a").join("other.mp3"),
            "Other",
            "Artist",
            "Album",
            210,
        );
        let progress = ScanProgress::default();
        scan(&db, std::slice::from_ref(&root), &progress);
        let original = db
            .track_by_path(&root.join("a").join("song.mp3").to_string_lossy())
            .unwrap()
            .unwrap();
        db.toggle_favorite(original.id).unwrap();
        db.set_rating(original.id, 4).unwrap();
        let playlist = db.create_playlist("mine").unwrap();
        db.add_to_playlist(&playlist.id, &[original.id.to_string()])
            .unwrap();
        db.record_play(original.id, 1_700_000_000).unwrap();

        // Moved to another folder under another name.
        fs::create_dir_all(root.join("b")).unwrap();
        fs::rename(
            root.join("a").join("song.mp3"),
            root.join("b").join("renamed.mp3"),
        )
        .unwrap();
        let report = scan(&db, std::slice::from_ref(&root), &progress);

        assert_eq!(
            (report.relocated(), report.added(), report.missing()),
            (1, 0, 0)
        );
        let moved = db
            .track_by_path(&root.join("b").join("renamed.mp3").to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(moved.id, original.id);
        assert!(moved.is_favorite);
        assert_eq!(moved.rating, Some(4));
        assert_eq!(db.play_count(original.id).unwrap(), 1);
        assert_eq!(db.get_playlist(&playlist.id).unwrap().tracks.len(), 1);
        assert_eq!(db.track_count(Some("local")), 2);
        assert_eq!(db.missing_count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_file_that_comes_back_revives_its_row() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("revived-track");
        write_track(&root.join("keep.mp3"), "Keep", "A", "Alb", 100);
        write_track(&root.join("away.mp3"), "Away", "A", "Alb", 120);
        let progress = ScanProgress::default();
        scan(&db, std::slice::from_ref(&root), &progress);
        let id = db
            .track_by_path(&root.join("away.mp3").to_string_lossy())
            .unwrap()
            .unwrap()
            .id;
        db.toggle_favorite(id).unwrap();

        let stash = root
            .join("..")
            .join(format!("stash-{}", std::process::id()));
        fs::rename(root.join("away.mp3"), &stash).unwrap();
        scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!(db.track_count(Some("local")), 1);
        fs::rename(&stash, root.join("away.mp3")).unwrap();
        let report = scan(&db, std::slice::from_ref(&root), &progress);

        assert_eq!(report.revived(), 1);
        let back = db
            .track_by_path(&root.join("away.mp3").to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!((back.id, back.is_favorite), (id, true));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_root_inside_another_is_scanned_once() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("nested-roots");
        let inner = root.join("inner");
        write_track(&inner.join("x.mp3"), "X", "A", "Alb", 100);
        write_track(&root.join("y.mp3"), "Y", "A", "Alb", 110);

        let report = scan(
            &db,
            &[root.clone(), inner.clone()],
            &ScanProgress::default(),
        );
        assert_eq!(report.added(), 2);
        assert_eq!(report.roots[1].status, RootStatus::NestedIn(root.clone()));
        // Dropping the outer folder keeps what the inner one still lists.
        let report = scan(&db, std::slice::from_ref(&inner), &ScanProgress::default());
        assert_eq!(report.missing(), 1);
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_no_longer_configured_has_its_tracks_marked_missing_and_back_on_re_adding() {
        let db = LibraryDb::open_memory().unwrap();
        let (one, two) = (temp_root("root-one"), temp_root("root-two"));
        write_track(&one.join("a.mp3"), "A", "X", "Alb", 100);
        write_track(&two.join("b.mp3"), "B", "Y", "Alb2", 100);
        let progress = ScanProgress::default();
        scan(&db, &[one.clone(), two.clone()], &progress);
        let id = db
            .track_by_path(&two.join("b.mp3").to_string_lossy())
            .unwrap()
            .unwrap()
            .id;
        db.toggle_favorite(id).unwrap();

        let report = scan(&db, std::slice::from_ref(&one), &progress);
        assert_eq!(report.removed_folders, 1);
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);

        let report = scan(&db, &[one.clone(), two.clone()], &progress);
        assert_eq!(report.revived(), 1);
        assert!(db.is_favorite(id).unwrap());
        fs::remove_dir_all(one).unwrap();
        fs::remove_dir_all(two).unwrap();
    }

    #[test]
    fn a_probe_that_panics_is_isolated_and_not_retried_until_the_file_changes() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("panic-probe");
        write_track(&root.join("good.mp3"), "Good", "A", "Alb", 100);
        fs::write(root.join("boom.mp3"), "panic").unwrap();
        let progress = ScanProgress::default();

        let report = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!((report.added(), report.unreadable()), (1, 1));
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
        assert!(
            db.probe_failures()
                .unwrap()
                .contains_key(root.join("boom.mp3").to_string_lossy().as_ref())
        );

        // The unchanged failure is not read again.
        let calls = AtomicUsize::new(0);
        let counting = |path: &Path| {
            calls.fetch_add(1, Ordering::Relaxed);
            fake_probe(path)
        };
        let report =
            LibraryScanner::scan_with(&db, std::slice::from_ref(&root), &progress, &counting)
                .unwrap();
        assert_eq!((calls.load(Ordering::Relaxed), report.unreadable()), (0, 1));

        // Once it is fixed, it is read, and forgotten as a failure.
        write_track(&root.join("boom.mp3"), "Fixed", "A", "Alb", 90);
        let report = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!(report.added(), 1);
        assert!(db.probe_failures().unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_that_mostly_vanishes_waits_for_a_second_scan_to_agree() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("partial-mount");
        for i in 0..30 {
            write_track(
                &root.join(format!("{i}.mp3")),
                &format!("T{i}"),
                "A",
                "Alb",
                100 + i,
            );
        }
        let progress = ScanProgress::default();
        scan(&db, std::slice::from_ref(&root), &progress);
        for i in 0..20 {
            fs::remove_file(root.join(format!("{i}.mp3"))).unwrap();
        }

        let first = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!(
            first.roots[0].status,
            RootStatus::MostlyGone {
                gone: 20,
                known: 30
            }
        );
        assert_eq!(db.track_count(Some("local")), 30);
        let second = scan(&db, std::slice::from_ref(&root), &progress);
        assert_eq!(second.missing(), 20);
        assert_eq!(db.track_count(Some("local")), 10);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_mostly_moved_folder_keeps_its_tracks_identity_after_the_confirming_scan() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("mass-move");
        for i in 0..30 {
            write_track(
                &root.join(format!("{i}.mp3")),
                &format!("T{i}"),
                "A",
                "Alb",
                100 + i,
            );
        }
        let progress = ScanProgress::default();
        let dirs = std::slice::from_ref(&root);
        scan(&db, dirs, &progress);
        let ids = |db: &LibraryDb| {
            let mut ids: Vec<i64> = db.all_tracks(None).unwrap().iter().map(|t| t.id).collect();
            ids.sort_unstable();
            ids
        };
        let before = ids(&db);
        fs::create_dir_all(root.join("moved")).unwrap();
        for i in 0..20 {
            let name = format!("{i}.mp3");
            fs::rename(root.join(&name), root.join("moved").join(&name)).unwrap();
        }

        write_track(&root.join("new.mp3"), "Brand new song", "B", "Other", 300);

        // Unrelated new music does not wait for the confirmation.
        let first = scan(&db, dirs, &progress);
        assert_eq!(first.added(), 1);
        // The confirming scan may well be after a restart.
        let second = scan(&db, dirs, &ScanProgress::default());
        assert_eq!((second.relocated(), second.added()), (20, 0));
        let after = ids(&db);
        assert_eq!(after.len(), before.len() + 1);
        assert!(before.iter().all(|id| after.contains(id)));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_entry_does_not_stop_retiring_files_elsewhere() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("unreadable-entry");
        write_track(&root.join("keep.mp3"), "Keep", "A", "Alb", 100);
        write_track(&root.join("gone.mp3"), "Gone", "A", "Alb", 120);
        // A dangling link fails to be read, whoever runs the test.
        std::os::unix::fs::symlink(root.join("nowhere"), root.join("broken")).unwrap();
        db.upsert_track(&local_track(root.join("broken/hidden.mp3")), 0)
            .unwrap();
        let progress = ScanProgress::default();
        let dirs = std::slice::from_ref(&root);
        scan(&db, dirs, &progress);
        fs::remove_file(root.join("gone.mp3")).unwrap();

        let report = scan(&db, dirs, &progress);
        assert_eq!(report.roots[0].status, RootStatus::Incomplete);
        assert_eq!(db.missing_count(), 1);
        assert_eq!(db.track_count(Some("local")), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_reached_through_a_symlink_is_not_indexed_twice() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("symlinks");
        write_track(&root.join("real/x.mp3"), "X", "A", "Alb", 100);
        std::os::unix::fs::symlink(root.join("real"), root.join("alias")).unwrap();
        // A link back up to the root must not make the walk look incomplete.
        std::os::unix::fs::symlink(&root, root.join("real/up")).unwrap();

        let report = scan(&db, std::slice::from_ref(&root), &ScanProgress::default());
        assert_eq!(report.added(), 1);
        assert_eq!(report.roots[0].status, RootStatus::Scanned);
        assert_eq!(db.track_count(Some("local")), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn watcher_batches_keep_a_moved_files_row() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("watcher-move");
        write_track(&root.join("a").join("one.mp3"), "One", "A", "Alb", 100);
        write_track(&root.join("a").join("two.mp3"), "Two", "A", "Alb", 110);
        scan(&db, std::slice::from_ref(&root), &ScanProgress::default());
        let id = db
            .track_by_path(&root.join("a").join("one.mp3").to_string_lossy())
            .unwrap()
            .unwrap()
            .id;

        fs::rename(
            root.join("a").join("one.mp3"),
            root.join("a").join("uno.mp3"),
        )
        .unwrap();
        let changed = LibraryScanner::scan_paths_with(
            &db,
            &[
                root.join("a").join("one.mp3"),
                root.join("a").join("uno.mp3"),
            ],
            &fake_probe,
        )
        .unwrap();
        assert_eq!(
            changed,
            [
                root.join("a").join("one.mp3"),
                root.join("a").join("uno.mp3")
            ]
        );
        let moved = db
            .track_by_path(&root.join("a").join("uno.mp3").to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(moved.id, id);
        assert_eq!((db.track_count(Some("local")), db.missing_count()), (2, 0));
        fs::remove_dir_all(root).unwrap();
    }
}
