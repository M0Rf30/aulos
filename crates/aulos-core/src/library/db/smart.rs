// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Smart-playlist storage and evaluation.

use super::LibraryDb;
use crate::library::Track;
use crate::library::smart_playlist::SmartPlaylist;
use rusqlite::params;

impl LibraryDb {
    /// List all smart playlists, each with a live-resolved track count.
    ///
    /// The count re-runs the playlist's query across every provider (it
    /// is not scoped, since the list view isn't tied to one provider) —
    /// with realistically few saved smart playlists, re-querying to size
    /// the result costs nothing worth caching.
    pub fn list_smart_playlists(&self) -> Result<Vec<SmartPlaylist>, String> {
        let rows: Vec<(i64, String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id, name, definition FROM smart_playlists ORDER BY name")
                .map_err(|e| format!("List smart playlists error: {e}"))?;
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .map_err(|e| format!("List smart playlists error: {e}"))?
                .collect::<Result<_, rusqlite::Error>>()
                .map_err(|e| format!("Row decode error: {e}"))?
        };

        let mut playlists = Vec::with_capacity(rows.len());
        for (id, name, definition) in rows {
            match serde_json::from_str::<SmartPlaylist>(&definition) {
                Ok(mut playlist) => {
                    playlist.id = id;
                    playlist.name = name;
                    playlist.track_count = self
                        .smart_playlist_match_count(&playlist)
                        .map(|n| playlist.limit.map_or(n, |l| n.min(l as usize)))
                        .unwrap_or(0);
                    playlists.push(playlist);
                }
                Err(e) => tracing::warn!("Corrupt smart playlist definition (id {id}): {e}"),
            }
        }

        Ok(playlists)
    }

    /// Create a new smart playlist. Returns the assigned row id.
    pub fn create_smart_playlist(&self, playlist: &SmartPlaylist) -> Result<i64, String> {
        let definition = serde_json::to_string(playlist)
            .map_err(|e| format!("Serialize smart playlist error: {e}"))?;
        self.conn
            .execute(
                "INSERT INTO smart_playlists (name, definition) VALUES (?1, ?2)",
                params![playlist.name, definition],
            )
            .map_err(|e| format!("Create smart playlist error: {e}"))?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Update an existing smart playlist's name and rule definition.
    pub fn update_smart_playlist(&self, playlist: &SmartPlaylist) -> Result<(), String> {
        let definition = serde_json::to_string(playlist)
            .map_err(|e| format!("Serialize smart playlist error: {e}"))?;
        self.conn
            .execute(
                "UPDATE smart_playlists SET name = ?1, definition = ?2 WHERE id = ?3",
                params![playlist.name, definition, playlist.id],
            )
            .map_err(|e| format!("Update smart playlist error: {e}"))?;
        Ok(())
    }

    /// Delete a smart playlist by id.
    pub fn delete_smart_playlist(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM smart_playlists WHERE id = ?1", params![id])
            .map_err(|e| format!("Delete smart playlist error: {e}"))?;
        Ok(())
    }

    /// Resolve a smart playlist's rules into matching tracks, optionally
    /// scoped to one provider (mirrors `all_tracks`/`search_tracks`).
    ///
    /// Splices a `provider = ?N` clause onto whatever `to_sql` produced.
    /// The extra parameter is appended (never inserted into the middle of
    /// the vector) and given the next sequential placeholder number, since
    /// SQLite resolves a numbered `?N` parameter by its number, not by
    /// where it appears in the query text.
    pub fn smart_playlist_tracks(
        &self,
        playlist: &SmartPlaylist,
        provider: Option<&str>,
    ) -> Result<Vec<Track>, String> {
        let (mut sql, mut param_values) = playlist.to_sql();

        if let Some(p) = provider {
            let order_pos = sql
                .find(" ORDER BY")
                .ok_or_else(|| "Smart playlist query malformed: no ORDER BY".to_string())?;
            let next_n = param_values.len() + 1;
            // The compiled query always has a WHERE (the live-file condition).
            let clause = format!(" AND provider = ?{next_n}");
            sql.insert_str(order_pos, &clause);
            param_values.push(Box::new(p.to_string()));
        }

        let params_ref: Vec<&dyn rusqlite::types::ToSql> =
            param_values.iter().map(|v| v.as_ref()).collect();
        self.query_tracks(&sql, &params_ref, "Smart playlist query")
    }

    /// How many tracks a smart playlist's rules match, ignoring its row
    /// limit: the "N songs match" of the editor, and the total a limited
    /// playlist is cut from.
    pub fn smart_playlist_match_count(&self, playlist: &SmartPlaylist) -> Result<usize, String> {
        let (sql, param_values) = playlist.to_count_sql();
        let params_ref: Vec<&dyn rusqlite::types::ToSql> =
            param_values.iter().map(|v| v.as_ref()).collect();
        let count: i64 = self
            .conn
            .query_row(&sql, params_ref.as_slice(), |row| row.get(0))
            .map_err(|e| format!("Smart playlist count error: {e}"))?;
        Ok(usize::try_from(count).unwrap_or(0))
    }
}
