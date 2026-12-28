// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Snapshots of the database file: before a migration that rewrites rows,
//! and a rolling daily copy so a damaged `library.db` costs at most a day of
//! favourites, ratings, plays and playlists.
//!
//! Snapshots are made with `VACUUM INTO`, which writes a consistent, compact
//! copy of a live WAL database in one statement.

use super::LibraryDb;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// Daily backups kept.
#[cfg(not(target_arch = "wasm32"))]
pub const DAILY_BACKUPS_KEPT: usize = 7;

/// Writes a snapshot of `conn`'s database to `dest`. It is written beside it
/// and renamed into place, so an interrupted or failed one neither passes for
/// a backup nor replaces an earlier one.
pub(super) fn vacuum_into(conn: &Connection, dest: &Path) -> Result<(), String> {
    let mut partial = dest.as_os_str().to_owned();
    partial.push(".tmp");
    let partial = PathBuf::from(partial);
    // Left by an interrupted run: `VACUUM INTO` refuses an existing file.
    let _ = std::fs::remove_file(&partial);
    let written = conn
        .execute("VACUUM INTO ?1", [partial.to_string_lossy().as_ref()])
        .map_err(|e| e.to_string())
        .and_then(|_| std::fs::rename(&partial, dest).map_err(|e| e.to_string()))
        .map_err(|e| format!("Backup error: {e}"));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

/// Best-effort snapshot next to the database file as `<file>.<label>.bak`
/// (kept once: an existing one is the older, and so safer, copy). A failure
/// is logged, not fatal: refusing to start over a missing backup would be
/// worse than the migration it guards.
pub(super) fn snapshot(conn: &Connection, db_path: Option<&Path>, label: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(db_path) = db_path else { return };
        let mut dest = db_path.as_os_str().to_owned();
        dest.push(format!(".{label}.bak"));
        let dest = PathBuf::from(dest);
        if dest.exists() {
            return;
        }
        match vacuum_into(conn, &dest) {
            Ok(()) => tracing::info!(
                "Library database saved to {} before {label}",
                dest.display()
            ),
            Err(e) => tracing::warn!("Library database not saved before {label}: {e}"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (conn, db_path, label);
}

impl LibraryDb {
    /// Writes a snapshot of the whole database to `dest`.
    pub fn backup_to(&self, dest: &Path) -> Result<(), String> {
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Backup error: {e}"))?;
        }
        vacuum_into(&self.conn, dest)
    }

    /// Makes today's backup in `dir` (`library-YYYY-MM-DD.db`) unless there
    /// already is one, and deletes all but the newest `keep`. Returns the
    /// file written.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn daily_backup(&self, dir: &Path, keep: usize) -> Result<Option<PathBuf>, String> {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let dest = dir.join(format!("library-{today}.db"));
        let written = if dest.exists() {
            None
        } else {
            self.backup_to(&dest)?;
            Some(dest)
        };
        let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("Backup error: {e}"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("library-") && n.ends_with(".db"))
            })
            .collect();
        // Date-stamped names sort chronologically.
        backups.sort();
        let excess = backups.len().saturating_sub(keep);
        for old in backups.into_iter().take(excess) {
            if let Err(e) = std::fs::remove_file(&old) {
                tracing::warn!("Old backup {} not removed: {e}", old.display());
            }
        }
        Ok(written)
    }
}
