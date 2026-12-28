// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! SQLite-backed music library database.
//!
//! - [`schema`]: base tables and the table of versioned migrations;
//! - [`pool`]: connection reuse;
//! - [`rows`]: the track column list and row mapping every track query shares;
//! - [`tracks`]: scanner upserts, remote cache, library, search, favourites;
//! - [`missing`]: files that went missing, moved files, album grouping;
//! - [`playlists`], [`smart`], [`covers`], [`remote`]: their tables;
//! - [`backup`], [`userdata`]: snapshots and the portable export of what a
//!   user built (favourites, ratings, plays, playlists).

mod backup;
mod covers;
mod missing;
mod playlists;
mod pool;
mod remote;
mod rows;
mod schema;
mod smart;
mod tracks;
mod userdata;

#[cfg(not(target_arch = "wasm32"))]
pub use backup::DAILY_BACKUPS_KEPT;
pub use missing::{
    KnownFile, MAX_AUTO_PURGE_SHARE, MISSING_RETENTION_SECS, MissingTrack, ProbeFailure,
};
pub use schema::LATEST_SCHEMA_VERSION;
pub use tracks::{FileStamp, Upserted};
pub use userdata::{ExportSummary, UserData, UserDataSummary};

pub(in crate::library) use rows::track_columns;

use pool::PooledConnection;
use rusqlite::Connection;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Database files whose schema/migrations already ran in this process.
fn ready_paths() -> &'static Mutex<HashSet<PathBuf>> {
    static READY: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    &READY
}

fn schema_is_ready(path: &Path) -> bool {
    ready_paths()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(path)
}

fn mark_schema_ready(path: &Path) {
    ready_paths()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf());
}

/// The music library database.
pub struct LibraryDb {
    pub(in crate::library) conn: PooledConnection,
    /// Albums (provider, name) whose tracks changed in the open batch,
    /// awaiting [`LibraryDb::regroup_pending`].
    pending_regroup: RefCell<HashSet<(String, String)>>,
}

/// Why [`LibraryDb::open_or_recover`] moved the database file away.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct Recovered {
    /// Where the unusable file was kept.
    pub kept_as: PathBuf,
    /// What was wrong with it.
    pub reason: String,
}

impl LibraryDb {
    fn from_connection(conn: PooledConnection) -> Self {
        Self {
            conn,
            pending_regroup: RefCell::default(),
        }
    }

    /// Open or create the database at the given path.
    ///
    /// The schema script and migrations run only the first time a given
    /// database file is opened in this process; later opens (every Home
    /// load, smart-playlist switch, `record_play`, ...) take an idle
    /// connection from the pool or open one. If the file has disappeared in
    /// the meantime it is initialised again.
    pub fn open(db_path: &Path) -> Result<Self, String> {
        // In the browser the database lives in memory (SQLite's default VFS
        // there), shared by name between connections, so there is no file
        // that could have disappeared.
        let backing_present = cfg!(target_arch = "wasm32") || db_path.exists();
        if !backing_present {
            // Idle connections would keep serving the deleted file.
            pool::forget(db_path);
        }
        let already_initialised = backing_present && schema_is_ready(db_path);
        if already_initialised && let Some(conn) = PooledConnection::checkout(db_path) {
            return Ok(Self::from_connection(conn));
        }
        let mut conn = Connection::open(db_path).map_err(|e| format!("DB open error: {e}"))?;
        Self::configure_connection(&mut conn)?;
        if already_initialised {
            return Ok(Self::from_connection(PooledConnection::pooled(
                conn, db_path,
            )));
        }
        // One first open at a time: two connections running the migration
        // chain together could both pass a `column_exists` check and the
        // second `ALTER TABLE ADD COLUMN` would fail. The second waits, then
        // finds the schema ready.
        static INIT_LOCK: Mutex<()> = Mutex::new(());
        let _init = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if backing_present && schema_is_ready(db_path) {
            return Ok(Self::from_connection(PooledConnection::pooled(
                conn, db_path,
            )));
        }
        conn.execute_batch(schema::SCHEMA_BASE)
            .map_err(|e| format!("DB init error: {e}"))?;
        schema::migrate(&conn, Some(db_path))?;
        mark_schema_ready(db_path);
        Ok(Self::from_connection(PooledConnection::pooled(
            conn, db_path,
        )))
    }

    /// [`Self::open`], and when the file is not a usable database (damaged,
    /// or not readable as SQLite) move it aside as `<file>.bad` (with its
    /// `-wal`/`-shm` leftovers) and start a fresh one, so a broken file never
    /// leaves the library unavailable. A database written by a newer Aulos is
    /// not damaged and is never moved: its error is returned as it is.
    ///
    /// Returns what was moved, if anything, for the caller to tell the user.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_or_recover(db_path: &Path) -> Result<(Self, Option<Recovered>), String> {
        let reason = match Self::open(db_path) {
            Ok(db) => match db.integrity_check() {
                Ok(()) => return Ok((db, None)),
                Err(reason) => {
                    drop(db);
                    reason
                }
            },
            Err(e) if e.starts_with(schema::NEWER_SCHEMA_PREFIX) => return Err(e),
            Err(e) => e,
        };
        // Other failures (a busy or read-only file, a full disk) would hit
        // the fresh file too: only an unreadable one is set aside.
        if !(reason.contains("not a database")
            || reason.contains("malformed")
            || reason.contains("corrupt")
            || reason.contains("integrity"))
        {
            return Err(reason);
        }
        pool::forget(db_path);
        ready_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(db_path);
        let kept_as = tagcore::fsutil::set_aside(db_path)
            .map_err(|e| format!("{reason}; and the file could not be moved aside: {e}"))?;
        // The write-ahead log may hold committed changes: it goes with the
        // file it belongs to. It must not stay, or the new one would take it.
        for suffix in ["-wal", "-shm"] {
            let mut leftover = db_path.as_os_str().to_owned();
            leftover.push(suffix);
            let mut kept = kept_as.as_os_str().to_owned();
            kept.push(suffix);
            if std::fs::rename(&leftover, kept).is_err() {
                let _ = std::fs::remove_file(leftover);
            }
        }
        tracing::error!(
            "Library database unusable ({reason}); kept as {}, starting a new one",
            kept_as.display()
        );
        let db = Self::open(db_path)?;
        Ok((db, Some(Recovered { kept_as, reason })))
    }

    /// `PRAGMA quick_check`: whether the file's structure is sound.
    #[cfg(not(target_arch = "wasm32"))]
    fn integrity_check(&self) -> Result<(), String> {
        let verdict: String = self
            .conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(|e| format!("DB integrity check error: {e}"))?;
        if verdict == "ok" {
            Ok(())
        } else {
            Err(format!("DB integrity check failed: {verdict}"))
        }
    }

    /// The database file backing this connection (`None` in memory).
    pub fn file_path(&self) -> Option<PathBuf> {
        self.conn
            .path()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    }

    /// Open an in-memory database (useful for tests).
    pub fn open_memory() -> Result<Self, String> {
        let mut conn = Connection::open_in_memory().map_err(|e| format!("DB error: {e}"))?;
        Self::configure_connection(&mut conn)?;
        conn.execute_batch(schema::SCHEMA_BASE)
            .map_err(|e| format!("DB init error: {e}"))?;
        schema::migrate(&conn, None)?;
        Ok(Self::from_connection(PooledConnection::detached(conn)))
    }

    fn configure_connection(conn: &mut Connection) -> Result<(), String> {
        // WAL enables concurrent reads during background scans;
        // synchronous=NORMAL reduces fsync overhead; a 32 MB page cache and
        // memory-mapped reads keep the library load off the disk; temporary
        // b-trees (ORDER BY, GROUP BY) stay in memory.
        conn.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-32000;
             PRAGMA temp_store=MEMORY;
             PRAGMA mmap_size=268435456;
             PRAGMA busy_timeout=5000;",
        )
        .map_err(|e| format!("DB PRAGMA error: {e}"))?;

        let foreign_keys: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .map_err(|e| format!("DB foreign key verification error: {e}"))?;
        if foreign_keys != 1 {
            return Err("DB foreign keys could not be enabled".to_string());
        }
        super::smart_playlist::register_sql_functions(conn)
            .map_err(|e| format!("DB function registration error: {e}"))?;
        // The browser keeps the database in memory; every commit is a reason
        // to save a new snapshot of it.
        #[cfg(target_arch = "wasm32")]
        let _ = conn.commit_hook(Some(|| {
            crate::web_fs::persist::mark_dirty();
            false
        }));
        Ok(())
    }

    /// Lets SQLite refresh its statistics after a bulk change, and folds the
    /// write-ahead log back into the file so it does not grow without bound.
    pub fn optimize(&self) {
        let _ = self.conn.execute_batch("PRAGMA optimize;");
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }

    /// Deletes the file at `path` and every idle connection to it, as the
    /// reverse of [`Self::open`] (for tests and recovery).
    #[cfg(test)]
    pub(crate) fn forget(path: &Path) {
        pool::forget(path);
        ready_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
    }
}

#[cfg(test)]
mod tests;
