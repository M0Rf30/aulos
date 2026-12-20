// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Export and import of what the user built up in the library: favourites,
//! ratings, play history, playlists and smart playlists.
//!
//! The file is JSON and refers to tracks by what identifies them, not by row
//! id: the provider and path, with the tags and duration as a fallback for a
//! library that was moved or rebuilt. Importing merges: nothing already in
//! the library is overwritten or removed. A `library.db` backup is read as
//! well (through a copy, so it is never modified).

use super::LibraryDb;
#[cfg(not(target_arch = "wasm32"))]
use super::pool;
use crate::library::smart_playlist::SmartPlaylist;
use crate::online::scrobble::import::normalize_text;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

/// The `format` field of an export.
const FORMAT: &str = "aulos-user-data";
/// The newest file layout this version reads and writes.
const VERSION: u32 = 1;
/// Two durations this close (milliseconds) are the same recording; tag
/// readers differ by a frame or two on VBR files.
const DURATION_TOLERANCE_MS: i64 = 1000;
/// The first bytes of every SQLite file.
#[cfg(not(target_arch = "wasm32"))]
const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";

/// What identifies a track across libraries.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRef {
    pub provider: String,
    pub path: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_ms: i64,
}

/// What the user did with one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TrackData {
    #[serde(flatten)]
    track: TrackRef,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    favorited_at: i64,
    #[serde(default)]
    rating: Option<u8>,
    /// Unix seconds of each play.
    #[serde(default)]
    plays: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PlaylistData {
    name: String,
    tracks: Vec<TrackRef>,
}

/// The user data of a library, as written to and read from a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserData {
    format: String,
    version: u32,
    /// Unix seconds.
    exported_at: i64,
    tracks: Vec<TrackData>,
    playlists: Vec<PlaylistData>,
    smart_playlists: Vec<SmartPlaylist>,
}

impl UserData {
    /// The file text.
    ///
    /// # Errors
    /// Never in practice; the data is plain.
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("Export error: {e}"))
    }

    /// Reads an export.
    ///
    /// # Errors
    /// If the text is not an Aulos export, or one from a newer version.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let data: Self = serde_json::from_str(text)
            .map_err(|e| format!("This is not an Aulos export of favourites and playlists: {e}"))?;
        if data.format != FORMAT {
            return Err("This is not an Aulos export of favourites and playlists".to_owned());
        }
        if data.version > VERSION {
            return Err(format!(
                "This export was made by a newer Aulos (format {}); update to import it",
                data.version
            ));
        }
        Ok(data)
    }
}

/// What an import did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserDataSummary {
    /// Tracks of the file found in the library.
    pub tracks_matched: usize,
    /// Tracks of the file with no counterpart in the library.
    pub tracks_unmatched: usize,
    /// Tracks that became favourites.
    pub favourites_added: usize,
    /// Tracks that got a rating.
    pub ratings_set: usize,
    /// Plays added to the history.
    pub plays_added: usize,
    /// Playlists created.
    pub playlists_created: usize,
    /// Playlists of the same name that got tracks added.
    pub playlists_extended: usize,
    /// Playlist entries whose track is not in the library.
    pub playlist_entries_unmatched: usize,
    /// Smart playlists added.
    pub smart_playlists_added: usize,
}

/// What an export holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportSummary {
    /// Tracks with a favourite, a rating or plays.
    pub tracks: usize,
    pub playlists: usize,
    pub smart_playlists: usize,
}

/// Normalised title, artist, album and album artist.
type TagKey = (String, String, String, String);

/// Finds the library row for a [`TrackRef`].
struct Matcher {
    by_path: HashMap<(String, String), i64>,
    /// (provider, title, artist, album) normalised -> (id, duration ms).
    by_tags: HashMap<TagKey, Vec<(i64, i64)>>,
}

impl Matcher {
    fn load(db: &LibraryDb) -> Result<Self, String> {
        let mut by_path = HashMap::new();
        let mut by_tags: HashMap<_, Vec<_>> = HashMap::new();
        let mut stmt = db
            .conn
            .prepare("SELECT id, provider, path, title, artist, album, duration_ms FROM tracks")
            .map_err(|e| format!("Import read error: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })
            .map_err(|e| format!("Import read error: {e}"))?;
        for row in rows {
            let (id, provider, path, title, artist, album, duration) =
                row.map_err(|e| format!("Import read error: {e}"))?;
            by_tags
                .entry(Self::tag_key(&provider, &title, &artist, &album))
                .or_default()
                .push((id, duration));
            by_path.insert((provider, path), id);
        }
        Ok(Self { by_path, by_tags })
    }

    fn tag_key(
        provider: &str,
        title: &str,
        artist: &str,
        album: &str,
    ) -> (String, String, String, String) {
        (
            provider.to_owned(),
            normalize_text(title),
            normalize_text(artist),
            normalize_text(album),
        )
    }

    fn find(&self, track: &TrackRef) -> Option<i64> {
        if let Some(id) = self
            .by_path
            .get(&(track.provider.clone(), track.path.clone()))
        {
            return Some(*id);
        }
        if track.title.is_empty() {
            return None;
        }
        self.by_tags
            .get(&Self::tag_key(
                &track.provider,
                &track.title,
                &track.artist,
                &track.album,
            ))?
            .iter()
            .filter(|(_, duration)| (duration - track.duration_ms).abs() <= DURATION_TOLERANCE_MS)
            .min_by_key(|(_, duration)| (duration - track.duration_ms).abs())
            .map(|(id, _)| *id)
    }
}

impl LibraryDb {
    /// Gathers the favourites, ratings, plays and playlists.
    pub fn export_user_data(&self) -> Result<UserData, String> {
        let mut plays: HashMap<i64, Vec<i64>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT track_id, played_at FROM play_history ORDER BY track_id, played_at",
                )
                .map_err(|e| format!("Export error: {e}"))?;
            let rows = stmt
                .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))
                .map_err(|e| format!("Export error: {e}"))?;
            for row in rows {
                let (track, at) = row.map_err(|e| format!("Export error: {e}"))?;
                plays.entry(track).or_default().push(at);
            }
        }

        let mut tracks = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, provider, path, title, artist, album, duration_ms,
                            is_favorite, favorited_at, rating
                     FROM tracks
                     WHERE is_favorite = 1 OR rating IS NOT NULL
                        OR id IN (SELECT track_id FROM play_history)
                     ORDER BY id",
                )
                .map_err(|e| format!("Export error: {e}"))?;
            let rows = stmt
                .query_map([], |row| {
                    let id: i64 = row.get(0)?;
                    Ok(TrackData {
                        track: TrackRef {
                            provider: row.get(1)?,
                            path: row.get(2)?,
                            title: row.get(3)?,
                            artist: row.get(4)?,
                            album: row.get(5)?,
                            duration_ms: row.get(6)?,
                        },
                        favorite: row.get::<_, i64>(7)? != 0,
                        favorited_at: row.get(8)?,
                        rating: row.get(9)?,
                        plays: plays.remove(&id).unwrap_or_default(),
                    })
                })
                .map_err(|e| format!("Export error: {e}"))?;
            for row in rows {
                tracks.push(row.map_err(|e| format!("Export error: {e}"))?);
            }
        }

        let mut playlists: Vec<PlaylistData> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT p.id, p.name, t.provider, t.path, t.title, t.artist, t.album,
                            t.duration_ms
                     FROM playlists p
                     LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
                     LEFT JOIN tracks t ON t.id = pt.track_id
                     ORDER BY p.id, pt.position",
                )
                .map_err(|e| format!("Export error: {e}"))?;
            let rows = stmt
                .query_map([], |row| {
                    let track = match row.get::<_, Option<String>>(2)? {
                        Some(provider) => Some(TrackRef {
                            provider,
                            path: row.get(3)?,
                            title: row.get(4)?,
                            artist: row.get(5)?,
                            album: row.get(6)?,
                            duration_ms: row.get(7)?,
                        }),
                        None => None,
                    };
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, track))
                })
                .map_err(|e| format!("Export error: {e}"))?;
            let mut last = None;
            for row in rows {
                let (id, name, track) = row.map_err(|e| format!("Export error: {e}"))?;
                if last != Some(id) {
                    last = Some(id);
                    playlists.push(PlaylistData {
                        name,
                        tracks: Vec::new(),
                    });
                }
                if let (Some(track), Some(playlist)) = (track, playlists.last_mut()) {
                    playlist.tracks.push(track);
                }
            }
        }

        Ok(UserData {
            format: FORMAT.to_owned(),
            version: VERSION,
            exported_at: crate::unix_now(),
            tracks,
            playlists,
            smart_playlists: self.list_smart_playlists()?,
        })
    }

    /// Merges `data` into the library: favourites are added (never
    /// removed), a rating is set only where there is none, plays already in
    /// the history are not repeated, a playlist of the same name gets the
    /// tracks it lacks, and a smart playlist of a name already used is
    /// skipped. All or nothing.
    pub fn import_user_data(&self, data: &UserData) -> Result<UserDataSummary, String> {
        let matcher = Matcher::load(self)?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Import error: {e}"))?;
        let mut summary = UserDataSummary::default();
        let err = |e: rusqlite::Error| format!("Import error: {e}");

        for entry in &data.tracks {
            let Some(id) = matcher.find(&entry.track) else {
                summary.tracks_unmatched += 1;
                continue;
            };
            summary.tracks_matched += 1;
            if entry.favorite {
                let stamp = if entry.favorited_at > 0 {
                    entry.favorited_at
                } else {
                    data.exported_at
                };
                summary.favourites_added += tx
                    .execute(
                        "UPDATE tracks SET is_favorite = 1, favorited_at = ?2
                         WHERE id = ?1 AND is_favorite = 0",
                        params![id, stamp],
                    )
                    .map_err(err)?;
            }
            if let Some(rating) = entry.rating.filter(|r| (1..=5).contains(r)) {
                summary.ratings_set += tx
                    .execute(
                        "UPDATE tracks SET rating = ?2 WHERE id = ?1 AND rating IS NULL",
                        params![id, rating],
                    )
                    .map_err(err)?;
            }
            let mut insert = tx
                .prepare_cached(
                    "INSERT INTO play_history (track_id, played_at)
                     SELECT ?1, ?2
                     WHERE NOT EXISTS (SELECT 1 FROM play_history
                                       WHERE track_id = ?1 AND played_at = ?2)",
                )
                .map_err(err)?;
            for &at in &entry.plays {
                summary.plays_added += insert.execute(params![id, at]).map_err(err)?;
            }
        }

        let mut existing: HashMap<String, i64> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT id, name FROM playlists").map_err(err)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(err)?;
            for row in rows {
                let (id, name) = row.map_err(err)?;
                existing.entry(name).or_insert(id);
            }
        }
        for playlist in &data.playlists {
            let mut ids = Vec::with_capacity(playlist.tracks.len());
            for track in &playlist.tracks {
                match matcher.find(track) {
                    Some(id) => ids.push(id),
                    None => summary.playlist_entries_unmatched += 1,
                }
            }
            let (id, held, created) = match existing.get(&playlist.name) {
                Some(&id) => {
                    let held: HashSet<i64> = tx
                        .prepare("SELECT track_id FROM playlist_tracks WHERE playlist_id = ?1")
                        .map_err(err)?
                        .query_map([id], |row| row.get(0))
                        .map_err(err)?
                        .collect::<Result<_, _>>()
                        .map_err(err)?;
                    (id, held, false)
                }
                None => {
                    tx.execute(
                        "INSERT INTO playlists (name) VALUES (?1)",
                        params![playlist.name],
                    )
                    .map_err(err)?;
                    (tx.last_insert_rowid(), HashSet::new(), true)
                }
            };
            let mut position: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(position) + 1, 0) FROM playlist_tracks
                     WHERE playlist_id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .map_err(err)?;
            let mut added = 0;
            let mut seen = held;
            for track_id in ids {
                // A new playlist keeps repeats as they were; an existing one
                // only gets what it lacks.
                if !created && !seen.insert(track_id) {
                    continue;
                }
                tx.execute(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position)
                     VALUES (?1, ?2, ?3)",
                    params![id, track_id, position],
                )
                .map_err(err)?;
                position += 1;
                added += 1;
            }
            if created {
                existing.insert(playlist.name.clone(), id);
                summary.playlists_created += 1;
            } else if added > 0 {
                summary.playlists_extended += 1;
            }
        }

        let known: HashSet<String> = tx
            .prepare("SELECT name FROM smart_playlists")
            .map_err(err)?
            .query_map([], |row| row.get(0))
            .map_err(err)?
            .collect::<Result<_, _>>()
            .map_err(err)?;
        for playlist in data
            .smart_playlists
            .iter()
            .filter(|p| !known.contains(&p.name))
        {
            let definition =
                serde_json::to_string(playlist).map_err(|e| format!("Import error: {e}"))?;
            tx.execute(
                "INSERT INTO smart_playlists (name, definition) VALUES (?1, ?2)",
                params![playlist.name, definition],
            )
            .map_err(err)?;
            summary.smart_playlists_added += 1;
        }

        tx.commit().map_err(err)?;
        Ok(summary)
    }

    /// Writes [`Self::export_user_data`] to `dest`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn export_user_data_to(&self, dest: &Path) -> Result<ExportSummary, String> {
        let data = self.export_user_data()?;
        let summary = ExportSummary {
            tracks: data.tracks.len(),
            playlists: data.playlists.len(),
            smart_playlists: data.smart_playlists.len(),
        };
        tagcore::fsutil::atomic_write(dest, data.to_json()?.as_bytes(), false)
            .map_err(|e| format!("Export error: {e}"))?;
        Ok(summary)
    }

    /// Imports `source`: an export of [`Self::export_user_data_to`], or a
    /// `library.db` backup.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn import_user_data_from(&self, source: &Path) -> Result<UserDataSummary, String> {
        let bytes = std::fs::read(source).map_err(|e| format!("Import error: {e}"))?;
        let data = if bytes.starts_with(SQLITE_MAGIC) {
            read_backup(&bytes)?
        } else {
            let text = String::from_utf8(bytes).map_err(|_| {
                "This is not an Aulos export of favourites and playlists".to_owned()
            })?;
            UserData::from_json(&text)?
        };
        self.import_user_data(&data)
    }
}

/// The user data inside a `library.db` backup, read from a scratch copy:
/// opening a file applies the migrations to it, and a backup stays as it was.
#[cfg(not(target_arch = "wasm32"))]
fn read_backup(bytes: &[u8]) -> Result<UserData, String> {
    let dir = std::env::temp_dir().join(format!(
        "aulos-backup-read-{}-{}",
        std::process::id(),
        crate::unix_now()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Import error: {e}"))?;
    let copy = dir.join("library.db");
    let result = std::fs::write(&copy, bytes)
        .map_err(|e| format!("Import error: {e}"))
        .and_then(|()| LibraryDb::open(&copy))
        .and_then(|db| db.export_user_data());
    pool::forget(&copy);
    let _ = std::fs::remove_dir_all(&dir);
    result
}
