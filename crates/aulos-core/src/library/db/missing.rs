// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Files that went missing.
//!
//! A local file that vanishes is not deleted from the database: its row is
//! marked (`missing_since`) and left out of every library query, with its
//! favourite flag, rating, play history and playlist entries intact. A file
//! that comes back, or turns up elsewhere with the same tags, duration and
//! size (a move or a rename), revives the same row (see
//! [`LibraryDb::upsert_scanned`]), so unplugging a drive or reorganising
//! folders never costs anyone their data. Only a purge removes rows for good:
//! the user's, or the automatic one for rows missing for
//! [`MISSING_RETENTION_SECS`] that never accounts for a large part of the
//! library at once (a drive gone for good is the user's call).
//!
//! The same module keeps the album grouping column (`group_artist`) in step
//! with the rows, and the files that could not be probed.

use super::LibraryDb;
use crate::library::compilations::{GroupRow, VARIOUS_ARTISTS, detect_compilations};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How long a missing row is kept before the scan purges it.
pub const MISSING_RETENTION_SECS: i64 = 60 * 24 * 3600;

/// The largest share of the local library an automatic purge may remove at
/// once; more than that looks like a drive that is gone, not files deleted.
pub const MAX_AUTO_PURGE_SHARE: f64 = 0.2;

/// What the database knows of a local file, to tell if it changed.
#[derive(Debug, Clone, Copy)]
pub struct KnownFile {
    pub id: i64,
    pub mtime: i64,
    /// Size in bytes; `0` when not recorded yet.
    pub size: i64,
    /// The row is marked missing.
    pub missing: bool,
}

/// A track whose file is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingTrack {
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Unix seconds it was found missing.
    pub missing_since: i64,
    pub is_favorite: bool,
    pub rating: Option<u8>,
}

/// A file that could not be read, as it was when it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeFailure {
    pub mtime: i64,
    pub size: i64,
    pub error: String,
}

/// Whether the stored `path` lies beneath directory `dir`: after it comes a
/// separator (either kind: a library may hold Windows paths read on another
/// system), so `/m/a_b` is not beneath `/m/a`, and case counts.
fn is_beneath(path: &str, dir: &Path) -> bool {
    let dir = dir.to_string_lossy();
    let dir = dir.trim_end_matches(['/', '\\']);
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with(['/', '\\']))
}

/// Placeholders for `n` bound ids: `?1,?2,...`.
fn placeholders(n: usize) -> String {
    (1..=n)
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Recomputes `group_artist` of every row of every provider.
pub(super) fn regroup_all(conn: &Connection) -> Result<(), String> {
    let providers: Vec<String> = conn
        .prepare("SELECT DISTINCT provider FROM tracks")
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| format!("Regroup error: {e}"))?;
    for provider in providers {
        regroup(conn, &provider, None)?;
    }
    Ok(())
}

/// Recomputes `group_artist` of `provider`'s live rows, of the albums named
/// in `albums` or of all of them: the album artist, or "Various Artists" for
/// the albums [`detect_compilations`] finds.
pub(super) fn regroup(
    conn: &Connection,
    provider: &str,
    albums: Option<&[String]>,
) -> Result<(), String> {
    struct Row {
        id: i64,
        path: PathBuf,
        artist: String,
        album_artist: String,
        album: String,
        group: String,
    }
    let read = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
        Ok(Row {
            id: row.get(0)?,
            path: PathBuf::from(row.get::<_, String>(1)?),
            artist: row.get(2)?,
            album_artist: row.get(3)?,
            album: row.get(4)?,
            group: row.get(5)?,
        })
    };
    let columns = "id, path, artist, album_artist, album, group_artist";
    let rows: Vec<Row> = match albums {
        None => conn
            .prepare(&format!(
                "SELECT {columns} FROM tracks
                 WHERE provider = ?1 AND missing_since = 0 AND album != ''"
            ))
            .and_then(|mut q| q.query_map(params![provider], read)?.collect())
            .map_err(|e| format!("Regroup error: {e}"))?,
        Some(names) => {
            let mut rows = Vec::new();
            let mut stmt = conn
                .prepare_cached(&format!(
                    "SELECT {columns} FROM tracks
                     WHERE provider = ?1 AND album = ?2 AND missing_since = 0"
                ))
                .map_err(|e| format!("Regroup error: {e}"))?;
            for name in names.iter().filter(|n| !n.is_empty()) {
                let found = stmt
                    .query_map(params![provider, name], read)
                    .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
                    .map_err(|e| format!("Regroup error: {e}"))?;
                rows.extend(found);
            }
            rows
        }
    };
    if rows.is_empty() {
        return Ok(());
    }
    let group_rows: Vec<GroupRow<'_>> = rows
        .iter()
        .map(|r| GroupRow {
            album: &r.album,
            artist: &r.artist,
            album_artist: &r.album_artist,
            path: &r.path,
        })
        .collect();
    let compilations: HashSet<usize> = detect_compilations(&group_rows).into_iter().collect();
    let mut update = conn
        .prepare_cached("UPDATE tracks SET group_artist = ?1 WHERE id = ?2")
        .map_err(|e| format!("Regroup error: {e}"))?;
    for (i, row) in rows.iter().enumerate() {
        let wanted = if compilations.contains(&i) {
            VARIOUS_ARTISTS
        } else {
            row.album_artist.as_str()
        };
        if row.group != wanted {
            update
                .execute(params![wanted, row.id])
                .map_err(|e| format!("Regroup error: {e}"))?;
        }
    }
    Ok(())
}

fn confirmation_key(root: &Path) -> String {
    format!("mostly_gone:{}", root.to_string_lossy())
}

impl LibraryDb {
    /// Remembers that the albums named `albums` of `provider` changed, to be
    /// regrouped by [`Self::regroup_pending`].
    pub(super) fn queue_regroup(&self, provider: &str, album: &str) {
        if !album.is_empty() {
            self.pending_regroup
                .borrow_mut()
                .insert((provider.to_owned(), album.to_owned()));
        }
    }

    /// Regroups the albums touched since the last call, so a compilation is
    /// recognised (or stops being one) as soon as its tracks change.
    pub(super) fn regroup_pending(&self) -> Result<(), String> {
        let pending = std::mem::take(&mut *self.pending_regroup.borrow_mut());
        let mut by_provider: HashMap<String, Vec<String>> = HashMap::new();
        for (provider, album) in pending {
            by_provider.entry(provider).or_default().push(album);
        }
        for (provider, albums) in by_provider {
            regroup(&self.conn, &provider, Some(&albums))?;
        }
        Ok(())
    }

    /// Whether the last scan of the music folder `root` found most of it
    /// gone and left it alone, so that a scan finding the same is believed.
    pub fn awaits_confirmation(&self, root: &Path) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM library_meta WHERE key = ?1)",
                params![confirmation_key(root)],
                |row| row.get(0),
            )
            .map_err(|e| format!("Confirmation query error: {e}"))
    }

    /// Records what [`Self::awaits_confirmation`] answers for `root`.
    pub fn set_awaits_confirmation(&self, root: &Path, waiting: bool) -> Result<(), String> {
        let sql = if waiting {
            "INSERT OR REPLACE INTO library_meta (key, value) VALUES (?1, 1)"
        } else {
            "DELETE FROM library_meta WHERE key = ?1"
        };
        self.conn
            .execute(sql, params![confirmation_key(root)])
            .map(drop)
            .map_err(|e| format!("Confirmation update error: {e}"))
    }

    /// The database's entry for the local file at `path`.
    pub fn known_file(&self, path: &str) -> Result<Option<KnownFile>, String> {
        self.conn
            .prepare_cached(
                "SELECT id, mtime, size, missing_since FROM tracks
                 WHERE provider = 'local' AND path = ?1",
            )
            .and_then(|mut q| {
                q.query_row(params![path], |row| {
                    Ok(KnownFile {
                        id: row.get(0)?,
                        mtime: row.get(1)?,
                        size: row.get(2)?,
                        missing: row.get::<_, i64>(3)? > 0,
                    })
                })
                .optional()
            })
            .map_err(|e| format!("Known file error: {e}"))
    }

    /// Brings the missing rows `ids` back (their files are there again,
    /// unchanged) and queues their albums for regrouping.
    pub fn revive(&self, ids: &[i64]) -> Result<usize, String> {
        let mut revived = 0;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Revive transaction error: {e}"))?;
        for chunk in ids.chunks(900) {
            let in_list = placeholders(chunk.len());
            let args: Vec<&dyn rusqlite::ToSql> =
                chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
            let albums: Vec<(String, String)> = tx
                .prepare(&format!(
                    "SELECT DISTINCT provider, album FROM tracks
                     WHERE id IN ({in_list}) AND missing_since > 0"
                ))
                .and_then(|mut q| {
                    q.query_map(args.as_slice(), |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect()
                })
                .map_err(|e| format!("Revive error: {e}"))?;
            revived += tx
                .execute(
                    &format!(
                        "UPDATE tracks SET missing_since = 0
                         WHERE id IN ({in_list}) AND missing_since > 0"
                    ),
                    args.as_slice(),
                )
                .map_err(|e| format!("Revive error: {e}"))?;
            for (provider, album) in albums {
                self.queue_regroup(&provider, &album);
            }
        }
        self.regroup_pending()?;
        tx.commit()
            .map_err(|e| format!("Revive commit error: {e}"))?;
        Ok(revived)
    }

    /// Records the size of files indexed before sizes were kept, so they are
    /// not read again to learn it.
    pub fn backfill_sizes(&self, sizes: &[(i64, i64)]) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Size backfill transaction error: {e}"))?;
        {
            let mut update = tx
                .prepare_cached("UPDATE tracks SET size = ?2 WHERE id = ?1")
                .map_err(|e| format!("Size backfill error: {e}"))?;
            for (id, size) in sizes {
                update
                    .execute(params![id, size])
                    .map_err(|e| format!("Size backfill error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Size backfill commit error: {e}"))
    }

    /// Every local file the database knows, by path, missing ones included.
    pub fn known_files(&self) -> Result<HashMap<String, KnownFile>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, id, mtime, size, missing_since FROM tracks WHERE provider = 'local'",
            )
            .map_err(|e| format!("Known files error: {e}"))?;
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                KnownFile {
                    id: row.get(1)?,
                    mtime: row.get(2)?,
                    size: row.get(3)?,
                    missing: row.get::<_, i64>(4)? > 0,
                },
            ))
        })
        .and_then(Iterator::collect)
        .map_err(|e| format!("Known files error: {e}"))
    }

    /// Marks the rows `ids` missing (those not already), and queues their
    /// albums for regrouping. Returns how many were newly marked.
    pub fn mark_missing(&self, ids: &[i64]) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        let now = crate::unix_now().max(1);
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Mark missing transaction error: {e}"))?;
        let mut marked = 0;
        for chunk in ids.chunks(900) {
            // `?1` is the time, the ids start at `?2`.
            let in_list = (2..=chunk.len() + 1)
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(",");
            let mut args: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 1);
            args.push(&now);
            args.extend(chunk.iter().map(|id| id as &dyn rusqlite::ToSql));
            let albums: Vec<(String, String)> = tx
                .prepare(&format!(
                    "SELECT DISTINCT provider, album FROM tracks
                     WHERE id IN ({in_list}) AND missing_since = 0"
                ))
                .and_then(|mut q| {
                    q.query_map(&args[..], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect()
                })
                .map_err(|e| format!("Mark missing error: {e}"))?;
            marked += tx
                .execute(
                    &format!(
                        "UPDATE tracks SET missing_since = ?1
                         WHERE id IN ({in_list}) AND missing_since = 0"
                    ),
                    args.as_slice(),
                )
                .map_err(|e| format!("Mark missing error: {e}"))?;
            for (provider, album) in albums {
                self.queue_regroup(&provider, &album);
            }
        }
        self.regroup_pending()?;
        tx.commit()
            .map_err(|e| format!("Mark missing commit error: {e}"))?;
        Ok(marked)
    }

    /// Marks the live local tracks beneath `roots` that `is_missing` says
    /// are gone. The scanners' (native and browser) way to retire vanished
    /// files; they differ only in how a file's absence is known.
    pub fn mark_missing_beneath(
        &self,
        roots: &[PathBuf],
        is_missing: impl Fn(&Path) -> bool,
    ) -> Result<usize, String> {
        if roots.is_empty() {
            return Ok(0);
        }
        let gone: Vec<i64> = self
            .live_local_paths()?
            .into_iter()
            .filter(|(_, path)| {
                roots.iter().any(|root| is_beneath(path, root)) && is_missing(Path::new(path))
            })
            .map(|(id, _)| id)
            .collect();
        self.mark_missing(&gone)
    }

    /// Marks the live local tracks that are beneath none of `roots`: their
    /// folder is no longer part of the library. A scan retires them, which
    /// also covers a folder removed while no scan was running.
    pub fn mark_missing_outside(&self, roots: &[PathBuf]) -> Result<usize, String> {
        let outside: Vec<i64> = self
            .live_local_paths()?
            .into_iter()
            .filter(|(_, path)| !roots.iter().any(|root| is_beneath(path, root)))
            .map(|(id, _)| id)
            .collect();
        self.mark_missing(&outside)
    }

    /// Marks one local track missing, by path (the watcher saw the file go).
    pub fn mark_missing_path(&self, path: &str) -> Result<(), String> {
        let id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM tracks WHERE provider = 'local' AND path = ?1 AND missing_since = 0",
                params![path],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
            .map_err(|e| format!("Mark missing error: {e}"))?;
        if let Some(id) = id {
            self.mark_missing(&[id])?;
        }
        Ok(())
    }

    /// Marks the live local tracks beneath directory `dir` (a deleted or
    /// moved folder, or one removed from the library) except those beneath
    /// one of `keep`: a folder can be removed while another configured
    /// folder lies inside it. Returns how many were marked.
    pub fn mark_missing_under(&self, dir: &Path, keep: &[PathBuf]) -> Result<usize, String> {
        // Only the paths that can lie beneath `dir` are read (`]` follows both
        // separators): the watcher asks this for every path that went away.
        let prefix = dir.to_string_lossy();
        let prefix = prefix.trim_end_matches(['/', '\\']);
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT id, path FROM tracks
                 WHERE provider = 'local' AND path >= ?1 AND path < ?2 AND missing_since = 0",
            )
            .map_err(|e| format!("Query error: {e}"))?;
        let rows: Vec<(i64, String)> = stmt
            .query_map(params![format!("{prefix}/"), format!("{prefix}]")], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .and_then(Iterator::collect)
            .map_err(|e| format!("Query row error: {e}"))?;
        let ids: Vec<i64> = rows
            .into_iter()
            .filter(|(_, path)| {
                is_beneath(path, dir) && !keep.iter().any(|kept| is_beneath(path, kept))
            })
            .map(|(id, _)| id)
            .collect();
        self.mark_missing(&ids)
    }

    fn live_local_paths(&self) -> Result<Vec<(i64, String)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM tracks WHERE provider = 'local' AND missing_since = 0")
            .map_err(|e| format!("Query error: {e}"))?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .and_then(Iterator::collect)
            .map_err(|e| format!("Query row error: {e}"))
    }

    /// How many local tracks are marked missing.
    pub fn missing_count(&self) -> usize {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM tracks WHERE provider = 'local' AND missing_since > 0",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_or(0, |n| n as usize)
    }

    /// The local tracks marked missing, longest missing first, at most `limit`.
    pub fn missing_tracks(&self, limit: usize) -> Result<Vec<MissingTrack>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, path, title, artist, album, missing_since, is_favorite, rating
                 FROM tracks WHERE provider = 'local' AND missing_since > 0
                 ORDER BY missing_since, path LIMIT ?1",
            )
            .map_err(|e| format!("Missing tracks error: {e}"))?;
        stmt.query_map(params![limit as i64], |row| {
            Ok(MissingTrack {
                id: row.get(0)?,
                path: PathBuf::from(row.get::<_, String>(1)?),
                title: row.get(2)?,
                artist: row.get(3)?,
                album: row.get(4)?,
                missing_since: row.get(5)?,
                is_favorite: row.get::<_, i64>(6)? != 0,
                rating: row.get(7)?,
            })
        })
        .and_then(Iterator::collect)
        .map_err(|e| format!("Missing tracks error: {e}"))
    }

    /// Deletes, for good, the missing rows `ids` (all of them for `None`),
    /// with their favourite flags, ratings, plays and playlist entries.
    pub fn purge_missing(&self, ids: Option<&[i64]>) -> Result<usize, String> {
        match ids {
            None => self
                .conn
                .execute(
                    "DELETE FROM tracks WHERE provider = 'local' AND missing_since > 0",
                    [],
                )
                .map_err(|e| format!("Purge error: {e}")),
            Some(ids) => {
                let tx = self
                    .conn
                    .unchecked_transaction()
                    .map_err(|e| format!("Purge transaction error: {e}"))?;
                let mut removed = 0;
                for chunk in ids.chunks(900) {
                    let args: Vec<&dyn rusqlite::ToSql> =
                        chunk.iter().map(|id| id as &dyn rusqlite::ToSql).collect();
                    removed += tx
                        .execute(
                            &format!(
                                "DELETE FROM tracks WHERE missing_since > 0 AND id IN ({})",
                                placeholders(chunk.len())
                            ),
                            args.as_slice(),
                        )
                        .map_err(|e| format!("Purge error: {e}"))?;
                }
                tx.commit()
                    .map_err(|e| format!("Purge commit error: {e}"))?;
                Ok(removed)
            }
        }
    }

    /// The automatic purge: deletes rows missing for longer than
    /// `retention_secs`, unless they make up more than `max_share` of the
    /// local library (then it deletes nothing: a whole drive that has been
    /// away a while is no cleanup).
    pub fn purge_stale_missing(
        &self,
        retention_secs: i64,
        max_share: f64,
    ) -> Result<usize, String> {
        let cutoff = crate::unix_now() - retention_secs;
        let (stale, total): (i64, i64) = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(missing_since > 0 AND missing_since < ?1), 0), COUNT(*)
                 FROM tracks WHERE provider = 'local'",
                params![cutoff],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| format!("Purge error: {e}"))?;
        if stale == 0 {
            return Ok(0);
        }
        if stale as f64 > max_share * total as f64 {
            tracing::warn!(
                "{stale} of {total} local tracks have been missing for a long time; \
                 not purging them automatically"
            );
            return Ok(0);
        }
        self.conn
            .execute(
                "DELETE FROM tracks WHERE provider = 'local'
                 AND missing_since > 0 AND missing_since < ?1",
                params![cutoff],
            )
            .map_err(|e| format!("Purge error: {e}"))
    }

    /// The files that failed to be read, by path.
    pub fn probe_failures(&self) -> Result<HashMap<String, ProbeFailure>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime, size, error FROM probe_failures")
            .map_err(|e| format!("Probe failures error: {e}"))?;
        stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ProbeFailure {
                    mtime: row.get(1)?,
                    size: row.get(2)?,
                    error: row.get(3)?,
                },
            ))
        })
        .and_then(Iterator::collect)
        .map_err(|e| format!("Probe failures error: {e}"))
    }

    /// Records that `path` could not be read as it was (`mtime`, `size`).
    pub fn record_probe_failure(
        &self,
        path: &str,
        mtime: i64,
        size: i64,
        error: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO probe_failures (path, mtime, size, error, failed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(path) DO UPDATE SET mtime = excluded.mtime, size = excluded.size,
                    error = excluded.error, failed_at = excluded.failed_at",
                params![path, mtime, size, error, crate::unix_now()],
            )
            .map(drop)
            .map_err(|e| format!("Probe failure error: {e}"))
    }

    /// Forgets the failures of every path not in `seen` (deleted since) and
    /// of those in `readable` (they read fine now).
    pub fn retain_probe_failures(
        &self,
        seen: &HashSet<String>,
        readable: &HashSet<String>,
    ) -> Result<(), String> {
        let stale: Vec<String> = self
            .probe_failures()?
            .into_keys()
            .filter(|p| !seen.contains(p) || readable.contains(p))
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        let mut delete = self
            .conn
            .prepare_cached("DELETE FROM probe_failures WHERE path = ?1")
            .map_err(|e| format!("Probe failure error: {e}"))?;
        for path in stale {
            delete
                .execute(params![path])
                .map_err(|e| format!("Probe failure error: {e}"))?;
        }
        Ok(())
    }
}
