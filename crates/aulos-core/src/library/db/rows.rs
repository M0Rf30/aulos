// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reading [`Track`]s out of the `tracks` table: the one column list every
//! track query selects, and the mapping from a result row, which finds each
//! column by name once per statement (so the order of a query's columns is
//! free) and reads it with `?` (a malformed row is an error, never a silently
//! defaulted field).

use super::LibraryDb;
use crate::library::Track;
use rusqlite::types::ToSql;
use rusqlite::{Row, Statement};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// The `tracks` columns a [`Track`] is built from, each prefixed with
/// `$prefix` (`"t."` for an aliased table). `album_artist` is the album's
/// grouping artist, with compilations resolved (the raw tag is the
/// `album_artist` column, which only the scanner and smart-playlist rules use).
macro_rules! track_columns {
    () => {
        $crate::library::db::track_columns!("")
    };
    ($p:literal) => {
        concat!(
            $p,
            "id, ",
            $p,
            "path, ",
            $p,
            "title, ",
            $p,
            "artist, ",
            $p,
            "group_artist AS album_artist, ",
            $p,
            "album, ",
            $p,
            "genre, ",
            $p,
            "track_number, ",
            $p,
            "disc_number, ",
            $p,
            "year, ",
            $p,
            "duration_ms, ",
            $p,
            "bitrate, ",
            $p,
            "sample_rate, ",
            $p,
            "provider, ",
            $p,
            "provider_track_id, ",
            $p,
            "is_favorite, ",
            $p,
            "rating, ",
            $p,
            "rg_track_gain, ",
            $p,
            "rg_album_gain, ",
            $p,
            "bit_depth, ",
            $p,
            "release_type, ",
            $p,
            "added_at, ",
            $p,
            "favorited_at, ",
            $p,
            "suffix"
        )
    };
}

pub(in crate::library) use track_columns;

/// SQL condition keeping the rows whose file is present.
pub(in crate::library) const LIVE: &str = "missing_since = 0";

/// Column positions of a statement that selects [`track_columns!`].
pub(in crate::library) struct TrackReader {
    id: usize,
    path: usize,
    title: usize,
    artist: usize,
    album_artist: usize,
    album: usize,
    genre: usize,
    track_number: usize,
    disc_number: usize,
    year: usize,
    duration_ms: usize,
    bitrate: usize,
    sample_rate: usize,
    provider: usize,
    source_uri: usize,
    is_favorite: usize,
    rating: usize,
    rg_track_gain: usize,
    rg_album_gain: usize,
    bit_depth: usize,
    release_type: usize,
    added_at: usize,
    favorited_at: usize,
    suffix: usize,
    /// Provider ids seen so far, so every track of one provider shares a
    /// single allocation.
    providers: HashMap<String, Arc<str>>,
}

impl TrackReader {
    pub(in crate::library) fn new(stmt: &Statement<'_>) -> rusqlite::Result<Self> {
        let at = |name: &str| stmt.column_index(name);
        Ok(Self {
            id: at("id")?,
            path: at("path")?,
            title: at("title")?,
            artist: at("artist")?,
            album_artist: at("album_artist")?,
            album: at("album")?,
            genre: at("genre")?,
            track_number: at("track_number")?,
            disc_number: at("disc_number")?,
            year: at("year")?,
            duration_ms: at("duration_ms")?,
            bitrate: at("bitrate")?,
            sample_rate: at("sample_rate")?,
            provider: at("provider")?,
            source_uri: at("provider_track_id")?,
            is_favorite: at("is_favorite")?,
            rating: at("rating")?,
            rg_track_gain: at("rg_track_gain")?,
            rg_album_gain: at("rg_album_gain")?,
            bit_depth: at("bit_depth")?,
            release_type: at("release_type")?,
            added_at: at("added_at")?,
            favorited_at: at("favorited_at")?,
            suffix: at("suffix")?,
            providers: HashMap::new(),
        })
    }

    pub(in crate::library) fn read(&mut self, row: &Row<'_>) -> rusqlite::Result<Track> {
        let provider = row.get_ref(self.provider)?.as_str()?;
        let provider_id = match self.providers.get(provider) {
            Some(shared) => Arc::clone(shared),
            None => {
                let shared: Arc<str> = Arc::from(provider);
                self.providers
                    .insert(provider.to_owned(), Arc::clone(&shared));
                shared
            }
        };
        Ok(Track {
            id: row.get(self.id)?,
            path: PathBuf::from(row.get_ref(self.path)?.as_str()?),
            title: row.get(self.title)?,
            artist: row.get(self.artist)?,
            album_artist: row.get(self.album_artist)?,
            album: row.get(self.album)?,
            genre: row.get(self.genre)?,
            track_number: row.get(self.track_number)?,
            disc_number: row.get(self.disc_number)?,
            year: row.get(self.year)?,
            duration: Duration::from_millis(row.get::<_, i64>(self.duration_ms)?.max(0) as u64),
            bitrate: row.get(self.bitrate)?,
            sample_rate: row.get(self.sample_rate)?,
            bit_depth: row.get(self.bit_depth)?,
            provider_id,
            source_uri: row.get(self.source_uri)?,
            is_favorite: row.get::<_, i64>(self.is_favorite)? != 0,
            rating: row.get(self.rating)?,
            rg_track_gain: row.get(self.rg_track_gain)?,
            rg_album_gain: row.get(self.rg_album_gain)?,
            release_type: row.get(self.release_type)?,
            added_at: row.get(self.added_at)?,
            favorited_at: row.get(self.favorited_at)?,
            suffix: row.get(self.suffix)?,
        })
    }
}

impl LibraryDb {
    /// Runs `sql` (selecting [`track_columns!`]) and collects its tracks.
    pub(in crate::library) fn query_tracks(
        &self,
        sql: &str,
        params: &[&dyn ToSql],
        what: &str,
    ) -> Result<Vec<Track>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(sql)
            .map_err(|e| format!("{what} error: {e}"))?;
        let mut reader = TrackReader::new(&stmt).map_err(|e| format!("{what} error: {e}"))?;
        let rows = stmt
            .query_map(params, |row| reader.read(row))
            .map_err(|e| format!("{what} error: {e}"))?;
        rows.collect::<Result<_, _>>()
            .map_err(|e| format!("{what} row error: {e}"))
    }
}
