// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reading and writing tracks: the scanners' upserts, a remote provider's
//! cached library, and the queries that build the in-memory library
//! (tracks, albums, artists), search, favourites, ratings and genres.
//!
//! Every query over local files skips the rows marked missing (see
//! [`super::missing`]).

use super::LibraryDb;
use super::rows::{LIVE, TrackReader, track_columns};
use crate::library::{Album, Artist, Track};
use rusqlite::types::ToSql;
use rusqlite::{OptionalExtension, params};
use std::borrow::{Borrow, Cow};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// What a scan saw of a file, stored to tell later if it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    /// Modification time in Unix milliseconds.
    pub mtime: i64,
    /// Size in bytes; `0` when unknown.
    pub size: i64,
}

/// What [`LibraryDb::upsert_scanned`] did with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Upserted {
    /// A new row.
    Inserted(i64),
    /// An existing row (possibly one marked missing, now revived) updated.
    Updated(i64),
    /// A file that turned up with the identity of a missing track took over
    /// that row, with its favourite flag, rating, plays and playlists.
    Relocated(i64),
}

/// The SQL condition limiting a query to `provider` (bound as `?n`), or none
/// for `None`; spelled out so the planner can use the provider index.
fn scope(provider: Option<&str>, n: usize) -> String {
    match provider {
        Some(_) => format!("provider = ?{n}"),
        None => format!("?{n} IS NULL"),
    }
}

/// Columns the upsert writes, in `?N` order.
const UPSERT_LOCAL: &str = "INSERT INTO tracks (path, title, artist, album_artist, group_artist,
     album, genre, track_number, disc_number, year, duration_ms, bitrate, sample_rate, mtime,
     size, provider, provider_track_id, bit_depth, release_type, added_at, suffix,
     rg_track_gain, rg_album_gain, missing_since)
     VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
             ?18, ?19, ?20, ?21, ?22, 0)
     ON CONFLICT(provider, path) DO UPDATE SET
        release_type=excluded.release_type, suffix=excluded.suffix,
        added_at=CASE WHEN tracks.added_at = 0 THEN excluded.mtime / 1000
                      ELSE tracks.added_at END,
        title=excluded.title, artist=excluded.artist,
        album_artist=excluded.album_artist, group_artist=excluded.album_artist,
        album=excluded.album, genre=excluded.genre, track_number=excluded.track_number,
        disc_number=excluded.disc_number, year=excluded.year,
        duration_ms=excluded.duration_ms, bitrate=excluded.bitrate,
        sample_rate=excluded.sample_rate, mtime=excluded.mtime, size=excluded.size,
        provider_track_id=excluded.provider_track_id, bit_depth=excluded.bit_depth,
        rg_track_gain=excluded.rg_track_gain, rg_album_gain=excluded.rg_album_gain,
        missing_since=0";

/// Turns the tracks of one album (a run of rows with the same album and
/// album artist) into albums: one, or one per edition (see
/// [`crate::library::editions`]; only local files have folders to tell
/// editions apart by).
fn push_album_run(albums: &mut Vec<Album>, run: &mut Vec<Track>) {
    let Some(first) = run.first() else {
        return;
    };
    let local = &*first.provider_id == crate::library::history::LOCAL_PROVIDER;
    let editions = if local && run.len() > 1 {
        crate::library::editions::split(std::mem::take(run))
    } else {
        vec![(String::new(), std::mem::take(run))]
    };
    for (edition, tracks) in editions {
        let first = &tracks[0];
        let mut album = Album::new(
            first.album.clone(),
            first.album_artist.clone(),
            tracks.iter().map(|t| t.year).max().unwrap_or(0),
            Vec::new(),
            None,
        );
        album.edition = edition;
        album.tracks = tracks.into_iter().map(Arc::new).collect();
        albums.push(album);
    }
}

impl LibraryDb {
    /// Open an explicit transaction so a run of [`Self::upsert_scanned`]
    /// calls commits once instead of once per row. Pair with
    /// [`Self::commit_batch`].
    pub fn begin_batch(&self) -> Result<(), String> {
        // The write lock at once: an upsert reads before it writes, and a
        // deferred transaction whose snapshot another writer has outdated
        // fails instead of waiting.
        self.conn
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| format!("begin batch: {e}"))
    }

    /// Commit the transaction opened by [`Self::begin_batch`], after
    /// regrouping the albums its upserts touched.
    pub fn commit_batch(&self) -> Result<(), String> {
        self.regroup_pending()?;
        self.conn
            .execute_batch("COMMIT")
            .map_err(|e| format!("commit batch: {e}"))
    }

    /// Upserts a local track with an unknown file size; `mtime` is the file's
    /// modification time in Unix milliseconds. Prefer [`Self::upsert_scanned`].
    pub fn upsert_track(&self, track: &Track, mtime: i64) -> Result<(), String> {
        self.upsert_scanned(track, FileStamp { mtime, size: 0 })
            .map(drop)
    }

    /// Upserts a local track the scanner read, with the file's `stamp`,
    /// compared on the next scan to skip an unchanged file.
    ///
    /// A path the database has not got yet first looks for a missing row
    /// with the same size, duration and tags (the file was moved or
    /// renamed) and, when there is exactly one, takes it over: the id, and
    /// with it favourite flag, rating, plays and playlist entries, follow the
    /// file. Otherwise a new row is inserted. Either way the row is live
    /// afterwards, and its album is regrouped (compilations) at the batch's
    /// commit, or at once outside a batch.
    #[tracing::instrument(skip(self, track), level = "debug")]
    pub fn upsert_scanned(&self, track: &Track, stamp: FileStamp) -> Result<Upserted, String> {
        let standalone = self.conn.is_autocommit();
        if standalone {
            self.begin_batch()?;
        }
        let result = self.upsert_scanned_in_batch(track, stamp);
        if standalone {
            match result {
                Ok(_) => self.commit_batch()?,
                Err(_) => {
                    let _ = self.conn.execute_batch("ROLLBACK");
                    self.pending_regroup.borrow_mut().clear();
                }
            }
        }
        result
    }

    fn upsert_scanned_in_batch(&self, track: &Track, stamp: FileStamp) -> Result<Upserted, String> {
        let provider: &str = &track.provider_id;
        let path = track.path.to_string_lossy();
        let existing: Option<(i64, String)> = self
            .conn
            .prepare_cached("SELECT id, album FROM tracks WHERE provider = ?1 AND path = ?2")
            .and_then(|mut q| {
                q.query_row(params![provider, path.as_ref()], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
            })
            .map_err(|e| format!("Upsert error: {e}"))?;
        if let Some((id, old_album)) = &existing {
            self.queue_regroup(provider, old_album);
            self.write_local(track, stamp)?;
            self.queue_regroup(provider, &track.album);
            return Ok(Upserted::Updated(*id));
        }
        if let Some(old_id) = self.relocation_source(track, stamp)? {
            self.take_over(old_id, track, stamp)?;
            return Ok(Upserted::Relocated(old_id));
        }
        self.write_local(track, stamp)?;
        self.queue_regroup(provider, &track.album);
        Ok(Upserted::Inserted(self.conn.last_insert_rowid()))
    }

    fn write_local(&self, track: &Track, stamp: FileStamp) -> Result<(), String> {
        self.conn
            .prepare_cached(UPSERT_LOCAL)
            .and_then(|mut q| {
                q.execute(params![
                    track.path.to_string_lossy().as_ref(),
                    track.title,
                    track.artist,
                    track.album_artist,
                    track.album,
                    track.genre,
                    track.track_number,
                    track.disc_number,
                    track.year,
                    track.duration.as_millis() as i64,
                    track.bitrate,
                    track.sample_rate,
                    stamp.mtime,
                    stamp.size,
                    &*track.provider_id,
                    track.source_uri,
                    track.bit_depth,
                    track.release_type,
                    if track.added_at > 0 {
                        track.added_at
                    } else {
                        crate::unix_now()
                    },
                    track.suffix,
                    track.rg_track_gain,
                    track.rg_album_gain,
                ])
            })
            .map(drop)
            .map_err(|e| format!("Upsert error: {e}"))
    }

    /// The one missing row `track` (a file new to the database) is the same
    /// recording as: equal duration, title, artist, album and numbering, and
    /// the same size when both are known. `None` when there is no such row
    /// or more than one (two copies cannot both claim the history).
    fn relocation_source(&self, track: &Track, stamp: FileStamp) -> Result<Option<i64>, String> {
        let ids: Vec<i64> = self
            .conn
            .prepare_cached(
                "SELECT id FROM tracks
                 WHERE provider = ?1 AND missing_since > 0
                   AND duration_ms = ?2 AND title = ?3 AND artist = ?4 AND album = ?5
                   AND track_number = ?6 AND disc_number = ?7
                   AND (?8 = 0 OR size = 0 OR size = ?8)
                 LIMIT 2",
            )
            .and_then(|mut q| {
                q.query_map(
                    params![
                        &*track.provider_id,
                        track.duration.as_millis() as i64,
                        track.title,
                        track.artist,
                        track.album,
                        track.track_number,
                        track.disc_number,
                        stamp.size,
                    ],
                    |row| row.get(0),
                )?
                .collect()
            })
            .map_err(|e| format!("Relocate query error: {e}"))?;
        Ok(match ids.as_slice() {
            [id] => Some(*id),
            _ => None,
        })
    }

    /// Re-points row `id` at `track`'s file and tags, keeping what the user
    /// attached to it (favourite flag and time, rating, the date it was added).
    fn take_over(&self, id: i64, track: &Track, stamp: FileStamp) -> Result<(), String> {
        let old_album: Option<String> = self
            .conn
            .query_row("SELECT album FROM tracks WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| format!("Relocate error: {e}"))?;
        self.conn
            .execute(
                "UPDATE tracks SET path = ?1, provider_track_id = ?2, title = ?3, artist = ?4,
                    album_artist = ?5, group_artist = ?5, album = ?6, genre = ?7,
                    track_number = ?8, disc_number = ?9, year = ?10, duration_ms = ?11,
                    bitrate = ?12, sample_rate = ?13, mtime = ?14, size = ?15, bit_depth = ?16,
                    release_type = ?17, suffix = ?18, rg_track_gain = ?19, rg_album_gain = ?20,
                    missing_since = 0
                 WHERE id = ?21",
                params![
                    track.path.to_string_lossy().as_ref(),
                    track.source_uri,
                    track.title,
                    track.artist,
                    track.album_artist,
                    track.album,
                    track.genre,
                    track.track_number,
                    track.disc_number,
                    track.year,
                    track.duration.as_millis() as i64,
                    track.bitrate,
                    track.sample_rate,
                    stamp.mtime,
                    stamp.size,
                    track.bit_depth,
                    track.release_type,
                    track.suffix,
                    track.rg_track_gain,
                    track.rg_album_gain,
                    id,
                ],
            )
            .map_err(|e| format!("Relocate error: {e}"))?;
        let provider: &str = &track.provider_id;
        if let Some(old) = old_album {
            self.queue_regroup(provider, &old);
        }
        self.queue_regroup(provider, &track.album);
        Ok(())
    }

    /// Bulk-upserts a remote provider's tracks in one transaction, used to
    /// cache its library in the shared database so a provider switch or app
    /// restart can show it immediately instead of starting from a blank
    /// screen while the (possibly slow) network resync runs. Unlike
    /// [`Self::upsert_scanned`] (kept for the local scanner, where favorites
    /// and ratings are app-only state that must survive a retag) this also
    /// syncs favorite, rating and ReplayGain from the provider, which is
    /// their source of truth for a remote library.
    pub fn upsert_remote_tracks<T: Borrow<Track>>(&self, tracks: &[T]) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Upsert transaction error: {e}"))?;
        let mut touched: HashMap<&str, HashSet<Cow<'_, str>>> = HashMap::new();
        {
            let mut album_of = tx
                .prepare("SELECT album FROM tracks WHERE provider = ?1 AND path = ?2")
                .map_err(|e| format!("Upsert error: {e}"))?;
            let mut stmt = tx
                .prepare(
                    "INSERT INTO tracks (path, title, artist, album_artist, group_artist, album,
                     genre, track_number, disc_number, year, duration_ms, bitrate, sample_rate,
                     mtime, provider, provider_track_id, bit_depth, release_type, added_at,
                     is_favorite, rating, rg_track_gain, rg_album_gain, favorited_at, suffix,
                     missing_since)
                     VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                             ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, 0)
                     ON CONFLICT(provider, path) DO UPDATE SET
                        title=excluded.title, artist=excluded.artist,
                        album_artist=excluded.album_artist, group_artist=excluded.album_artist,
                        album=excluded.album, genre=excluded.genre,
                        track_number=excluded.track_number, disc_number=excluded.disc_number,
                        year=excluded.year, duration_ms=excluded.duration_ms,
                        bitrate=excluded.bitrate, sample_rate=excluded.sample_rate,
                        mtime=excluded.mtime, provider_track_id=excluded.provider_track_id,
                        bit_depth=excluded.bit_depth, release_type=excluded.release_type,
                        added_at=excluded.added_at, is_favorite=excluded.is_favorite,
                        rating=excluded.rating, rg_track_gain=excluded.rg_track_gain,
                        rg_album_gain=excluded.rg_album_gain, favorited_at=excluded.favorited_at,
                        suffix=excluded.suffix, missing_since=0",
                )
                .map_err(|e| format!("Upsert error: {e}"))?;
            for track in tracks.iter().map(Borrow::borrow) {
                let albums = touched.entry(&track.provider_id).or_default();
                // The album it leaves may stop (or start) being a compilation.
                let old: Option<String> = album_of
                    .query_row(
                        params![&*track.provider_id, track.path.to_string_lossy().as_ref()],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|e| format!("Upsert error: {e}"))?;
                if let Some(old) = old.filter(|old| *old != track.album) {
                    albums.insert(Cow::Owned(old));
                }
                albums.insert(Cow::Borrowed(track.album.as_str()));
                stmt.execute(params![
                    track.path.to_string_lossy().as_ref(),
                    track.title,
                    track.artist,
                    track.album_artist,
                    track.album,
                    track.genre,
                    track.track_number,
                    track.disc_number,
                    track.year,
                    track.duration.as_millis() as i64,
                    track.bitrate,
                    track.sample_rate,
                    0i64,
                    &*track.provider_id,
                    track.source_uri,
                    track.bit_depth,
                    track.release_type,
                    if track.added_at > 0 {
                        track.added_at
                    } else {
                        crate::unix_now()
                    },
                    track.is_favorite,
                    track.rating,
                    track.rg_track_gain,
                    track.rg_album_gain,
                    track.favorited_at,
                    track.suffix,
                ])
                .map_err(|e| format!("Upsert error: {e}"))?;
            }
        }
        // Only these albums: regrouping the whole provider after every batch
        // of a sync would get slower with every batch.
        for (provider, albums) in touched {
            let albums: Vec<String> = albums.into_iter().map(Cow::into_owned).collect();
            super::missing::regroup(&tx, provider, Some(&albums))?;
        }
        tx.commit()
            .map_err(|e| format!("Upsert commit error: {e}"))?;
        Ok(())
    }

    /// Deletes `provider`'s tracks whose path is not in `keep` (removed
    /// from the remote library since the last sync).
    pub fn prune_provider_tracks(
        &self,
        provider: &str,
        keep: &HashSet<String>,
    ) -> Result<usize, String> {
        let existing: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT path FROM tracks WHERE provider = ?1")
                .map_err(|e| format!("Prune query error: {e}"))?;
            stmt.query_map(params![provider], |row| row.get(0))
                .map_err(|e| format!("Prune query error: {e}"))?
                .collect::<Result<_, _>>()
                .map_err(|e| format!("Prune row error: {e}"))?
        };
        let stale: Vec<&String> = existing.iter().filter(|p| !keep.contains(*p)).collect();
        if stale.is_empty() {
            return Ok(0);
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Prune transaction error: {e}"))?;
        let mut removed = 0;
        {
            let mut delete = tx
                .prepare("DELETE FROM tracks WHERE provider = ?1 AND path = ?2")
                .map_err(|e| format!("Prune error: {e}"))?;
            for path in &stale {
                removed += delete
                    .execute(params![provider, path])
                    .map_err(|e| format!("Prune error: {e}"))?;
            }
        }
        super::missing::regroup(&tx, provider, None)?;
        tx.commit()
            .map_err(|e| format!("Prune commit error: {e}"))?;
        Ok(removed)
    }

    /// Remove all tracks for a given provider (used when a provider is removed from config).
    pub fn remove_provider_tracks(&self, provider_id: &str) -> Result<usize, String> {
        self.set_sync_marker(provider_id, None)?;
        let count = self
            .conn
            .execute(
                "DELETE FROM tracks WHERE provider = ?1",
                params![provider_id],
            )
            .map_err(|e| format!("Delete error: {e}"))?;
        Ok(count)
    }

    /// Get all tracks, optionally filtered by provider, ordered by album then track number.
    #[tracing::instrument(skip(self), level = "debug")]
    pub fn all_tracks(&self, provider: Option<&str>) -> Result<Vec<Track>, String> {
        let mut tracks = Vec::new();
        self.for_each_library_track(provider, |track| tracks.push(track))?;
        Ok(tracks)
    }

    /// Streams the library's tracks in album order (the album's artist, its
    /// name, disc and track number), without holding them twice.
    fn for_each_library_track(
        &self,
        provider: Option<&str>,
        mut each: impl FnMut(Track),
    ) -> Result<(), String> {
        let sql = format!(
            "SELECT {cols} FROM tracks
             WHERE {LIVE} AND {scope}
             ORDER BY group_artist, album, disc_number, track_number",
            cols = track_columns!(),
            scope = scope(provider, 1),
        );
        let mut stmt = self
            .conn
            .prepare_cached(&sql)
            .map_err(|e| format!("Query error: {e}"))?;
        let mut reader = TrackReader::new(&stmt).map_err(|e| format!("Query error: {e}"))?;
        let mut rows = stmt
            .query(params![provider])
            .map_err(|e| format!("Query error: {e}"))?;
        while let Some(row) = rows.next().map_err(|e| format!("Query error: {e}"))? {
            each(
                reader
                    .read(row)
                    .map_err(|e| format!("Row decode error: {e}"))?,
            );
        }
        Ok(())
    }

    /// Get all albums (grouped from tracks), optionally filtered by provider.
    ///
    /// The rows arrive ordered by album, so each album is one run of rows
    /// and is built as they stream in: no per-track key or lookup table.
    /// An album's year is its newest track's.
    #[tracing::instrument(skip(self), level = "debug")]
    pub fn all_albums(&self, provider: Option<&str>) -> Result<Vec<Album>, String> {
        let mut albums: Vec<Album> = Vec::new();
        let mut run: Vec<Track> = Vec::new();
        self.for_each_library_track(provider, |track| {
            if run.last().is_some_and(|last| {
                last.album_artist != track.album_artist || last.album != track.album
            }) {
                push_album_run(&mut albums, &mut run);
            }
            run.push(track);
        })?;
        push_album_run(&mut albums, &mut run);
        // Tracks were appended after construction: compute the cached
        // quality / duration / cover key once per album, not per frame.
        for album in &mut albums {
            album.refresh_derived();
        }
        albums.sort_by_cached_key(|a| {
            (
                crate::library::collate::sort_key(&a.artist),
                a.year,
                crate::library::collate::sort_key(&a.name),
            )
        });
        Ok(albums)
    }

    /// Get all artists (grouped from albums), optionally filtered by provider.
    #[tracing::instrument(skip(self), level = "debug")]
    pub fn all_artists(&self, provider: Option<&str>) -> Result<Vec<Artist>, String> {
        let albums = self.all_albums(provider)?;
        let mut artists: Vec<Artist> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for album in albums {
            match index.get(&album.artist) {
                Some(&idx) => artists[idx].push_album(Arc::new(album)),
                None => {
                    let name = album.artist.clone();
                    index.insert(name.clone(), artists.len());
                    artists.push(Artist::new(name, vec![Arc::new(album)]));
                }
            }
        }
        artists.sort_by_cached_key(|a| crate::library::collate::sort_key(&a.name));
        Ok(artists)
    }

    /// The live local track at `path`, if any.
    pub fn track_by_path(&self, path: &str) -> Result<Option<Track>, String> {
        let sql = format!(
            "SELECT {} FROM tracks WHERE provider = 'local' AND path = ?1 AND {LIVE}",
            track_columns!()
        );
        Ok(self
            .query_tracks(&sql, &[&path], "Query")?
            .into_iter()
            .next())
    }

    /// The live tracks of `provider` whose paths are in `paths`, for
    /// resolving saved queue entries without loading a whole library.
    /// Paths without a live row are left out.
    pub fn tracks_by_paths(&self, provider: &str, paths: &[String]) -> Result<Vec<Track>, String> {
        // Stay well below SQLite's bound-parameter limit; a queue can hold
        // more paths than one statement accepts.
        const CHUNK: usize = 400;
        let mut tracks = Vec::new();
        for chunk in paths.chunks(CHUNK) {
            let placeholders = (0..chunk.len())
                .map(|i| format!("?{}", i + 2))
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT {cols} FROM tracks WHERE provider = ?1 AND {LIVE} AND path IN ({placeholders})",
                cols = track_columns!(),
            );
            let mut args: Vec<&dyn ToSql> = vec![&provider];
            args.extend(chunk.iter().map(|path| path as &dyn ToSql));
            tracks.extend(self.query_tracks(&sql, &args, "Queue tracks query")?);
        }
        Ok(tracks)
    }
    /// Get a local track's mtime to determine if rescan is needed.
    pub fn get_track_mtime(&self, path: &str) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT mtime FROM tracks WHERE provider = 'local' AND path = ?1",
                params![path],
                |row| row.get(0),
            )
            .ok()
    }

    /// Every live path and stored mtime of one provider in a single query:
    /// what the browser scanner compares a folder's files against. A path
    /// whose row is marked missing is left out, so its file is read again
    /// and the row revived.
    pub fn track_mtimes(&self, provider: &str) -> Result<HashMap<String, i64>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime FROM tracks WHERE provider = ?1 AND missing_since = 0")
            .map_err(|e| format!("Query error: {e}"))?;
        let mtimes = stmt
            .query_map(params![provider], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| format!("Query error: {e}"))?
            .collect::<Result<_, rusqlite::Error>>()
            .map_err(|e| format!("Row decode error: {e}"))?;
        Ok(mtimes)
    }

    /// Count live tracks, optionally filtered by provider.
    pub fn track_count(&self, provider: Option<&str>) -> usize {
        self.conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM tracks WHERE {LIVE} AND {}",
                    scope(provider, 1)
                ),
                params![provider],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or(0) as usize
    }

    // ---- Search ----

    /// Search tracks by matching every word of the query against title,
    /// artist, album or genre, ignoring case, accents and punctuation (the
    /// way the in-memory search does).
    pub fn search_tracks(&self, query: &str, provider: Option<&str>) -> Result<Vec<Track>, String> {
        let words: Vec<String> = crate::online::scrobble::import::normalize_text(query)
            .split_whitespace()
            .map(|w| format!("%{}%", crate::library::smart_playlist::escape_like(w)))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        // `fold` is the SQL form of `normalize_text`, registered per connection.
        let mut sql = format!(
            "SELECT {} FROM tracks WHERE {LIVE} AND {}",
            track_columns!(),
            scope(provider, 1)
        );
        for i in 0..words.len() {
            sql.push_str(&format!(
                " AND fold(title || ' ' || artist || ' ' || album || ' ' || genre)
                    LIKE ?{} ESCAPE '\\'",
                i + 2
            ));
        }
        sql.push_str(" ORDER BY fold(title)");
        let mut args: Vec<&dyn ToSql> = vec![&provider];
        args.extend(words.iter().map(|w| w as &dyn ToSql));
        self.query_tracks(&sql, &args, "Search query")
    }

    // ---- Favorites and Ratings ----

    /// Toggle the favorite status of a track. Returns the new status.
    pub fn toggle_favorite(&self, track_id: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE tracks SET
                    favorited_at = CASE WHEN is_favorite = 0 THEN ?2 ELSE 0 END,
                    is_favorite = CASE WHEN is_favorite = 0 THEN 1 ELSE 0 END
                 WHERE id = ?1",
                params![track_id, crate::unix_now()],
            )
            .map_err(|e| format!("Toggle favorite error: {e}"))?;

        self.conn
            .query_row(
                "SELECT is_favorite FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get::<_, i32>(0).map(|v| v != 0),
            )
            .map_err(|e| format!("Toggle favorite read error: {e}"))
    }

    /// Check if a track is a favorite.
    pub fn is_favorite(&self, track_id: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT is_favorite FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get::<_, i32>(0).map(|v| v != 0),
            )
            .map_err(|e| format!("Is favorite error: {e}"))
    }

    /// Set a rating (1-5) for a track. Pass 0 to clear.
    pub fn set_rating(&self, track_id: i64, rating: u8) -> Result<(), String> {
        let val: Option<u8> = if rating == 0 { None } else { Some(rating) };
        self.conn
            .execute(
                "UPDATE tracks SET rating = ?1 WHERE id = ?2",
                params![val, track_id],
            )
            .map_err(|e| format!("Set rating error: {e}"))?;
        Ok(())
    }

    /// Get the rating for a track.
    pub fn get_rating(&self, track_id: i64) -> Result<Option<u8>, String> {
        self.conn
            .query_row(
                "SELECT rating FROM tracks WHERE id = ?1",
                params![track_id],
                |row| row.get(0),
            )
            .map_err(|e| format!("Get rating error: {e}"))
    }

    /// List all favorite tracks.
    pub fn list_favorites(&self, provider: Option<&str>) -> Result<Vec<Track>, String> {
        let sql = format!(
            "SELECT {} FROM tracks
             WHERE is_favorite = 1 AND {LIVE} AND {}
             ORDER BY title",
            track_columns!(),
            scope(provider, 1)
        );
        self.query_tracks(&sql, &[&provider], "List favorites")
    }

    // ---- Genres ----

    /// List all distinct genres.
    pub fn list_genres(&self, provider: Option<&str>) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(&format!(
                "SELECT DISTINCT genre FROM tracks
                 WHERE genre != '' AND {LIVE} AND {}",
                scope(provider, 1)
            ))
            .map_err(|e| format!("List genres error: {e}"))?;
        let mut genres: Vec<String> = stmt
            .query_map(params![provider], |row| row.get(0))
            .map_err(|e| format!("List genres error: {e}"))?
            .collect::<Result<_, rusqlite::Error>>()
            .map_err(|e| format!("Row decode error: {e}"))?;
        genres.sort_by(|a, b| crate::library::collate::compare(a, b));
        Ok(genres)
    }

    /// Get all tracks matching a genre.
    pub fn tracks_by_genre(
        &self,
        genre: &str,
        provider: Option<&str>,
    ) -> Result<Vec<Track>, String> {
        let sql = format!(
            "SELECT {} FROM tracks
             WHERE genre = ?1 AND {LIVE} AND {}
             ORDER BY group_artist, album, disc_number, track_number",
            track_columns!(),
            scope(provider, 2)
        );
        self.query_tracks(&sql, &[&genre, &provider], "Tracks by genre")
    }

    /// Re-points stored local tracks at the files they were renamed to
    /// (`(old path, new path)` pairs, applied together so names may be
    /// swapped). The tracks keep their ids, so playlists, favourites and
    /// history survive. Paths the library does not hold live (missing rows
    /// are left alone) are skipped; a missing row that sits on a path a track
    /// moves to is dropped, its file being gone and the name taken. Returns
    /// how many tracks moved.
    pub fn move_track_paths(&self, moves: &[(PathBuf, PathBuf)]) -> Result<usize, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Move transaction error: {e}"))?;
        let mut found: Vec<(i64, String)> = Vec::new();
        for (old, new) in moves {
            let id: Option<i64> = tx
                .query_row(
                    &format!(
                        "SELECT id FROM tracks
                         WHERE provider = 'local' AND path = ?1 AND {LIVE}"
                    ),
                    params![old.to_string_lossy()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| format!("Move query error: {e}"))?;
            if let Some(id) = id {
                found.push((id, new.to_string_lossy().into_owned()));
            }
        }
        for (_, new) in &found {
            tx.execute(
                "DELETE FROM tracks
                 WHERE provider = 'local' AND path = ?1 AND missing_since > 0",
                params![new],
            )
            .map_err(|e| format!("Move update error: {e}"))?;
        }
        // Via a path nobody has, so two files can trade names.
        for (id, new) in &found {
            let temp = format!("{new}\u{1}{id}");
            tx.execute(
                "UPDATE tracks SET path = ?1,
                    provider_track_id = CASE WHEN provider_track_id = path THEN ?1
                                             ELSE provider_track_id END
                 WHERE id = ?2",
                params![temp, id],
            )
            .map_err(|e| format!("Move update error: {e}"))?;
        }
        for (id, new) in &found {
            let temp = format!("{new}\u{1}{id}");
            tx.execute(
                "UPDATE tracks SET path = ?1,
                    provider_track_id = CASE WHEN provider_track_id = ?3 THEN ?1
                                             ELSE provider_track_id END
                 WHERE id = ?2",
                params![new, id, temp],
            )
            .map_err(|e| format!("Move update error: {e}"))?;
        }
        tx.commit().map_err(|e| format!("Move commit error: {e}"))?;
        Ok(found.len())
    }

    /// Re-point local tracks of renamed folders to their new location, keeping
    /// their ids (and so playlist membership, favorites and history).
    ///
    /// `gone` are folders that no longer exist; `arrived` are the audio files
    /// (path, mtime) found beneath folders `arrived_dirs` that appeared in the
    /// same batch. A stored track is paired with an arrived file only when
    /// both sit at the same relative path under their folder and share the
    /// mtime (a rename preserves it), and the pairing is 1:1; anything
    /// ambiguous is left to the delete-and-reinsert path. Returns the new
    /// paths of the re-pointed tracks.
    pub fn relocate_renamed_tracks(
        &self,
        gone: &[PathBuf],
        arrived_dirs: &[PathBuf],
        arrived: &[(PathBuf, i64)],
    ) -> Result<Vec<PathBuf>, String> {
        // arrived (relative path, mtime) -> full paths
        let mut arrivals: HashMap<(PathBuf, i64), Vec<&std::path::Path>> = HashMap::new();
        for (file, mtime) in arrived {
            for dir in arrived_dirs {
                if let Ok(rel) = file.strip_prefix(dir) {
                    arrivals
                        .entry((rel.to_path_buf(), *mtime))
                        .or_default()
                        .push(file);
                }
            }
        }
        if arrivals.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, path, mtime FROM tracks WHERE provider = 'local' AND missing_since = 0",
            )
            .map_err(|e| format!("Relocate query error: {e}"))?;
        let stored: Vec<(i64, PathBuf, i64)> = stmt
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    PathBuf::from(row.get::<_, String>(1)?),
                    row.get(2)?,
                ))
            })
            .and_then(Iterator::collect)
            .map_err(|e| format!("Relocate query error: {e}"))?;

        let mut pairs: HashSet<(i64, &std::path::Path)> = HashSet::new();
        for (id, path, mtime) in &stored {
            for dir in gone {
                if let Ok(rel) = path.strip_prefix(dir)
                    && let Some(files) = arrivals.get(&(rel.to_path_buf(), *mtime))
                {
                    pairs.extend(files.iter().map(|f| (*id, *f)));
                }
            }
        }
        let mut per_id: HashMap<i64, usize> = HashMap::new();
        let mut per_file: HashMap<&std::path::Path, usize> = HashMap::new();
        for (id, file) in &pairs {
            *per_id.entry(*id).or_default() += 1;
            *per_file.entry(*file).or_default() += 1;
        }

        let mut moved = Vec::new();
        for (id, file) in pairs {
            if per_id[&id] != 1 || per_file[file] != 1 {
                continue;
            }
            let new_path = file.to_string_lossy();
            // A file already indexed would violate UNIQUE(provider, path).
            if self.get_track_mtime(&new_path).is_some() {
                continue;
            }
            self.conn
                .execute(
                    "UPDATE tracks SET path = ?1,
                        provider_track_id = CASE WHEN provider_track_id = path THEN ?1
                                                 ELSE provider_track_id END
                     WHERE id = ?2 AND provider = 'local'",
                    params![new_path.as_ref(), id],
                )
                .map_err(|e| format!("Relocate update error: {e}"))?;
            moved.push(file.to_path_buf());
        }
        Ok(moved)
    }
}
