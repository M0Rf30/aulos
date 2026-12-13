// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Scans directories for audio files and extracts metadata via symphonia
//! (see `super::tags`).

use super::scan_progress::ScanProgress;
use super::tags;
use super::{Track, db::LibraryDb};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use walkdir::WalkDir;

/// Scans music directories and populates the library database.
pub struct LibraryScanner;

/// Upserts per transaction during a full scan.
const UPSERT_BATCH: usize = 200;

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

impl LibraryScanner {
    /// Scan the given directories and upsert tracks into the database.
    /// Returns the number of new or updated tracks.
    ///
    /// `progress` is reset, then filled with the number of audio files found
    /// (a first, cheap walk) and advanced as each one is processed.
    #[tracing::instrument(skip(db, progress), level = "debug")]
    pub fn scan(
        db: &LibraryDb,
        dirs: &[PathBuf],
        progress: &ScanProgress,
    ) -> Result<usize, String> {
        let mut count = 0;
        let mut complete_roots = Vec::new();
        let known_mtimes = db.track_mtimes("local")?;

        progress.reset();
        let roots: Vec<&PathBuf> = dirs.iter().filter(|d| Self::is_usable_root(d)).collect();
        for dir in &roots {
            progress.set_root(dir);
            let found = WalkDir::new(dir)
                .follow_links(true)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|e| Self::is_audio_file(e.path()))
                .count();
            progress.add_total(found);
        }

        // Paths the walk reached; anything under a complete root that is
        // not here is gone, with no second stat pass over the database.
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for dir in roots {
            progress.set_root(dir);
            let mut complete = true;
            let mut found_audio = false;
            // Files that are new or changed, probed in parallel below.
            let mut todo: Vec<(PathBuf, i64)> = Vec::new();
            for entry in WalkDir::new(dir).follow_links(true) {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        tracing::warn!(
                            "Failed to traverse music directory {}: {error}",
                            dir.display()
                        );
                        complete = false;
                        continue;
                    }
                };
                let path = entry.path();
                if !Self::is_audio_file(path) {
                    continue;
                }
                found_audio = true;

                let metadata = match std::fs::metadata(path) {
                    Ok(metadata) => metadata,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        progress.advance();
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!("Cannot access track {}: {error}", path.display());
                        seen.insert(path.to_string_lossy().into_owned());
                        complete = false;
                        progress.advance();
                        continue;
                    }
                };
                let mtime = modified_millis(&metadata);

                let path_str = path.to_string_lossy();
                seen.insert(path_str.clone().into_owned());
                if known_mtimes.get(path_str.as_ref()) == Some(&mtime) {
                    progress.advance();
                    continue;
                }
                todo.push((path.to_path_buf(), mtime));
            }

            for chunk in todo.chunks(UPSERT_BATCH) {
                let probed = Self::probe_parallel(chunk, progress);
                db.begin_batch()?;
                for ((path, mtime), result) in chunk.iter().zip(probed) {
                    match result {
                        Ok(track) => match db.upsert_track(&track, *mtime) {
                            Ok(()) => count += 1,
                            Err(e) => {
                                tracing::error!("Failed to insert track {}: {e}", path.display());
                            }
                        },
                        Err(e) => {
                            tracing::warn!("Failed to read metadata for {}: {e}", path.display());
                        }
                    }
                }
                db.commit_batch()?;
            }
            // An existing root with no audio at all is most likely an
            // unmounted drive or share: pruning would cascade-delete
            // playlists, history and favourites, so leave it alone.
            if complete && !found_audio {
                tracing::warn!(
                    "Music root {} has no audio files; keeping its tracks",
                    dir.display()
                );
            } else if complete {
                complete_roots.push(dir.clone());
            }
        }

        let removed = db.remove_local_tracks_beneath(&complete_roots, |path| {
            !seen.contains(path.to_string_lossy().as_ref())
        })?;
        if removed > 0 {
            tracing::info!("Removed {removed} missing tracks from library");
        }
        Ok(count)
    }

    /// Read the tags of `files` on a few worker threads (tag probing is
    /// IO- and parse-bound and was strictly serial), in input order.
    fn probe_parallel(
        files: &[(PathBuf, i64)],
        progress: &ScanProgress,
    ) -> Vec<Result<Track, String>> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let workers = std::thread::available_parallelism()
            .map_or(2, std::num::NonZero::get)
            .clamp(1, 8)
            .min(files.len().max(1));
        let next = AtomicUsize::new(0);
        let results = std::sync::Mutex::new(
            std::iter::repeat_with(|| None)
                .take(files.len())
                .collect::<Vec<Option<Result<Track, String>>>>(),
        );
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((path, _)) = files.get(i) else { break };
                        let result = Self::read_metadata(path);
                        progress.advance();
                        if let Ok(mut all) = results.lock() {
                            all[i] = Some(result);
                        }
                    }
                });
            }
        });
        results
            .into_inner()
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.unwrap_or_else(|| Err("probe worker ended early".to_string())))
            .collect()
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
    /// - If the file no longer exists, remove it from the database.
    ///
    /// Returns the number of tracks added, updated, or removed.
    #[tracing::instrument(skip(db), level = "debug")]
    pub fn scan_paths(db: &LibraryDb, paths: &[PathBuf]) -> Result<usize, String> {
        Self::scan_paths_changed(db, paths).map(|changed| changed.len())
    }

    /// [`Self::scan_paths`], returning the path of every track that was
    /// added, updated or removed.
    pub fn scan_paths_changed(db: &LibraryDb, paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
        let mut changed: Vec<PathBuf> = Vec::new();

        // A renamed folder arrives as a gone dir plus a new one: re-point the
        // tracks first so they keep their ids (playlists, favorites, history).
        changed.extend(Self::relocate_renamed(db, paths));

        for path in paths {
            if path.is_dir() {
                // A created or moved-in folder: index the audio beneath it.
                for entry in WalkDir::new(path)
                    .follow_links(true)
                    .into_iter()
                    .filter_map(Result::ok)
                {
                    if entry.file_type().is_file() && Self::scan_file(db, entry.path()) > 0 {
                        changed.push(entry.path().to_path_buf());
                    }
                }
            } else if path.exists() {
                if Self::scan_file(db, path) > 0 {
                    changed.push(path.clone());
                }
            } else if Self::is_audio_file(path) {
                // File was deleted — remove from database.
                let path_str = path.to_string_lossy();
                if db.get_track_mtime(&path_str).is_some() {
                    if let Err(e) = db.remove_track_by_path(&path_str) {
                        tracing::error!("Failed to remove track {}: {e}", path.display());
                    } else {
                        changed.push(path.clone());
                    }
                }
            } else {
                // A deleted or moved-away folder: drop what was beneath it.
                match db.remove_local_tracks_under(path) {
                    // The folder itself stands for the tracks beneath it.
                    Ok(n) => changed.extend((n > 0).then(|| path.clone())),
                    Err(e) => tracing::error!("Failed to remove {}: {e}", path.display()),
                }
            }
        }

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
        for dir in &arrived_dirs {
            for entry in WalkDir::new(dir)
                .follow_links(true)
                .into_iter()
                .filter_map(Result::ok)
            {
                let file = entry.path();
                if entry.file_type().is_file()
                    && Self::is_audio_file(file)
                    && db.get_track_mtime(&file.to_string_lossy()).is_none()
                {
                    let mtime = std::fs::metadata(file).map_or(0, |m| modified_millis(&m));
                    arrived.push((file.to_path_buf(), mtime));
                }
            }
        }
        db.relocate_renamed_tracks(&gone, &arrived_dirs, &arrived)
            .unwrap_or_else(|e| {
                tracing::error!("Failed to re-point renamed tracks: {e}");
                Vec::new()
            })
    }

    /// Add or update one existing file; returns `1` when the library changed.
    fn scan_file(db: &LibraryDb, path: &Path) -> usize {
        if !Self::is_audio_file(path) {
            return 0;
        }
        let mtime = std::fs::metadata(path).map_or(0, |m| modified_millis(&m));

        let path_str = path.to_string_lossy();
        if db.get_track_mtime(&path_str) == Some(mtime) {
            return 0; // File hasn't changed
        }
        match Self::read_metadata(path) {
            Ok(track) => match db.upsert_track(&track, mtime) {
                Ok(()) => return 1,
                Err(e) => tracing::error!("Failed to upsert track {}: {e}", path.display()),
            },
            Err(e) => tracing::warn!("Failed to read metadata for {}: {e}", path.display()),
        }
        0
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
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

    #[test]
    fn unavailable_root_preserves_existing_tracks() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("missing-root");
        db.upsert_track(&local_track(root.join("gone.mp3")), 0)
            .unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(
            LibraryScanner::scan(&db, &[root], &ScanProgress::default()).unwrap(),
            0
        );
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
    }

    #[test]
    fn successful_root_scan_removes_deleted_tracks() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("deleted-track");
        db.upsert_track(&local_track(root.join("gone.mp3")), 0)
            .unwrap();
        // Another audio file (unreadable, so never indexed) shows the root
        // is really mounted.
        fs::write(root.join("kept.mp3"), b"not audio").unwrap();

        LibraryScanner::scan(&db, std::slice::from_ref(&root), &ScanProgress::default()).unwrap();
        assert!(db.all_tracks(None).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_root_preserves_existing_tracks() {
        let db = LibraryDb::open_memory().unwrap();
        let root = temp_root("empty-root");
        db.upsert_track(&local_track(root.join("gone.mp3")), 0)
            .unwrap();

        LibraryScanner::scan(&db, std::slice::from_ref(&root), &ScanProgress::default()).unwrap();
        assert_eq!(db.all_tracks(None).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
