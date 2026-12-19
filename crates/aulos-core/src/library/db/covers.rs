// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Cover-art cache tables: the local library's thumbnail cache and the per-provider
//! thumbnail cache of remote libraries.

use super::LibraryDb;
use crate::library::covers::{CachedThumb, CoverThumb, ThumbStamp};
use rusqlite::params;
use std::collections::{HashMap, HashSet};

impl LibraryDb {
    /// Cache cover art for an album. Key includes provider to avoid collisions.
    pub fn cache_cover(&self, album_key: &str, data: &[u8]) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO cover_cache (album_key, image_data) VALUES (?1, ?2)",
                params![album_key, data],
            )
            .map_err(|e| format!("Cover cache error: {e}"))?;
        Ok(())
    }

    /// Retrieve cached cover art.
    pub fn get_cached_cover(&self, album_key: &str) -> Option<Vec<u8>> {
        self.conn
            .query_row(
                "SELECT image_data FROM cover_cache WHERE album_key = ?1",
                params![album_key],
                |row| row.get(0),
            )
            .ok()
    }

    /// Every persisted grid thumbnail, by album key. Rows without a source
    /// stamp (full-size covers cached by older code) are skipped.
    pub fn cached_thumbs(&self) -> Result<HashMap<String, CachedThumb>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT album_key, image_data, width, height, fingerprint,
                        src_path, src_mtime_ns, src_size, max_dim
                 FROM cover_cache
                 WHERE src_path IS NOT NULL
                   AND src_mtime_ns IS NOT NULL AND src_size IS NOT NULL
                   AND max_dim IS NOT NULL",
            )
            .map_err(|e| format!("Cover cache error: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                let key: String = row.get(0)?;
                // A row without image data records an album with no cover.
                let data: Option<Vec<u8>> = row.get(1)?;
                let thumb = match (
                    data,
                    row.get(2)?,
                    row.get(3)?,
                    row.get::<_, Option<i64>>(4)?,
                ) {
                    (Some(data), Some(width), Some(height), Some(fingerprint)) => {
                        Some(CoverThumb {
                            width,
                            height,
                            encoded: data.into(),
                            fingerprint: fingerprint as u64,
                        })
                    }
                    _ => None,
                };
                let stamp = ThumbStamp {
                    path: row.get(5)?,
                    mtime_ns: row.get(6)?,
                    size: row.get::<_, i64>(7)? as u64,
                    max_dim: row.get(8)?,
                };
                Ok((key, CachedThumb { thumb, stamp }))
            })
            .map_err(|e| format!("Cover cache error: {e}"))?;
        rows.collect::<Result<_, _>>()
            .map_err(|e| format!("Cover cache error: {e}"))
    }

    /// Stores `entries` and drops every other persisted thumbnail whose
    /// album key is not in `keep` (albums that left the library), in one
    /// transaction.
    pub fn store_thumbs(
        &self,
        entries: &[(String, CachedThumb)],
        keep: &HashSet<String>,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Cover cache transaction error: {e}"))?;
        {
            let mut insert = tx
                .prepare(
                    "INSERT OR REPLACE INTO cover_cache
                        (album_key, image_data, width, height, fingerprint,
                         src_path, src_mtime_ns, src_size, max_dim)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )
                .map_err(|e| format!("Cover cache error: {e}"))?;
            for (key, cached) in entries {
                insert
                    .execute(params![
                        key,
                        cached.thumb.as_ref().map(|t| t.encoded.as_ref()),
                        cached.thumb.as_ref().map(|t| t.width),
                        cached.thumb.as_ref().map(|t| t.height),
                        cached.thumb.as_ref().map(|t| t.fingerprint as i64),
                        cached.stamp.path,
                        cached.stamp.mtime_ns,
                        cached.stamp.size as i64,
                        cached.stamp.max_dim,
                    ])
                    .map_err(|e| format!("Cover cache error: {e}"))?;
            }
            let stale: Vec<String> = tx
                .prepare("SELECT album_key FROM cover_cache WHERE src_path IS NOT NULL")
                .and_then(|mut q| q.query_map([], |row| row.get(0))?.collect())
                .map_err(|e| format!("Cover cache error: {e}"))?;
            let mut delete = tx
                .prepare("DELETE FROM cover_cache WHERE album_key = ?1")
                .map_err(|e| format!("Cover cache error: {e}"))?;
            for key in stale.iter().filter(|k| !keep.contains(*k)) {
                delete
                    .execute(params![key])
                    .map_err(|e| format!("Cover cache error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Cover cache commit error: {e}"))
    }

    /// Forget the cached cover of one album, so the next scan re-reads it
    /// from the (retagged) files.
    pub fn remove_cached_cover(&self, album_key: &str) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM cover_cache WHERE album_key = ?1",
                params![album_key],
            )
            .map_err(|e| format!("Cover cache error: {e}"))?;
        Ok(())
    }

    /// Every persisted cover thumbnail of a remote provider's library, by
    /// album key. Unlike [`Self::cached_thumbs`] there is no file stamp to
    /// validate: a remote cover is only ever replaced by a fresh network
    /// fetch, never by comparing against a local file.
    pub fn cached_remote_thumbs(
        &self,
        provider_id: &str,
    ) -> Result<HashMap<String, CoverThumb>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT album_key, image_data, width, height, fingerprint
                 FROM remote_cover_cache WHERE provider_id = ?1",
            )
            .map_err(|e| format!("Remote cover cache error: {e}"))?;
        let rows = stmt
            .query_map(params![provider_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    CoverThumb {
                        encoded: row.get::<_, Vec<u8>>(1)?.into(),
                        width: row.get(2)?,
                        height: row.get(3)?,
                        fingerprint: row.get::<_, i64>(4)? as u64,
                    },
                ))
            })
            .map_err(|e| format!("Remote cover cache error: {e}"))?;
        rows.collect::<Result<_, _>>()
            .map_err(|e| format!("Remote cover cache error: {e}"))
    }

    /// Upserts (never deletes) a remote provider's cover thumbnails, one
    /// transaction per call; see [`Self::prune_remote_thumbs`] for dropping
    /// the ones that left the library.
    pub fn upsert_remote_thumbs(
        &self,
        provider_id: &str,
        entries: &[(String, CoverThumb)],
    ) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Remote cover cache transaction error: {e}"))?;
        {
            let mut insert = tx
                .prepare(
                    "INSERT OR REPLACE INTO remote_cover_cache
                        (provider_id, album_key, image_data, width, height, fingerprint)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(|e| format!("Remote cover cache error: {e}"))?;
            for (key, thumb) in entries {
                insert
                    .execute(params![
                        provider_id,
                        key,
                        thumb.encoded.as_ref(),
                        thumb.width,
                        thumb.height,
                        thumb.fingerprint as i64,
                    ])
                    .map_err(|e| format!("Remote cover cache error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Remote cover cache commit error: {e}"))
    }

    /// Deletes a remote provider's cached thumbnails whose album key is not
    /// in `keep` (left the library since the last sync, or the whole
    /// provider was removed, with `keep` empty).
    pub fn prune_remote_thumbs(
        &self,
        provider_id: &str,
        keep: &HashSet<String>,
    ) -> Result<usize, String> {
        let existing: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT album_key FROM remote_cover_cache WHERE provider_id = ?1")
                .map_err(|e| format!("Remote cover cache prune query error: {e}"))?;
            stmt.query_map(params![provider_id], |row| row.get(0))
                .map_err(|e| format!("Remote cover cache prune query error: {e}"))?
                .collect::<Result<_, _>>()
                .map_err(|e| format!("Remote cover cache prune row error: {e}"))?
        };
        let stale: Vec<&String> = existing.iter().filter(|k| !keep.contains(*k)).collect();
        if stale.is_empty() {
            return Ok(0);
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Remote cover cache prune transaction error: {e}"))?;
        let mut removed = 0;
        {
            let mut delete = tx
                .prepare("DELETE FROM remote_cover_cache WHERE provider_id = ?1 AND album_key = ?2")
                .map_err(|e| format!("Remote cover cache prune error: {e}"))?;
            for key in &stale {
                removed += delete
                    .execute(params![provider_id, key])
                    .map_err(|e| format!("Remote cover cache prune error: {e}"))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Remote cover cache prune commit error: {e}"))?;
        Ok(removed)
    }
}
