// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The database schema: the base tables and the table of versioned
//! migrations that bring any older database to [`LATEST_SCHEMA_VERSION`].
//!
//! A migration is a [`Migration`] row: its target version and a function that
//! applies it inside one transaction. The runner applies the missing ones in
//! order, stamps `PRAGMA user_version` with the same transaction, and, for the
//! migrations that rewrite user data, first writes a snapshot of the database
//! next to it (see [`super::backup`]) so a bad migration is never the end of
//! someone's favourites and playlists.

use super::backup;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

/// Version of what the tag and format parsers extract from a file or a
/// server response (dates, bit depth, release types, suffix, ...). Bump it
/// whenever a parser change should reach already-stored rows: on the next
/// open every local file is re-probed and every remote library re-synced.
pub(super) const PARSER_VERSION: i64 = 2;

/// Base schema for the tracks table.
pub(super) const SCHEMA_BASE: &str = "
    CREATE TABLE IF NOT EXISTS tracks (
        id           INTEGER PRIMARY KEY AUTOINCREMENT,
        path         TEXT NOT NULL UNIQUE,
        title        TEXT NOT NULL DEFAULT '',
        artist       TEXT NOT NULL DEFAULT '',
        album_artist TEXT NOT NULL DEFAULT '',
        album        TEXT NOT NULL DEFAULT '',
        genre        TEXT NOT NULL DEFAULT '',
        track_number INTEGER NOT NULL DEFAULT 0,
        disc_number  INTEGER NOT NULL DEFAULT 0,
        year         INTEGER NOT NULL DEFAULT 0,
        duration_ms  INTEGER NOT NULL DEFAULT 0,
        bitrate      INTEGER NOT NULL DEFAULT 0,
        sample_rate  INTEGER NOT NULL DEFAULT 0,
        mtime        INTEGER NOT NULL DEFAULT 0
    );

    CREATE TABLE IF NOT EXISTS cover_cache (
        album_key TEXT PRIMARY KEY,
        image_data BLOB
    );
";

/// One schema step.
struct Migration {
    /// The `PRAGMA user_version` the database has once this has run.
    version: u32,
    /// Applies the step; runs inside a transaction the runner commits.
    up: fn(&Connection) -> Result<(), String>,
    /// The step rewrites stored rows: snapshot the database first.
    snapshot: bool,
    /// The step rebuilds a table other tables reference, so foreign keys are
    /// switched off around it (the pragma is a no-op inside a transaction).
    foreign_keys_off: bool,
}

const fn step(version: u32, up: fn(&Connection) -> Result<(), String>) -> Migration {
    Migration {
        version,
        up,
        snapshot: false,
        foreign_keys_off: false,
    }
}

const fn rewriting(version: u32, up: fn(&Connection) -> Result<(), String>) -> Migration {
    Migration {
        version,
        up,
        snapshot: true,
        foreign_keys_off: false,
    }
}

/// Every migration, oldest first.
const MIGRATIONS: &[Migration] = &[
    step(1, v1_provider_columns),
    step(2, v2_favorites_ratings_playlists),
    step(3, v3_podcasts_radio),
    step(4, v4_downloaded_path),
    step(5, v5_smart_playlists),
    step(6, v6_genre_index),
    step(7, v7_podcast_author),
    step(8, v8_play_history),
    rewriting(9, v9_bit_depth),
    step(10, v10_radio_codec),
    rewriting(11, v11_added_at),
    step(12, v12_thumbnail_stamps),
    step(13, v13_remote_covers),
    step(14, v14_playlist_track_index),
    step(15, v15_remote_sync_state),
    rewriting(16, v16_suffix),
    rewriting(17, v17_subsonic_locators),
    Migration {
        version: 18,
        up: v18_track_path_per_provider,
        snapshot: true,
        foreign_keys_off: true,
    },
    rewriting(19, v19_soft_delete_and_album_identity),
];

/// The newest `PRAGMA user_version` this build knows.
pub const LATEST_SCHEMA_VERSION: u32 = MIGRATIONS[MIGRATIONS.len() - 1].version;

/// The prefix of the error [`migrate`] returns for a database written by a
/// newer Aulos. It is not damage, so it is never "recovered" by moving the
/// file away.
pub(super) const NEWER_SCHEMA_PREFIX: &str = "The library database (schema";

/// The database's `PRAGMA user_version`.
pub(super) fn user_version(conn: &Connection) -> Result<u32, String> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("Migration version error: {e}"))
}

/// Bring the database to [`LATEST_SCHEMA_VERSION`] and apply the parser
/// version. `path` is the database file, `None` in memory (no snapshots).
pub(super) fn migrate(conn: &Connection, path: Option<&Path>) -> Result<(), String> {
    let version = user_version(conn)?;
    if version > LATEST_SCHEMA_VERSION {
        return Err(format!(
            "{NEWER_SCHEMA_PREFIX} {version}) is from a newer Aulos \
             (this one knows schema {LATEST_SCHEMA_VERSION})"
        ));
    }

    for migration in MIGRATIONS.iter().filter(|m| m.version > version) {
        let n = migration.version;
        // A fresh database has nothing to lose.
        if migration.snapshot && version > 0 && has_tracks(conn) {
            backup::snapshot(conn, path, &format!("pre-v{n}"));
        }
        if migration.foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys=OFF;")
                .map_err(|e| format!("Migration v{n} error (foreign keys off): {e}"))?;
        }
        let applied = apply(conn, migration);
        if migration.foreign_keys_off {
            conn.execute_batch("PRAGMA foreign_keys=ON;")
                .map_err(|e| format!("Migration v{n} error (foreign keys on): {e}"))?;
        }
        applied?;
    }

    apply_parser_version(conn, path)?;

    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Orphan repair transaction error: {e}"))?;
    tx.execute(
        "DELETE FROM playlist_tracks
         WHERE playlist_id NOT IN (SELECT id FROM playlists)
            OR track_id NOT IN (SELECT id FROM tracks)",
        [],
    )
    .map_err(|e| format!("Orphan repair error: {e}"))?;
    tx.commit()
        .map_err(|e| format!("Orphan repair commit error: {e}"))
}

fn apply(conn: &Connection, migration: &Migration) -> Result<(), String> {
    let n = migration.version;
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Migration v{n} transaction error: {e}"))?;
    (migration.up)(&tx)?;
    tx.execute_batch(&format!("PRAGMA user_version={n};"))
        .map_err(|e| format!("Migration v{n} error (version): {e}"))?;
    tx.commit()
        .map_err(|e| format!("Migration v{n} commit error: {e}"))
}

fn has_tracks(conn: &Connection) -> bool {
    conn.query_row("SELECT EXISTS (SELECT 1 FROM tracks)", [], |row| {
        row.get::<_, bool>(0)
    })
    .unwrap_or(false)
}

/// Re-reads what the tag and format parsers produced under an older
/// [`PARSER_VERSION`]: zeroing each local track's stored mtime makes the
/// next scan re-probe every file, and dropping the remote sync markers
/// makes the next remote sync run in full instead of being skipped for
/// an unchanged server.
fn apply_parser_version(conn: &Connection, path: Option<&Path>) -> Result<(), String> {
    let stored: i64 = conn
        .query_row(
            "SELECT value FROM library_meta WHERE key = 'parser_version'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("Parser version read error: {e}"))?
        .unwrap_or(0);
    if stored >= PARSER_VERSION {
        return Ok(());
    }
    if has_tracks(conn) {
        backup::snapshot(conn, path, &format!("pre-parser-v{PARSER_VERSION}"));
    }
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Parser version transaction error: {e}"))?;
    tx.execute("UPDATE tracks SET mtime = 0 WHERE provider = 'local'", [])
        .map_err(|e| format!("Parser version error (rescan): {e}"))?;
    tx.execute("DELETE FROM remote_sync_state", [])
        .map_err(|e| format!("Parser version error (resync): {e}"))?;
    tx.execute(
        "INSERT INTO library_meta (key, value) VALUES ('parser_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![PARSER_VERSION],
    )
    .map_err(|e| format!("Parser version error (store): {e}"))?;
    tx.commit()
        .map_err(|e| format!("Parser version commit error: {e}"))
}

/// Whether `table` has a `column`.
pub(super) fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| format!("PRAGMA error: {e}"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("PRAGMA query error: {e}"))?
        .filter_map(Result::ok)
        .any(|name| name == column);
    Ok(exists)
}

/// Adds `column` to `table` unless it is there already (a database written
/// before versions were stamped can have some of them).
fn add_column(
    conn: &Connection,
    version: u32,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), String> {
    if column_exists(conn, table, column)? {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "ALTER TABLE {table} ADD COLUMN {column} {definition};"
    ))
    .map_err(|e| format!("Migration v{version} error ({column}): {e}"))
}

fn batch(conn: &Connection, version: u32, what: &str, sql: &str) -> Result<(), String> {
    conn.execute_batch(sql)
        .map_err(|e| format!("Migration v{version} error ({what}): {e}"))
}

fn v1_provider_columns(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        1,
        "tracks",
        "provider",
        "TEXT NOT NULL DEFAULT 'local'",
    )?;
    add_column(
        conn,
        1,
        "tracks",
        "provider_track_id",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    conn.execute(
        "UPDATE tracks SET provider_track_id = path WHERE provider_track_id = ''",
        [],
    )
    .map_err(|e| format!("Migration v1 error (backfill): {e}"))?;
    batch(
        conn,
        1,
        "indexes",
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_tracks_provider_id
             ON tracks(provider, provider_track_id);
         CREATE INDEX IF NOT EXISTS idx_tracks_provider ON tracks(provider);",
    )
}

fn v2_favorites_ratings_playlists(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        2,
        "tracks",
        "is_favorite",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column(conn, 2, "tracks", "rating", "INTEGER")?;
    add_column(conn, 2, "tracks", "rg_track_gain", "REAL")?;
    add_column(conn, 2, "tracks", "rg_album_gain", "REAL")?;
    batch(
        conn,
        2,
        "schema",
        "CREATE TABLE IF NOT EXISTS playlists (
             id         INTEGER PRIMARY KEY AUTOINCREMENT,
             name       TEXT NOT NULL,
             created_at TEXT NOT NULL DEFAULT (datetime('now'))
         );
         CREATE TABLE IF NOT EXISTS playlist_tracks (
             playlist_id INTEGER NOT NULL,
             track_id    INTEGER NOT NULL,
             position    INTEGER NOT NULL,
             FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE,
             FOREIGN KEY (track_id) REFERENCES tracks(id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS idx_playlist_tracks_playlist
             ON playlist_tracks(playlist_id, position);",
    )
}

fn v3_podcasts_radio(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        3,
        "schema",
        "CREATE TABLE IF NOT EXISTS podcasts (
             id             INTEGER PRIMARY KEY AUTOINCREMENT,
             feed_url       TEXT NOT NULL UNIQUE,
             title          TEXT NOT NULL DEFAULT '',
             description    TEXT NOT NULL DEFAULT '',
             image_url      TEXT NOT NULL DEFAULT '',
             last_refreshed INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS podcast_episodes (
             id             INTEGER PRIMARY KEY AUTOINCREMENT,
             podcast_id     INTEGER NOT NULL REFERENCES podcasts(id) ON DELETE CASCADE,
             guid           TEXT NOT NULL,
             title          TEXT NOT NULL DEFAULT '',
             enclosure_url  TEXT NOT NULL,
             mime           TEXT NOT NULL DEFAULT '',
             duration_secs  INTEGER NOT NULL DEFAULT 0,
             pub_date       INTEGER NOT NULL DEFAULT 0,
             description    TEXT NOT NULL DEFAULT '',
             position_ms    INTEGER NOT NULL DEFAULT 0,
             played         INTEGER NOT NULL DEFAULT 0,
             UNIQUE(podcast_id, guid)
         );
         CREATE INDEX IF NOT EXISTS idx_podcast_episodes_podcast_pubdate
             ON podcast_episodes(podcast_id, pub_date DESC);
         CREATE TABLE IF NOT EXISTS radio_stations (
             id           INTEGER PRIMARY KEY AUTOINCREMENT,
             name         TEXT NOT NULL,
             stream_url   TEXT NOT NULL UNIQUE,
             homepage     TEXT NOT NULL DEFAULT '',
             favicon_url  TEXT NOT NULL DEFAULT '',
             tags         TEXT NOT NULL DEFAULT ''
         );",
    )
}

fn v4_downloaded_path(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        4,
        "schema",
        "ALTER TABLE podcast_episodes ADD COLUMN downloaded_path TEXT NOT NULL DEFAULT '';",
    )
}

fn v5_smart_playlists(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        5,
        "schema",
        "CREATE TABLE IF NOT EXISTS smart_playlists (
             id         INTEGER PRIMARY KEY AUTOINCREMENT,
             name       TEXT NOT NULL,
             definition TEXT NOT NULL,
             created_at TEXT NOT NULL DEFAULT (datetime('now'))
         );",
    )
}

fn v6_genre_index(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        6,
        "schema",
        "CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);",
    )
}

fn v7_podcast_author(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        7,
        "schema",
        "ALTER TABLE podcasts ADD COLUMN author TEXT NOT NULL DEFAULT '';",
    )
}

fn v8_play_history(conn: &Connection) -> Result<(), String> {
    batch(
        conn,
        8,
        "schema",
        "CREATE TABLE IF NOT EXISTS play_history (
             id        INTEGER PRIMARY KEY AUTOINCREMENT,
             track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
             played_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_play_history_played_at
             ON play_history(played_at);
         CREATE INDEX IF NOT EXISTS idx_play_history_track
             ON play_history(track_id);",
    )
}

fn v9_bit_depth(conn: &Connection) -> Result<(), String> {
    add_column(conn, 9, "tracks", "bit_depth", "INTEGER NOT NULL DEFAULT 0")?;
    // Local files are skipped by the scanner while their mtime matches,
    // so reset it to make the next scan read the bit depth of each.
    batch(
        conn,
        9,
        "rescan",
        "UPDATE tracks SET mtime = 0 WHERE provider = 'local';",
    )
}

fn v10_radio_codec(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        10,
        "radio_stations",
        "codec",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    add_column(
        conn,
        10,
        "radio_stations",
        "bitrate_kbps",
        "INTEGER NOT NULL DEFAULT 0",
    )
}

fn v11_added_at(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        11,
        "tracks",
        "release_type",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    add_column(conn, 11, "tracks", "added_at", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(
        conn,
        11,
        "tracks",
        "favorited_at",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    // The file's modification time stands in for the date a known
    // track was added; the rescan below fills in the rest.
    batch(
        conn,
        11,
        "backfill",
        "UPDATE tracks SET added_at = mtime WHERE added_at = 0 AND mtime > 0;
         UPDATE tracks SET mtime = 0 WHERE provider = 'local';",
    )
}

fn v12_thumbnail_stamps(conn: &Connection) -> Result<(), String> {
    // Persisted grid thumbnails: `image_data` holds the encoded
    // thumbnail, the rest says what it was made from.
    for (column, definition) in [
        ("width", "INTEGER"),
        ("height", "INTEGER"),
        ("fingerprint", "INTEGER"),
        ("src_path", "TEXT"),
        ("src_mtime_ns", "INTEGER"),
        ("src_size", "INTEGER"),
        ("max_dim", "INTEGER"),
    ] {
        add_column(conn, 12, "cover_cache", column, definition)?;
    }
    Ok(())
}

fn v13_remote_covers(conn: &Connection) -> Result<(), String> {
    // A remote provider's library is fetched over the network, so
    // it is cached here (scoped by `provider_id`, unlike
    // `cover_cache`, because its album keys are not: two providers
    // can share an artist/album pair) to paint instantly on the
    // next provider switch or app restart while a fresh sync runs.
    batch(
        conn,
        13,
        "schema",
        "CREATE TABLE IF NOT EXISTS remote_cover_cache (
            provider_id TEXT NOT NULL,
            album_key   TEXT NOT NULL,
            image_data  BLOB NOT NULL,
            width       INTEGER NOT NULL,
            height      INTEGER NOT NULL,
            fingerprint INTEGER NOT NULL,
            PRIMARY KEY (provider_id, album_key)
        );",
    )
}

fn v14_playlist_track_index(conn: &Connection) -> Result<(), String> {
    // The cascade from `tracks` looks up `playlist_tracks` by
    // `track_id`; without this index every deleted track scans it.
    batch(
        conn,
        14,
        "schema",
        "CREATE INDEX IF NOT EXISTS idx_playlist_tracks_track
             ON playlist_tracks(track_id);",
    )
}

fn v15_remote_sync_state(conn: &Connection) -> Result<(), String> {
    // The server-side library marker (e.g. last scan time) a remote
    // provider's cached library was synced at, so an unchanged
    // server skips the full resync.
    batch(
        conn,
        15,
        "schema",
        "CREATE TABLE IF NOT EXISTS remote_sync_state (
            provider_id TEXT PRIMARY KEY,
            marker      INTEGER NOT NULL
        );",
    )
}

fn v16_suffix(conn: &Connection) -> Result<(), String> {
    add_column(conn, 16, "tracks", "suffix", "TEXT NOT NULL DEFAULT ''")?;
    // A local path carries the suffix; a Subsonic track gets it from
    // the server at its next sync (MPD tracks are not stored).
    let rows: Vec<(i64, String)> = {
        let mut select = conn
            .prepare("SELECT id, path FROM tracks WHERE provider = 'local'")
            .map_err(|e| format!("Migration v16 error (select): {e}"))?;
        select
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| format!("Migration v16 error (select): {e}"))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("Migration v16 error (select): {e}"))?
    };
    let mut update = conn
        .prepare("UPDATE tracks SET suffix = ?1 WHERE id = ?2")
        .map_err(|e| format!("Migration v16 error (update): {e}"))?;
    for (id, path) in rows {
        update
            .execute(params![crate::library::suffix_of(&path), id])
            .map_err(|e| format!("Migration v16 error (update): {e}"))?;
    }
    batch(
        conn,
        16,
        "meta",
        "CREATE TABLE IF NOT EXISTS library_meta (
            key   TEXT PRIMARY KEY,
            value INTEGER NOT NULL
        );",
    )
}

fn v17_subsonic_locators(conn: &Connection) -> Result<(), String> {
    // A Subsonic track's `provider_track_id` (the `Track::source_uri`)
    // used to be its signed stream URL, whose query string carries the
    // account's user name and login token. It is now the credential-free
    // locator `subsonic://<provider-id>/<song-id>` (the song id is the
    // track's `path`) and the player signs the URL at playback, so
    // rewrite the rows an older version stored.
    batch(
        conn,
        17,
        "locators",
        "UPDATE tracks
            SET provider_track_id = 'subsonic://' || provider || '/' || path
          WHERE substr(provider, 1, 8) = 'subsonic'
            AND (provider_track_id LIKE 'http://%'
                 OR provider_track_id LIKE 'https://%');",
    )
}

/// Migration v18: a track's `path` is unique per provider, not globally.
///
/// Servers number their songs independently (Subsonic ids are small
/// integers), so two providers can both hold song `"1234"`; with
/// `path TEXT UNIQUE` the second provider's sync overwrote the first's
/// row and flipped its `provider`. SQLite cannot drop an inline UNIQUE
/// constraint, so the table is rebuilt with `UNIQUE(provider, path)`,
/// keeping every row, id, and the id counter. Rows already merged by the
/// old key cannot be told apart, so the remote sync markers are cleared
/// to make every remote library resync in full and restore its tracks.
fn v18_track_path_per_provider(conn: &Connection) -> Result<(), String> {
    let counter: Option<i64> = conn
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'tracks'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("Migration v18 error (counter): {e}"))?;
    batch(
        conn,
        18,
        "rebuild",
        "CREATE TABLE tracks_v18 (
             id                INTEGER PRIMARY KEY AUTOINCREMENT,
             path              TEXT NOT NULL,
             title             TEXT NOT NULL DEFAULT '',
             artist            TEXT NOT NULL DEFAULT '',
             album_artist      TEXT NOT NULL DEFAULT '',
             album             TEXT NOT NULL DEFAULT '',
             genre             TEXT NOT NULL DEFAULT '',
             track_number      INTEGER NOT NULL DEFAULT 0,
             disc_number       INTEGER NOT NULL DEFAULT 0,
             year              INTEGER NOT NULL DEFAULT 0,
             duration_ms       INTEGER NOT NULL DEFAULT 0,
             bitrate           INTEGER NOT NULL DEFAULT 0,
             sample_rate       INTEGER NOT NULL DEFAULT 0,
             mtime             INTEGER NOT NULL DEFAULT 0,
             provider          TEXT NOT NULL DEFAULT 'local',
             provider_track_id TEXT NOT NULL DEFAULT '',
             is_favorite       INTEGER NOT NULL DEFAULT 0,
             rating            INTEGER,
             rg_track_gain     REAL,
             rg_album_gain     REAL,
             bit_depth         INTEGER NOT NULL DEFAULT 0,
             release_type      TEXT NOT NULL DEFAULT '',
             added_at          INTEGER NOT NULL DEFAULT 0,
             favorited_at      INTEGER NOT NULL DEFAULT 0,
             suffix            TEXT NOT NULL DEFAULT '',
             UNIQUE(provider, path)
         );
         INSERT INTO tracks_v18 (id, path, title, artist, album_artist, album, genre,
             track_number, disc_number, year, duration_ms, bitrate, sample_rate, mtime,
             provider, provider_track_id, is_favorite, rating, rg_track_gain, rg_album_gain,
             bit_depth, release_type, added_at, favorited_at, suffix)
         SELECT id, path, title, artist, album_artist, album, genre,
             track_number, disc_number, year, duration_ms, bitrate, sample_rate, mtime,
             provider, provider_track_id, is_favorite, rating, rg_track_gain, rg_album_gain,
             bit_depth, release_type, added_at, favorited_at, suffix
         FROM tracks;
         DROP TABLE tracks;
         ALTER TABLE tracks_v18 RENAME TO tracks;
         CREATE INDEX idx_tracks_album ON tracks(album);
         CREATE INDEX idx_tracks_artist ON tracks(artist);
         CREATE INDEX idx_tracks_album_artist ON tracks(album_artist);
         CREATE INDEX idx_tracks_album_grouping
             ON tracks(album_artist, album, disc_number, track_number);
         CREATE INDEX idx_tracks_genre ON tracks(genre);
         CREATE INDEX idx_tracks_provider ON tracks(provider);
         CREATE UNIQUE INDEX idx_tracks_provider_id ON tracks(provider, provider_track_id);
         DELETE FROM remote_sync_state;",
    )?;
    if let Some(counter) = counter {
        // Ids of deleted tracks must not be handed out again.
        conn.execute(
            "UPDATE sqlite_sequence SET seq = MAX(seq, ?1) WHERE name = 'tracks'",
            params![counter],
        )
        .map_err(|e| format!("Migration v18 error (counter): {e}"))?;
    }
    Ok(())
}

/// Migration v19: files that vanish are kept (as `missing_since`) instead of
/// deleted, with what is needed to recognise a moved file and to group
/// albums without recomputing it on every load.
///
/// - `missing_since`: Unix seconds the file was found gone; `0` while it is
///   there. Every library query skips such rows; favourites, ratings, play
///   history and playlist entries stay attached until the row is purged, and
///   a file that comes back (or is moved elsewhere, see
///   `LibraryDb::upsert_scanned`) revives it.
/// - `size`: the file's size in bytes (`0` = unknown), checked together with
///   the mtime to detect a change and used to recognise a moved file.
/// - `group_artist`: the artist the track's album is filed under, the album
///   artist with compilations already resolved to "Various Artists" (see
///   `LibraryDb::regroup_albums`). Together with `album` it is the album's
///   persisted identity, indexed so Home's shelves and the library load
///   group in SQL order instead of in memory.
/// - `probe_failures`: files that could not be read, with the mtime and size
///   they had, so they are not probed again until they change.
///
/// The partial indexes serve the queries that all filter on
/// `missing_since = 0` (and the favourites lists, which no index served); the old whole-table ones they supersede are dropped.
fn v19_soft_delete_and_album_identity(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        19,
        "tracks",
        "missing_since",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column(conn, 19, "tracks", "size", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(
        conn,
        19,
        "tracks",
        "group_artist",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    batch(
        conn,
        19,
        "schema",
        "UPDATE tracks SET group_artist = album_artist;
         CREATE TABLE IF NOT EXISTS probe_failures (
             path      TEXT PRIMARY KEY,
             mtime     INTEGER NOT NULL,
             size      INTEGER NOT NULL,
             error     TEXT NOT NULL DEFAULT '',
             failed_at INTEGER NOT NULL DEFAULT 0
         );
         DROP INDEX IF EXISTS idx_tracks_album_grouping;
         DROP INDEX IF EXISTS idx_tracks_album_artist;
         DROP INDEX IF EXISTS idx_tracks_album;
         CREATE INDEX idx_tracks_browse
             ON tracks(provider, group_artist, album, disc_number, track_number)
             WHERE missing_since = 0;
         CREATE INDEX idx_tracks_provider_album ON tracks(provider, album);
         CREATE INDEX idx_tracks_recent
             ON tracks(provider, added_at) WHERE missing_since = 0;
         CREATE INDEX idx_tracks_favorites
             ON tracks(provider, favorited_at) WHERE is_favorite = 1 AND missing_since = 0;
         CREATE INDEX idx_tracks_missing ON tracks(missing_since) WHERE missing_since > 0;
         CREATE INDEX idx_tracks_fingerprint ON tracks(size, duration_ms)
             WHERE missing_since > 0;",
    )?;
    super::missing::regroup_all(conn).map_err(|e| format!("Migration v19 error (albums): {e}"))
}
