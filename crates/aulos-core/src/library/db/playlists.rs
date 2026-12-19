// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Playlists.

use super::LibraryDb;
use super::rows::track_columns;
use crate::library::{Playlist, Track};
use rusqlite::params;
use std::time::Duration;

impl LibraryDb {
    /// List all playlists.
    pub fn list_playlists(&self) -> Result<Vec<Playlist>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT p.id, p.name,
                        COUNT(pt.track_id) as track_count,
                        COALESCE(SUM(t.duration_ms), 0) as total_duration_ms
                 FROM playlists p
                 LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
                 LEFT JOIN tracks t ON t.id = pt.track_id
                 GROUP BY p.id
                 ORDER BY p.name",
            )
            .map_err(|e| format!("List playlists error: {e}"))?;

        let playlists = stmt
            .query_map([], |row| {
                let id: i64 = row.get(0)?;
                let name: String = row.get(1)?;
                let track_count: u32 = row.get(2)?;
                let total_ms: i64 = row.get(3)?;
                Ok(Playlist {
                    id: id.to_string(),
                    name,
                    tracks: Vec::new(),
                    track_count,
                    total_duration: Duration::from_millis(total_ms as u64),
                })
            })
            .map_err(|e| format!("List playlists error: {e}"))?
            .collect::<Result<_, rusqlite::Error>>()
            .map_err(|e| format!("Row decode error: {e}"))?;

        Ok(playlists)
    }

    /// Get a playlist with its tracks.
    pub fn get_playlist(&self, playlist_id: &str) -> Result<Playlist, String> {
        let id: i64 = playlist_id
            .parse()
            .map_err(|_| "Invalid playlist ID".to_string())?;

        let (name, created_at): (String, String) = self
            .conn
            .query_row(
                "SELECT name, created_at FROM playlists WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|e| format!("Get playlist error: {e}"))?;

        // A track whose file is missing stays in the playlist (greyed in the
        // UI) so the entry, and its position, are not lost.
        let sql = format!(
            "SELECT {} FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position",
            track_columns!("t.")
        );
        let tracks: Vec<Track> = self.query_tracks(&sql, &[&id], "Get playlist tracks")?;

        let total_duration = tracks.iter().map(|t| t.duration).sum();
        let track_count = tracks.len() as u32;
        let _ = created_at; // available if needed later

        Ok(Playlist {
            id: playlist_id.to_string(),
            name,
            tracks,
            track_count,
            total_duration,
        })
    }

    /// Create a new playlist.
    pub fn create_playlist(&self, name: &str) -> Result<Playlist, String> {
        self.conn
            .execute("INSERT INTO playlists (name) VALUES (?1)", params![name])
            .map_err(|e| format!("Create playlist error: {e}"))?;

        let id = self.conn.last_insert_rowid();
        Ok(Playlist {
            id: id.to_string(),
            name: name.to_string(),
            tracks: Vec::new(),
            track_count: 0,
            total_duration: Duration::ZERO,
        })
    }

    /// Creates a playlist holding `track_ids` in order, in one transaction:
    /// if any track cannot be added, no playlist is left behind. Returns the
    /// new playlist's id.
    pub fn create_playlist_with_tracks(
        &self,
        name: &str,
        track_ids: &[i64],
    ) -> Result<String, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Create playlist transaction error: {e}"))?;
        tx.execute("INSERT INTO playlists (name) VALUES (?1)", params![name])
            .map_err(|e| format!("Create playlist error: {e}"))?;
        let id = tx.last_insert_rowid();
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| format!("Create playlist prepare error: {e}"))?;
            for (position, track_id) in track_ids.iter().enumerate() {
                stmt.execute(params![id, track_id, position as i64])
                    .map_err(|e| format!("Add to playlist error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Create playlist commit error: {e}"))?;
        Ok(id.to_string())
    }

    /// Delete a playlist.
    pub fn delete_playlist(&self, playlist_id: &str) -> Result<(), String> {
        let id: i64 = playlist_id
            .parse()
            .map_err(|_| "Invalid playlist ID".to_string())?;

        // CASCADE handles playlist_tracks deletion.
        self.conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![id])
            .map_err(|e| format!("Delete playlist error: {e}"))?;
        Ok(())
    }

    /// Rename a playlist.
    pub fn rename_playlist(&self, playlist_id: &str, new_name: &str) -> Result<(), String> {
        let id: i64 = playlist_id
            .parse()
            .map_err(|_| "Invalid playlist ID".to_string())?;

        self.conn
            .execute(
                "UPDATE playlists SET name = ?1 WHERE id = ?2",
                params![new_name, id],
            )
            .map_err(|e| format!("Rename playlist error: {e}"))?;
        Ok(())
    }

    /// Add tracks to a playlist by their IDs.
    pub fn add_to_playlist(&self, playlist_id: &str, track_ids: &[String]) -> Result<(), String> {
        let pid: i64 = playlist_id
            .parse()
            .map_err(|_| "Invalid playlist ID".to_string())?;

        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Add to playlist transaction error: {e}"))?;

        // Get current max position.
        let max_pos: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(position), -1) FROM playlist_tracks WHERE playlist_id = ?1",
                params![pid],
                |row| row.get(0),
            )
            .unwrap_or(-1);

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?1, ?2, ?3)",
                )
                .map_err(|e| format!("Add to playlist prepare error: {e}"))?;

            for (i, tid) in track_ids.iter().enumerate() {
                let track_id: i64 = tid
                    .parse()
                    .map_err(|_| format!("Invalid track ID: {tid}"))?;
                stmt.execute(params![pid, track_id, max_pos + 1 + i as i64])
                    .map_err(|e| format!("Add to playlist error: {e}"))?;
            }
        }

        tx.commit()
            .map_err(|e| format!("Add to playlist commit error: {e}"))?;
        Ok(())
    }

    /// Removes the track at 0-based `index` of the playlist (rows after it
    /// shift up). The same track can appear several times, so entries are
    /// addressed by position, not by track.
    pub fn remove_playlist_track(&self, playlist_id: &str, index: usize) -> Result<(), String> {
        self.edit_playlist_order(playlist_id, |rows| {
            if index >= rows.len() {
                return Err(format!("No track at position {index}"));
            }
            rows.remove(index);
            Ok(())
        })
    }

    /// Moves the track at `from` so it sits at `to` (both 0-based, `to` is
    /// the final index).
    pub fn move_playlist_track(
        &self,
        playlist_id: &str,
        from: usize,
        to: usize,
    ) -> Result<(), String> {
        self.edit_playlist_order(playlist_id, |rows| {
            if from >= rows.len() || to >= rows.len() {
                return Err(format!("Cannot move {from} to {to}"));
            }
            let row = rows.remove(from);
            rows.insert(to, row);
            Ok(())
        })
    }

    /// Reads the playlist's row ids in order, lets `edit` rearrange or drop
    /// them, then rewrites positions densely (0..n) in one transaction.
    fn edit_playlist_order(
        &self,
        playlist_id: &str,
        edit: impl FnOnce(&mut Vec<i64>) -> Result<(), String>,
    ) -> Result<(), String> {
        let pid: i64 = playlist_id
            .parse()
            .map_err(|_| "Invalid playlist ID".to_string())?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Playlist edit transaction error: {e}"))?;
        let mut rows: Vec<i64> = {
            let mut stmt = tx
                .prepare(
                    "SELECT rowid FROM playlist_tracks WHERE playlist_id = ?1
                     ORDER BY position, rowid",
                )
                .map_err(|e| format!("Playlist edit error: {e}"))?;
            stmt.query_map(params![pid], |row| row.get(0))
                .map_err(|e| format!("Playlist edit error: {e}"))?
                .collect::<Result<_, _>>()
                .map_err(|e| format!("Playlist edit error: {e}"))?
        };
        let before = rows.clone();
        edit(&mut rows)?;
        let kept: std::collections::HashSet<i64> = rows.iter().copied().collect();
        {
            let mut delete = tx
                .prepare_cached("DELETE FROM playlist_tracks WHERE rowid = ?1")
                .map_err(|e| format!("Playlist edit error: {e}"))?;
            for gone in before.iter().filter(|id| !kept.contains(id)) {
                delete
                    .execute(params![gone])
                    .map_err(|e| format!("Playlist edit error: {e}"))?;
            }
            let mut update = tx
                .prepare_cached("UPDATE playlist_tracks SET position = ?1 WHERE rowid = ?2")
                .map_err(|e| format!("Playlist edit error: {e}"))?;
            for (position, rowid) in rows.iter().enumerate() {
                update
                    .execute(params![position as i64, rowid])
                    .map_err(|e| format!("Playlist edit error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Playlist edit commit error: {e}"))
    }
}
