// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! State kept for remote providers: the marker of their last sync and their cached
//! favourite flags.

use super::LibraryDb;
use rusqlite::params;

impl LibraryDb {
    /// The server library marker `provider_id`'s cache was last synced at.
    pub fn sync_marker(&self, provider_id: &str) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT marker FROM remote_sync_state WHERE provider_id = ?1",
                params![provider_id],
                |row| row.get(0),
            )
            .ok()
    }

    /// Record (or with `None` forget) the server library marker of a sync.
    pub fn set_sync_marker(&self, provider_id: &str, marker: Option<i64>) -> Result<(), String> {
        let result = match marker {
            Some(marker) => self.conn.execute(
                "INSERT INTO remote_sync_state (provider_id, marker) VALUES (?1, ?2)
                 ON CONFLICT(provider_id) DO UPDATE SET marker = excluded.marker",
                params![provider_id, marker],
            ),
            None => self.conn.execute(
                "DELETE FROM remote_sync_state WHERE provider_id = ?1",
                params![provider_id],
            ),
        };
        result
            .map(|_| ())
            .map_err(|e| format!("Sync marker error: {e}"))
    }

    /// Set the favorite flag of cached remote tracks, keyed by `path`.
    pub fn set_cached_favorites(
        &self,
        provider_id: &str,
        changes: &[(String, bool)],
    ) -> Result<(), String> {
        let now = crate::unix_now();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Favorites transaction error: {e}"))?;
        {
            let mut stmt = tx
                .prepare(
                    "UPDATE tracks SET is_favorite = ?1,
                        favorited_at = CASE WHEN ?1 = 1 THEN ?2 ELSE 0 END
                     WHERE provider = ?3 AND path = ?4",
                )
                .map_err(|e| format!("Favorites error: {e}"))?;
            for (path, state) in changes {
                stmt.execute(params![state, now, provider_id, path])
                    .map_err(|e| format!("Favorites error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Favorites commit error: {e}"))
    }
}
