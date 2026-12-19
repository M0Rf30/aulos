// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Live progress of a library scan: how many of the audio files found were
//! processed, and which music folder is being walked.
//!
//! The scanner runs on a blocking thread and updates a shared
//! [`ScanProgress`]; a UI reads [`ScanProgress::snapshot`] every frame while
//! `LibraryState::scanning` is set, so no events cross threads per file.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Shared counters of the running scan.
#[derive(Debug, Default)]
pub struct ScanProgress {
    done: AtomicUsize,
    total: AtomicUsize,
    root: Mutex<String>,
    report: Mutex<Option<ScanReport>>,
}

/// How a music folder fared in a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootStatus {
    /// Walked completely; what is no longer there was marked missing.
    Scanned,
    /// The folder does not exist or cannot be read (an unplugged drive, a
    /// share that is not mounted). Its tracks were left as they are.
    Unavailable,
    /// Part of another configured folder, which scanned it.
    NestedIn(PathBuf),
    /// No audio file at all: most likely not mounted. Its tracks were left
    /// as they are.
    Empty,
    /// `gone` of the `known` tracks of the folder were not found, too many
    /// to be deletions: they were left as they are. Scanning again confirms
    /// that they are gone.
    MostlyGone { gone: usize, known: usize },
    /// Some part of the folder could not be read, so nothing was marked
    /// missing.
    Incomplete,
}

/// What a scan did within one music folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootReport {
    pub path: PathBuf,
    pub status: RootStatus,
    /// Audio files found.
    pub files: usize,
    /// Tracks new to the library.
    pub added: usize,
    /// Tracks read again because the file changed.
    pub updated: usize,
    /// Files that took over the entry of a moved or renamed one.
    pub relocated: usize,
    /// Missing tracks whose file came back.
    pub revived: usize,
    /// Tracks whose file is gone, now marked missing.
    pub missing: usize,
    /// Files that could not be read.
    pub unreadable: usize,
}

impl RootReport {
    /// A folder the scan has not done anything in (yet).
    #[must_use]
    pub fn new(path: PathBuf, status: RootStatus) -> Self {
        Self {
            path,
            status,
            files: 0,
            added: 0,
            updated: 0,
            relocated: 0,
            revived: 0,
            missing: 0,
            unreadable: 0,
        }
    }
}

/// The outcome of a library scan, per music folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub roots: Vec<RootReport>,
    /// Tracks marked missing because their folder is no longer in the
    /// library.
    pub removed_folders: usize,
    /// Tracks deleted for good after being missing for a long time.
    pub purged: usize,
    /// Unix seconds the scan ended.
    pub finished_at: i64,
}

impl ScanReport {
    fn sum(&self, field: impl Fn(&RootReport) -> usize) -> usize {
        self.roots.iter().map(field).sum()
    }

    #[must_use]
    pub fn added(&self) -> usize {
        self.sum(|r| r.added)
    }

    #[must_use]
    pub fn updated(&self) -> usize {
        self.sum(|r| r.updated)
    }

    #[must_use]
    pub fn relocated(&self) -> usize {
        self.sum(|r| r.relocated)
    }

    #[must_use]
    pub fn revived(&self) -> usize {
        self.sum(|r| r.revived)
    }

    /// Tracks marked missing, including those of removed folders.
    #[must_use]
    pub fn missing(&self) -> usize {
        self.sum(|r| r.missing) + self.removed_folders
    }

    #[must_use]
    pub fn unreadable(&self) -> usize {
        self.sum(|r| r.unreadable)
    }

    /// How many tracks the scan added, changed, moved, brought back, hid or
    /// deleted: `0` means what the library shows is unchanged.
    #[must_use]
    pub fn changed(&self) -> usize {
        self.added()
            + self.updated()
            + self.relocated()
            + self.revived()
            + self.missing()
            + self.purged
    }

    /// The report of folder `path`.
    #[must_use]
    pub fn root(&self, path: &Path) -> Option<&RootReport> {
        self.roots.iter().find(|r| r.path == path)
    }
}

/// A consistent-enough reading of a [`ScanProgress`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScanSnapshot {
    /// Audio files processed so far.
    pub done: usize,
    /// Audio files found; `0` while the folders are still being counted.
    pub total: usize,
    /// The music folder being scanned, with the home directory shown as
    /// `~` (e.g. `~/Music`); empty when no scan has started.
    pub root: String,
}

impl ScanSnapshot {
    /// Fraction done in `0.0..=1.0`, or `None` while the total is unknown.
    #[must_use]
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f32 / self.total as f32).min(1.0))
    }
}

impl ScanProgress {
    /// Forget the previous scan: nothing counted, no folder.
    pub fn reset(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.root.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The folder now being scanned.
    pub fn set_root(&self, root: &Path) {
        *self.root.lock().unwrap_or_else(|e| e.into_inner()) = tilde(root);
    }

    /// `n` more audio files were found.
    pub fn add_total(&self, n: usize) {
        self.total.fetch_add(n, Ordering::Relaxed);
    }

    /// One more audio file was processed.
    pub fn advance(&self) {
        self.advance_by(1);
    }

    /// `n` more audio files were processed.
    pub fn advance_by(&self, n: usize) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }

    /// Keeps the outcome of the scan that just ended.
    pub fn set_report(&self, report: ScanReport) {
        *self.report.lock().unwrap_or_else(|e| e.into_inner()) = Some(report);
    }

    /// The outcome of the last scan that ended, if any.
    #[must_use]
    pub fn last_report(&self) -> Option<ScanReport> {
        self.report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The current counters.
    #[must_use]
    pub fn snapshot(&self) -> ScanSnapshot {
        ScanSnapshot {
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            root: self.root.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        }
    }
}

/// `path` with the home directory replaced by `~`.
fn tilde(path: &Path) -> String {
    if let Some(home) = dirs::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rest.display())
        };
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_fraction() {
        let p = ScanProgress::default();
        assert_eq!(p.snapshot().fraction(), None);
        p.add_total(4);
        p.advance();
        let s = p.snapshot();
        assert_eq!((s.done, s.total), (1, 4));
        assert_eq!(s.fraction(), Some(0.25));
        p.reset();
        assert_eq!(p.snapshot(), ScanSnapshot::default());
    }

    #[test]
    fn root_shows_the_home_directory_as_tilde() {
        let p = ScanProgress::default();
        if let Some(home) = dirs::home_dir() {
            p.set_root(&home.join("Music"));
            assert_eq!(p.snapshot().root, "~/Music");
            p.set_root(&home);
            assert_eq!(p.snapshot().root, "~");
        }
        p.set_root(Path::new("/srv/music"));
        assert_eq!(p.snapshot().root, "/srv/music");
    }
}
