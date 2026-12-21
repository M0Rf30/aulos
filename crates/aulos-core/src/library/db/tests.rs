use super::*;
use crate::library::Track;
use crate::library::covers::{CachedThumb, CoverThumb, ThumbStamp};
use rusqlite::params;
use schema::SCHEMA_BASE;
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use web_time::{SystemTime, UNIX_EPOCH};

impl LibraryDb {
    fn run_migration(&self) -> Result<(), String> {
        schema::migrate(&self.conn, None)
    }

    fn column_exists(&self, table: &str, column: &str) -> Result<bool, String> {
        schema::column_exists(&self.conn, table, column)
    }
}

fn bare(conn: Connection) -> LibraryDb {
    LibraryDb::from_connection(PooledConnection::detached(conn))
}

fn temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "aulos-db-{label}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn insert_local(db: &LibraryDb, path: &Path) -> i64 {
    let path = path.to_string_lossy();
    db.conn
        .execute(
            "INSERT INTO tracks (path, provider, provider_track_id) VALUES (?1, 'local', ?1)",
            params![path.as_ref()],
        )
        .unwrap();
    db.conn.last_insert_rowid()
}

#[test]
fn migration_v16_backfills_the_suffix_of_local_tracks() {
    let db = LibraryDb::open_memory().unwrap();
    let id = insert_local(&db, Path::new("/music/Album/01 Song.FLAC"));
    db.conn
        .execute_batch("UPDATE tracks SET suffix = ''; PRAGMA user_version=15;")
        .unwrap();

    db.run_migration().unwrap();

    let suffix: String = db
        .conn
        .query_row("SELECT suffix FROM tracks WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(suffix, "flac");
}

#[test]
fn migration_v17_drops_signed_urls_from_subsonic_rows() {
    let db = LibraryDb::open_memory().unwrap();
    insert_local(&db, Path::new("/music/a.flac"));
    let insert = |provider: &str, path: &str, stored: &str| {
        db.conn
            .execute(
                "INSERT INTO tracks (path, provider, provider_track_id) VALUES (?1, ?2, ?3)",
                params![path, provider, stored],
            )
            .unwrap();
    };
    insert(
        "subsonic-home",
        "song-1",
        "https://music.example.com/rest/stream?u=alice&t=tok&s=salt&id=song-1",
    );
    insert(
        "subsonic-lan",
        "song-2",
        "http://192.168.1.2/rest/stream?u=bob&t=x",
    );
    insert("subsonic-new", "song-3", "subsonic://subsonic-new/song-3");
    // Not Subsonic: a podcast row keeps its stored URL.
    insert("podcast", "ep-1", "https://feed.example.com/ep1.mp3");
    db.conn.execute_batch("PRAGMA user_version=16;").unwrap();

    db.run_migration().unwrap();

    let stored = |path: &str| -> String {
        db.conn
            .query_row(
                "SELECT provider_track_id FROM tracks WHERE path = ?1",
                [path],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(stored("song-1"), "subsonic://subsonic-home/song-1");
    assert_eq!(stored("song-2"), "subsonic://subsonic-lan/song-2");
    assert_eq!(stored("song-3"), "subsonic://subsonic-new/song-3");
    assert_eq!(stored("ep-1"), "https://feed.example.com/ep1.mp3");
    assert_eq!(stored("/music/a.flac"), "/music/a.flac");
    let tracks = db.all_tracks(Some("subsonic-home")).unwrap();
    assert_eq!(tracks[0].source_uri, "subsonic://subsonic-home/song-1");
}

#[test]
fn a_new_parser_version_rescans_local_files_and_resyncs_remotes_once() {
    let db = LibraryDb::open_memory().unwrap();
    let id = insert_local(&db, Path::new("/tmp/aulos-parser.mp3"));
    let mtime = |db: &LibraryDb| -> i64 {
        db.conn
            .query_row("SELECT mtime FROM tracks WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap()
    };

    // A database last opened by an older parser.
    db.conn
        .execute_batch(
            "UPDATE tracks SET mtime = 1234;
             UPDATE library_meta SET value = 0 WHERE key = 'parser_version';",
        )
        .unwrap();
    db.set_sync_marker("subsonic-0", Some(42)).unwrap();

    db.run_migration().unwrap();
    assert_eq!(mtime(&db), 0, "local file is re-probed");
    assert_eq!(db.sync_marker("subsonic-0"), None, "remote is re-synced");

    // Opening again at the same version leaves the new state alone.
    db.conn
        .execute_batch("UPDATE tracks SET mtime = 1234;")
        .unwrap();
    db.set_sync_marker("subsonic-0", Some(42)).unwrap();
    db.run_migration().unwrap();
    assert_eq!(mtime(&db), 1234);
    assert_eq!(db.sync_marker("subsonic-0"), Some(42));
}

#[test]
fn foreign_keys_reject_orphans_and_cascade_track_deletes() {
    let db = LibraryDb::open_memory().unwrap();
    assert_eq!(
        db.conn
            .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );

    let track_id = insert_local(&db, Path::new("/tmp/aulos-cascade.mp3"));
    let playlist = db.create_playlist("test").unwrap();
    db.add_to_playlist(&playlist.id, &[track_id.to_string()])
        .unwrap();
    assert!(
        db.add_to_playlist(&playlist.id, &["999999".to_string()])
            .is_err()
    );

    db.conn
        .execute("DELETE FROM tracks WHERE id = ?1", params![track_id])
        .unwrap();
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM playlist_tracks", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn migrations_roll_back_failures_and_are_idempotent() {
    let mut conn = Connection::open_in_memory().unwrap();
    LibraryDb::configure_connection(&mut conn).unwrap();
    conn.execute_batch(SCHEMA_BASE).unwrap();
    conn.execute_batch("CREATE VIEW idx_tracks_provider AS SELECT 1;")
        .unwrap();
    let db = bare(conn);

    assert!(db.run_migration().is_err());
    assert!(!db.column_exists("tracks", "provider").unwrap());
    assert_eq!(
        db.conn
            .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
            .unwrap(),
        0
    );

    db.conn
        .execute_batch("DROP VIEW idx_tracks_provider;")
        .unwrap();
    db.run_migration().unwrap();
    db.run_migration().unwrap();
    assert!(db.column_exists("tracks", "rg_album_gain").unwrap());
    // v5 added the smart_playlists table, v6 added the genre index, v7
    // added podcasts.author; assert all so this test keeps pinning the
    // migration ladder's head.
    assert!(
        db.conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='smart_playlists'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .is_ok()
    );
    assert!(
        db.conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_tracks_genre'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .is_ok()
    );
    assert!(db.column_exists("podcasts", "author").unwrap());
    assert!(db.column_exists("tracks", "bit_depth").unwrap());
    assert!(db.column_exists("tracks", "release_type").unwrap());
    assert!(db.column_exists("tracks", "suffix").unwrap());
    assert!(db.column_exists("tracks", "added_at").unwrap());
    assert!(db.column_exists("tracks", "favorited_at").unwrap());
    assert!(db.column_exists("cover_cache", "src_mtime_ns").unwrap());
    assert_eq!(
        db.conn
            .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
            .unwrap(),
        LATEST_SCHEMA_VERSION
    );
    assert!(
        db.conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='play_history'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .is_ok()
    );
}

#[test]
fn history_migration_upgrades_a_v7_database_without_data_loss() {
    let mut conn = Connection::open_in_memory().unwrap();
    LibraryDb::configure_connection(&mut conn).unwrap();
    conn.execute_batch(SCHEMA_BASE).unwrap();
    let db = bare(conn);
    db.run_migration().unwrap();
    // Rewind to a pre-history (v7) database that already holds a track.
    db.conn
        .execute_batch("DROP TABLE play_history; PRAGMA user_version=7;")
        .unwrap();
    let track_id = insert_local(&db, Path::new("/tmp/aulos-v7.mp3"));

    db.run_migration().unwrap();
    db.run_migration().unwrap();

    assert_eq!(
        db.conn
            .query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))
            .unwrap(),
        LATEST_SCHEMA_VERSION
    );
    assert_eq!(db.track_count(None), 1);
    db.record_play(track_id, 1_700_000_000).unwrap();
    assert_eq!(db.play_count(track_id).unwrap(), 1);
}

fn playlist_titles(db: &LibraryDb, id: &str) -> Vec<String> {
    db.get_playlist(id)
        .unwrap()
        .tracks
        .into_iter()
        .map(|t| t.path.to_string_lossy().into_owned())
        .collect()
}

fn playlist_of(db: &LibraryDb, names: &[&str]) -> String {
    let ids: Vec<String> = names
        .iter()
        .map(|n| insert_local(db, Path::new(&format!("/tmp/{n}.mp3"))).to_string())
        .collect();
    let playlist = db.create_playlist("p").unwrap();
    db.add_to_playlist(&playlist.id, &ids).unwrap();
    playlist.id
}

#[test]
fn playlist_track_removal_keeps_order_and_positions_dense() {
    let db = LibraryDb::open_memory().unwrap();
    let id = playlist_of(&db, &["a", "b", "c"]);
    db.remove_playlist_track(&id, 1).unwrap();
    assert_eq!(playlist_titles(&db, &id), ["/tmp/a.mp3", "/tmp/c.mp3"]);
    let positions: Vec<i64> = db
        .conn
        .prepare("SELECT position FROM playlist_tracks ORDER BY position")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(positions, [0, 1]);
    assert!(db.remove_playlist_track(&id, 5).is_err());
}

#[test]
fn playlist_track_removal_targets_one_duplicate() {
    let db = LibraryDb::open_memory().unwrap();
    let id = playlist_of(&db, &["a", "b"]);
    let first: i64 = db
        .conn
        .query_row("SELECT track_id FROM playlist_tracks LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    db.add_to_playlist(&id, &[first.to_string()]).unwrap();
    db.remove_playlist_track(&id, 2).unwrap();
    assert_eq!(playlist_titles(&db, &id), ["/tmp/a.mp3", "/tmp/b.mp3"]);
}

#[test]
fn playlist_track_move_reorders_in_both_directions() {
    let db = LibraryDb::open_memory().unwrap();
    let id = playlist_of(&db, &["a", "b", "c", "d"]);
    db.move_playlist_track(&id, 0, 2).unwrap();
    assert_eq!(
        playlist_titles(&db, &id),
        ["/tmp/b.mp3", "/tmp/c.mp3", "/tmp/a.mp3", "/tmp/d.mp3"]
    );
    db.move_playlist_track(&id, 3, 0).unwrap();
    assert_eq!(
        playlist_titles(&db, &id),
        ["/tmp/d.mp3", "/tmp/b.mp3", "/tmp/c.mp3", "/tmp/a.mp3"]
    );
    assert!(db.move_playlist_track(&id, 0, 4).is_err());
}

fn cached(path: &str, mtime_ns: i64) -> CachedThumb {
    CachedThumb {
        thumb: Some(CoverThumb {
            width: 2,
            height: 3,
            encoded: vec![1, 2, 3].into(),
            fingerprint: u64::MAX - 5,
        }),
        stamp: ThumbStamp {
            path: path.into(),
            mtime_ns,
            size: 77,
            max_dim: 256,
        },
    }
}

#[test]
fn persisted_thumbs_round_trip_and_albums_that_left_are_dropped() {
    let db = LibraryDb::open_memory().unwrap();
    // A full-size cover cached by older code has no stamp: ignored.
    db.cache_cover("legacy", b"full-size").unwrap();
    db.store_thumbs(
        &[
            ("a".into(), cached("/m/a.flac", -4)),
            ("b".into(), cached("/m/b.flac", 9)),
        ],
        &HashSet::from(["a".to_string(), "b".to_string(), "legacy".to_string()]),
    )
    .unwrap();
    let loaded = db.cached_thumbs().unwrap();
    assert_eq!(loaded.len(), 2);
    let a = &loaded["a"];
    let thumb = a.thumb.as_ref().unwrap();
    assert_eq!(thumb.fingerprint, u64::MAX - 5);
    assert_eq!((thumb.width, thumb.height), (2, 3));
    assert_eq!(thumb.encoded.as_ref(), [1, 2, 3]);
    assert_eq!(a.stamp, cached("/m/a.flac", -4).stamp);

    // `b` left the library; `a` is refreshed.
    db.store_thumbs(
        &[("a".into(), cached("/m/a2.flac", 1))],
        &HashSet::from(["a".to_string()]),
    )
    .unwrap();
    let loaded = db.cached_thumbs().unwrap();
    assert_eq!(loaded.keys().collect::<Vec<_>>(), ["a"]);
    assert_eq!(loaded["a"].stamp.path, "/m/a2.flac");
    // The legacy row has no stamp, so it is not touched.
    assert!(db.get_cached_cover("legacy").is_some());

    db.remove_cached_cover("a").unwrap();
    assert!(db.cached_thumbs().unwrap().is_empty());
}

#[test]
fn persisted_coverless_albums_round_trip() {
    let db = LibraryDb::open_memory().unwrap();
    let mut none = cached("/m/x.flac", 5);
    none.thumb = None;
    db.store_thumbs(&[("x".into(), none)], &HashSet::from(["x".to_string()]))
        .unwrap();
    let loaded = db.cached_thumbs().unwrap();
    assert!(loaded["x"].thumb.is_none());
    assert_eq!(loaded["x"].stamp.mtime_ns, 5);
}

#[test]
fn migrations_remove_legacy_playlist_orphans() {
    let db = LibraryDb::open_memory().unwrap();
    db.conn
        .execute_batch(
            "PRAGMA foreign_keys=OFF;
             INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 1, 0);
             PRAGMA foreign_keys=ON;",
        )
        .unwrap();

    db.run_migration().unwrap();
    assert_eq!(
        db.conn
            .query_row("SELECT COUNT(*) FROM playlist_tracks", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn failed_batched_marking_rolls_back_every_chunk() {
    let db = LibraryDb::open_memory().unwrap();
    db.conn
        .execute(
            "INSERT INTO tracks (path, provider, provider_track_id)
             WITH RECURSIVE n(value) AS (
                 VALUES(1) UNION ALL SELECT value + 1 FROM n WHERE value < 1000
             )
             SELECT '/m/' || value, 'local', '/m/' || value FROM n",
            [],
        )
        .unwrap();
    db.conn
        .execute_batch(
            "CREATE TRIGGER fail_last_mark BEFORE UPDATE OF missing_since ON tracks
             WHEN OLD.id = 1000
             BEGIN SELECT RAISE(ABORT, 'forced marking failure'); END;",
        )
        .unwrap();

    let ids: Vec<i64> = (1..=1000).collect();
    assert!(db.mark_missing(&ids).is_err());
    assert_eq!(db.track_count(Some("local")), 1000);
}

#[test]
fn search_tracks_ignores_case_accents_and_punctuation_and_never_wildcards() {
    let db = LibraryDb::open_memory().unwrap();
    for (path, title, artist) in [
        ("/m/1.flac", "Café del Mar", "Energy 52"),
        ("/m/2.flac", "Halo", "Beyoncé"),
        ("/m/3.flac", "Back in Black", "AC/DC"),
        ("/m/4.flac", "100% pure", "Someone"),
    ] {
        let mut track = remote_track("local", path, false, None);
        track.title = title.to_string();
        track.artist = artist.to_string();
        db.upsert_track(&track, 0).unwrap();
    }
    let titles = |query: &str| -> Vec<String> {
        db.search_tracks(query, None)
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect()
    };
    assert_eq!(titles("CAFE"), ["Café del Mar"]);
    assert_eq!(titles("beyonce halo"), ["Halo"]);
    assert_eq!(titles("ac dc"), ["Back in Black"]);
    assert_eq!(titles("energy-52"), ["Café del Mar"]);
    // Wildcard characters are not text to match: nothing is left to search.
    assert!(titles("%").is_empty());
    assert!(titles("_").is_empty());
    assert_eq!(titles("100 pure"), ["100% pure"]);
}

#[test]
fn a_renamed_folder_keeps_its_track_ids() {
    let db = LibraryDb::open_memory().unwrap();
    let a = insert_local(&db, Path::new("/m/old/x/1.flac"));
    let b = insert_local(&db, Path::new("/m/old/2.flac"));
    let c = insert_local(&db, Path::new("/m/old/3.flac"));
    for (id, mtime) in [(a, 10), (b, 20), (c, 30)] {
        db.conn
            .execute(
                "UPDATE tracks SET mtime = ?1 WHERE id = ?2",
                params![mtime, id],
            )
            .unwrap();
    }
    let arrived = [
        (PathBuf::from("/m/new/x/1.flac"), 10),
        (PathBuf::from("/m/new/2.flac"), 20),
        // Same relative path as `c` but a different mtime: a new file.
        (PathBuf::from("/m/new/3.flac"), 99),
    ];
    let moved = db
        .relocate_renamed_tracks(
            &[PathBuf::from("/m/old")],
            &[PathBuf::from("/m/new")],
            &arrived,
        )
        .unwrap();
    assert_eq!(moved.len(), 2);
    assert_eq!(
        db.track_by_path("/m/new/x/1.flac").unwrap().map(|t| t.id),
        Some(a)
    );
    assert_eq!(
        db.track_by_path("/m/new/2.flac").unwrap().map(|t| t.id),
        Some(b)
    );
    assert!(db.track_by_path("/m/new/3.flac").unwrap().is_none());
    // The unmatched one is left for the normal delete path.
    assert_eq!(db.mark_missing_under(Path::new("/m/old"), &[]).unwrap(), 1);
}

#[test]
fn renamed_files_keep_their_rows_even_when_swapped() {
    let db = LibraryDb::open_memory().unwrap();
    let a = insert_local(&db, Path::new("/m/a.flac"));
    let b = insert_local(&db, Path::new("/m/b.flac"));
    let gone = insert_local(&db, Path::new("/m/c.flac"));
    let stale = insert_local(&db, Path::new("/m/d.flac"));
    db.mark_missing(&[gone, stale]).unwrap();
    let moved = db
        .move_track_paths(&[
            (PathBuf::from("/m/a.flac"), PathBuf::from("/m/b.flac")),
            (PathBuf::from("/m/b.flac"), PathBuf::from("/m/a.flac")),
            // A missing row is not a file that can be renamed.
            (PathBuf::from("/m/c.flac"), PathBuf::from("/m/e.flac")),
            (PathBuf::from("/m/nope.flac"), PathBuf::from("/m/f.flac")),
        ])
        .unwrap();
    assert_eq!(moved, 2);
    assert_eq!(
        db.track_by_path("/m/b.flac").unwrap().map(|t| t.id),
        Some(a)
    );
    assert_eq!(
        db.track_by_path("/m/a.flac").unwrap().map(|t| t.id),
        Some(b)
    );
    assert!(db.track_by_path("/m/e.flac").unwrap().is_none());

    // A tombstone on the name a file moves to makes way for it.
    let c = insert_local(&db, Path::new("/m/g.flac"));
    assert_eq!(
        db.move_track_paths(&[(PathBuf::from("/m/g.flac"), PathBuf::from("/m/d.flac"))])
            .unwrap(),
        1
    );
    assert_eq!(
        db.track_by_path("/m/d.flac").unwrap().map(|t| t.id),
        Some(c)
    );
}

#[test]
fn an_ambiguous_folder_rename_is_not_repointed() {
    let db = LibraryDb::open_memory().unwrap();
    let id = insert_local(&db, Path::new("/m/old/1.flac"));
    db.conn
        .execute("UPDATE tracks SET mtime = 10 WHERE id = ?1", params![id])
        .unwrap();
    // Two arrived copies match the one stored track.
    let arrived = [
        (PathBuf::from("/m/n1/1.flac"), 10),
        (PathBuf::from("/m/n2/1.flac"), 10),
    ];
    let moved = db
        .relocate_renamed_tracks(
            &[PathBuf::from("/m/old")],
            &[PathBuf::from("/m/n1"), PathBuf::from("/m/n2")],
            &arrived,
        )
        .unwrap();
    assert!(moved.is_empty());
    assert!(db.track_by_path("/m/old/1.flac").unwrap().is_some());
}

#[test]
fn removing_a_folder_drops_only_the_tracks_beneath_it() {
    let db = LibraryDb::open_memory().unwrap();
    for p in [
        "/m/a_b/1.flac",
        "/m/a_b/sub/2.flac",
        "/m/axb/3.flac",
        "/m/a_b.flac",
    ] {
        insert_local(&db, Path::new(p));
    }
    assert_eq!(db.mark_missing_under(Path::new("/m/a_b"), &[]).unwrap(), 2);
    assert_eq!(db.all_tracks(None).unwrap().len(), 2);
}

#[test]
fn removing_a_folder_is_case_sensitive_and_handles_windows_separators() {
    let db = LibraryDb::open_memory().unwrap();
    for p in [
        "/m/Rock/1.flac",
        "/m/rock/2.flac",
        "C:\\Music\\Rock\\3.flac",
    ] {
        insert_local(&db, Path::new(p));
    }
    assert_eq!(db.mark_missing_under(Path::new("/m/Rock"), &[]).unwrap(), 1);
    assert_eq!(
        db.mark_missing_under(Path::new("C:\\Music\\Rock\\"), &[])
            .unwrap(),
        1
    );
    assert_eq!(db.all_tracks(None).unwrap().len(), 1);
}

#[test]
fn upsert_round_trips_replay_gain() {
    let db = LibraryDb::open_memory().unwrap();
    insert_local(&db, Path::new("/music/rg.flac"));
    let mut track = db.all_tracks(None).unwrap().remove(0);
    track.rg_track_gain = Some(-6.5);
    track.rg_album_gain = Some(-7.25);
    db.upsert_track(&track, 1).unwrap();
    let track = db.all_tracks(None).unwrap().remove(0);
    assert_eq!(
        (track.rg_track_gain, track.rg_album_gain),
        (Some(-6.5), Some(-7.25))
    );
}

#[test]
fn upsert_stores_release_type_and_stamps_added_at_once() {
    let db = LibraryDb::open_memory().unwrap();
    // A row from before added_at existed (0): the file's mtime (Unix
    // milliseconds) stands in, in seconds.
    insert_local(&db, Path::new("/music/old.flac"));
    let mut track = db.all_tracks(None).unwrap().remove(0);
    assert_eq!((track.added_at, track.release_type.as_str()), (0, ""));
    track.release_type = "live".into();
    track.suffix = "flac".into();
    db.upsert_track(&track, 777_000).unwrap();
    let track = db.all_tracks(None).unwrap().remove(0);
    assert_eq!((track.added_at, track.release_type.as_str()), (777, "live"));
    assert_eq!(track.suffix, "flac");

    // Later rescans keep the date and refresh the tag.
    let mut again = track.clone();
    again.release_type = "ep".into();
    db.upsert_track(&again, 999_000).unwrap();
    let track = db.all_tracks(None).unwrap().remove(0);
    assert_eq!((track.added_at, track.release_type.as_str()), (777, "ep"));

    // A new file is stamped with the time it was added.
    let mut fresh = track.clone();
    fresh.path = PathBuf::from("/music/new.flac");
    fresh.source_uri = "/music/new.flac".into();
    fresh.added_at = 0;
    let before = crate::unix_now();
    db.upsert_track(&fresh, 5).unwrap();
    let added = db
        .all_tracks(None)
        .unwrap()
        .into_iter()
        .find(|t| t.path == fresh.path)
        .unwrap()
        .added_at;
    assert!(added >= before, "{added} < {before}");
}

fn remote_track(provider: &str, path: &str, is_favorite: bool, rating: Option<u8>) -> Track {
    Track {
        id: 0,
        path: PathBuf::from(path),
        title: path.to_string(),
        artist: String::new(),
        album_artist: String::new(),
        album: String::new(),
        genre: String::new(),
        track_number: 0,
        disc_number: 0,
        year: 0,
        duration: Duration::ZERO,
        bitrate: 0,
        sample_rate: 0,
        provider_id: Arc::from(provider),
        source_uri: path.to_string(),
        is_favorite,
        rating,
        rg_track_gain: Some(-6.0),
        rg_album_gain: Some(-5.5),
        bit_depth: 0,
        release_type: String::new(),
        suffix: String::new(),
        added_at: 1,
        favorited_at: 0,
    }
}

#[test]
fn upsert_remote_tracks_syncs_favorite_rating_and_gain_from_the_provider() {
    let db = LibraryDb::open_memory().unwrap();
    db.upsert_remote_tracks(&[remote_track("nav", "song-1", false, None)])
        .unwrap();
    // The server toggled the favorite and rated the track since the
    // last sync: unlike `upsert_track` (local scanner, which must
    // preserve app-only annotations across a retag), a later sync
    // overwrites them, because the provider is their source of truth.
    let mut synced = remote_track("nav", "song-1", true, Some(4));
    synced.suffix = "m4a".into();
    db.upsert_remote_tracks(&[synced]).unwrap();
    let track = db.all_tracks(Some("nav")).unwrap().remove(0);
    assert_eq!(track.suffix, "m4a");
    assert!(track.is_favorite);
    assert_eq!(track.rating, Some(4));
    assert_eq!(track.rg_track_gain, Some(-6.0));
}

#[test]
fn prune_provider_tracks_only_drops_that_providers_missing_rows() {
    let db = LibraryDb::open_memory().unwrap();
    insert_local(&db, Path::new("/music/local.flac"));
    db.upsert_remote_tracks(&[
        remote_track("nav", "song-1", false, None),
        remote_track("nav", "song-2", false, None),
    ])
    .unwrap();

    // "song-2" left the server; "song-1" is still there.
    let keep = HashSet::from(["song-1".to_string()]);
    let removed = db.prune_provider_tracks("nav", &keep).unwrap();
    assert_eq!(removed, 1);

    let remaining: Vec<String> = db
        .all_tracks(Some("nav"))
        .unwrap()
        .into_iter()
        .map(|t| t.path.to_string_lossy().into_owned())
        .collect();
    assert_eq!(remaining, ["song-1"]);
    // The local provider's own track is untouched.
    assert_eq!(db.all_tracks(Some("local")).unwrap().len(), 1);
}

#[test]
fn create_playlist_with_tracks_leaves_nothing_behind_on_failure() {
    let db = LibraryDb::open_memory().unwrap();
    let a = insert_local(&db, Path::new("/music/a.flac"));
    let b = insert_local(&db, Path::new("/music/b.flac"));

    let id = db.create_playlist_with_tracks("ok", &[b, a]).unwrap();
    assert_eq!(
        playlist_titles(&db, &id),
        ["/music/b.flac", "/music/a.flac"]
    );

    // A track id that does not exist violates the foreign key.
    assert!(db.create_playlist_with_tracks("bad", &[a, 9999]).is_err());
    assert_eq!(db.list_playlists().unwrap().len(), 1);
}

#[test]
fn two_providers_can_hold_the_same_remote_path() {
    let db = LibraryDb::open_memory().unwrap();
    // Subsonic-style numeric ids: both servers have a song "1234".
    db.upsert_remote_tracks(&[remote_track("srv-a", "1234", false, None)])
        .unwrap();
    db.upsert_remote_tracks(&[remote_track("srv-b", "1234", true, Some(5))])
        .unwrap();
    let a = db.all_tracks(Some("srv-a")).unwrap();
    let b = db.all_tracks(Some("srv-b")).unwrap();
    assert_eq!((a.len(), b.len()), (1, 1));
    assert!(!a[0].is_favorite && b[0].is_favorite);
    assert_ne!(a[0].id, b[0].id);

    // Pruning one provider leaves the other's identically named track.
    db.prune_provider_tracks("srv-a", &HashSet::new()).unwrap();
    assert!(db.all_tracks(Some("srv-a")).unwrap().is_empty());
    assert_eq!(db.all_tracks(Some("srv-b")).unwrap().len(), 1);
}

#[test]
fn tracks_by_paths_is_provider_scoped_and_skips_missing_rows() {
    let db = LibraryDb::open_memory().unwrap();
    let local = remote_track("local", "/music/1.flac", true, None);
    db.upsert_track(&local, 1).unwrap();
    let mut a = remote_track("srv-a", "1234", false, None);
    a.title = "A".into();
    let mut gone = remote_track("srv-a", "gone", false, None);
    gone.title = "Gone".into();
    let mut b = remote_track("srv-b", "1234", true, Some(5));
    b.title = "B".into();
    db.upsert_remote_tracks(&[a, gone]).unwrap();
    db.upsert_remote_tracks(&[b]).unwrap();
    db.conn
        .execute(
            "UPDATE tracks SET missing_since = 1 WHERE provider = 'srv-a' AND path = 'gone'",
            [],
        )
        .unwrap();

    let paths = vec!["1234".to_string(), "gone".to_string(), "absent".to_string()];
    let a = db.tracks_by_paths("srv-a", &paths).unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(
        (a[0].provider_id.as_ref(), a[0].path.as_os_str()),
        ("srv-a", "1234".as_ref())
    );
    assert_eq!(a[0].title, "A");
    let b = db.tracks_by_paths("srv-b", &paths).unwrap();
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].title, "B");
    assert_eq!(b[0].rating, Some(5));
    let local = db
        .tracks_by_paths("local", &["/music/1.flac".to_string()])
        .unwrap();
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].path, PathBuf::from("/music/1.flac"));
}

#[test]
fn migration_v18_rebuild_keeps_rows_ids_and_references() {
    let db = LibraryDb::open_memory().unwrap();
    let first = insert_local(&db, Path::new("/music/a.flac"));
    let second = insert_local(&db, Path::new("/music/b.flac"));
    db.conn
        .execute_batch(&format!(
            "UPDATE tracks SET title = 'A', is_favorite = 1, rating = 4, suffix = 'flac'
               WHERE id = {first};
             INSERT INTO playlists (name) VALUES ('p');
             INSERT INTO playlist_tracks (playlist_id, track_id, position)
               VALUES (1, {first}, 0), (1, {second}, 1);
             INSERT INTO play_history (track_id, played_at) VALUES ({first}, 5);
             DELETE FROM tracks WHERE id = {second};
             PRAGMA user_version=17;"
        ))
        .unwrap();
    db.set_sync_marker("srv-a", Some(42)).unwrap();

    db.run_migration().unwrap();

    let (title, favorite, rating, suffix): (String, bool, Option<u8>, String) = db
        .conn
        .query_row(
            "SELECT title, is_favorite, rating, suffix FROM tracks WHERE id = ?1",
            [first],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (title.as_str(), favorite, rating, suffix.as_str()),
        ("A", true, Some(4), "flac")
    );
    let count = |table: &str| -> i64 {
        db.conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    // The rebuild did not cascade into the referencing tables: only the
    // row of the track deleted before it is gone.
    assert_eq!(count("playlist_tracks"), 1);
    assert_eq!(count("play_history"), 1);
    // The id counter survives, so a deleted track's id is not reused.
    let third = insert_local(&db, Path::new("/music/c.flac"));
    assert!(third > second, "{third} <= {second}");
    assert_eq!(db.sync_marker("srv-a"), None, "remotes resync in full");
    let foreign_keys: i64 = db
        .conn
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .unwrap();
    assert_eq!(foreign_keys, 1);
}

#[test]
fn migration_v18_lifts_the_global_unique_path_of_an_old_database() {
    let mut conn = Connection::open_in_memory().unwrap();
    LibraryDb::configure_connection(&mut conn).unwrap();
    conn.execute_batch(SCHEMA_BASE).unwrap();
    conn.execute(
        "INSERT INTO tracks (path, title) VALUES ('1234', 'old')",
        [],
    )
    .unwrap();
    let db = bare(conn);

    db.run_migration().unwrap();

    db.upsert_remote_tracks(&[remote_track("srv-a", "1234", false, None)])
        .unwrap();
    db.upsert_remote_tracks(&[remote_track("srv-b", "1234", false, None)])
        .unwrap();
    assert_eq!(db.track_count(None), 3);
    assert_eq!(db.all_tracks(Some("local")).unwrap()[0].title, "old");
}

#[test]
fn remote_cover_cache_is_scoped_per_provider_and_prunes_by_key() {
    let db = LibraryDb::open_memory().unwrap();
    let thumb = |fp: u64| CoverThumb {
        width: 1,
        height: 1,
        encoded: vec![0, 0, 0, 255].into(),
        fingerprint: fp,
    };
    db.upsert_remote_thumbs(
        "nav",
        &[("a".to_string(), thumb(1)), ("b".to_string(), thumb(2))],
    )
    .unwrap();
    // A different provider can use the same album key without clashing.
    db.upsert_remote_thumbs("other", &[("a".to_string(), thumb(9))])
        .unwrap();

    let nav = db.cached_remote_thumbs("nav").unwrap();
    assert_eq!(nav.len(), 2);
    assert_eq!(nav["a"].fingerprint, 1);
    assert_eq!(
        db.cached_remote_thumbs("other").unwrap()["a"].fingerprint,
        9
    );

    // "b" left nav's library; "other"'s row is a different provider and
    // must survive pruning nav with an empty keep set.
    db.prune_remote_thumbs("nav", &HashSet::from(["a".to_string()]))
        .unwrap();
    let nav = db.cached_remote_thumbs("nav").unwrap();
    assert_eq!(nav.len(), 1);
    assert!(nav.contains_key("a"));
    assert_eq!(db.cached_remote_thumbs("other").unwrap().len(), 1);
}

#[test]
fn toggling_a_favourite_stamps_and_clears_favorited_at() {
    let db = LibraryDb::open_memory().unwrap();
    let id = insert_local(&db, Path::new("/music/fav.flac"));
    let before = crate::unix_now();
    assert!(db.toggle_favorite(id).unwrap());
    let track = db.all_tracks(None).unwrap().remove(0);
    assert!(track.is_favorite && track.favorited_at >= before);
    assert!(!db.toggle_favorite(id).unwrap());
    let track = db.all_tracks(None).unwrap().remove(0);
    assert!(!track.is_favorite);
    assert_eq!(track.favorited_at, 0);
}

#[test]
fn remove_cached_cover_drops_only_that_album() {
    let db = LibraryDb::open_memory().unwrap();
    db.cache_cover("a|x", b"one").unwrap();
    db.cache_cover("b|y", b"two").unwrap();
    db.remove_cached_cover("a|x").unwrap();
    assert_eq!(db.get_cached_cover("a|x"), None);
    assert_eq!(db.get_cached_cover("b|y").as_deref(), Some(&b"two"[..]));
    // Removing a key that is not cached is not an error.
    db.remove_cached_cover("zzz").unwrap();
}

#[test]
fn open_runs_schema_once_per_path_and_reinitialises_missing_files() {
    let root = temp_root("open-once");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("lib.db");
    assert!(!schema_is_ready(&path));

    let db = LibraryDb::open(&path).unwrap();
    assert!(schema_is_ready(&path));
    // Drop a table: a second open must NOT re-run the schema script.
    db.conn.execute_batch("DROP TABLE cover_cache;").unwrap();
    drop(db);
    let db = LibraryDb::open(&path).unwrap();
    let has_cover_cache: i64 = db
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'cover_cache'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(has_cover_cache, 0, "schema must be skipped on reopen");
    drop(db);

    // File removed: the next open initialises it from scratch.
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    let db = LibraryDb::open(&path).unwrap();
    let tracks: i64 = db
        .conn
        .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tracks, 0);
    drop(db);
    std::fs::remove_dir_all(&root).ok();
}

fn local_track(path: &str, title: &str) -> Track {
    let mut t = remote_track("local", path, false, None);
    t.title = title.into();
    t.artist = "Artist".into();
    t.album = "Album".into();
    t.duration = Duration::from_secs(200);
    t
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_damaged_database_is_set_aside_and_a_new_one_started() {
    let root = temp_root("recover");
    let path = root.join("library.db");
    fs::write(&path, b"this is not a sqlite database at all, just text").unwrap();

    let (db, recovered) = LibraryDb::open_or_recover(&path).unwrap();
    let recovered = recovered.expect("the damaged file is reported");
    assert!(recovered.kept_as.exists(), "the damaged file is kept");
    assert_eq!(db.track_count(None), 0);
    // A sound file is opened as it is.
    drop(db);
    let (_, none) = LibraryDb::open_or_recover(&path).unwrap();
    assert!(none.is_none());
    fs::remove_dir_all(root).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_database_of_a_newer_version_is_never_moved() {
    let root = temp_root("newer");
    let path = root.join("library.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", LATEST_SCHEMA_VERSION + 1)
            .unwrap();
    }
    assert!(LibraryDb::open_or_recover(&path).is_err());
    assert!(path.exists(), "the newer file stays where it is");
    LibraryDb::forget(&path);
    fs::remove_dir_all(root).ok();
}

#[test]
fn user_data_survives_an_export_and_an_import_into_a_rescanned_library() {
    let source = LibraryDb::open_memory().unwrap();
    source
        .upsert_track(&local_track("/m/a.flac", "A"), 1)
        .unwrap();
    source
        .upsert_track(&local_track("/m/b.flac", "B"), 1)
        .unwrap();
    let a = source.all_tracks(Some("local")).unwrap()[0].id;
    source.toggle_favorite(a).unwrap();
    source.set_rating(a, 4).unwrap();
    let list = source.create_playlist("Road").unwrap();
    let _ = list;
    let json = source.export_user_data().unwrap().to_json().unwrap();

    // The same music, found again under other ids and another folder.
    let fresh = LibraryDb::open_memory().unwrap();
    fresh
        .upsert_track(&local_track("/n/b.flac", "B"), 1)
        .unwrap();
    fresh
        .upsert_track(&local_track("/n/a.flac", "A"), 1)
        .unwrap();
    let summary = fresh
        .import_user_data(&UserData::from_json(&json).unwrap())
        .unwrap();
    assert_eq!(summary.favourites_added, 1);
    assert_eq!(summary.ratings_set, 1);
    let tracks = fresh.all_tracks(Some("local")).unwrap();
    let a = tracks.iter().find(|t| t.title == "A").unwrap();
    assert!(a.is_favorite);
    assert_eq!(a.rating, Some(4));
    assert!(
        tracks
            .iter()
            .filter(|t| t.title != "A")
            .all(|t| !t.is_favorite)
    );
    assert_eq!(fresh.list_playlists().unwrap().len(), 1);
    // Importing twice changes nothing more.
    let again = fresh
        .import_user_data(&UserData::from_json(&json).unwrap())
        .unwrap();
    assert_eq!(again.favourites_added, 0);
    assert_eq!(fresh.list_playlists().unwrap().len(), 1);
}

#[test]
fn a_library_of_twenty_thousand_tracks_lists_quickly() {
    let db = LibraryDb::open_memory().unwrap();
    db.begin_batch().unwrap();
    for i in 0..20_000 {
        let mut t = local_track(&format!("/m/{i}.flac"), &format!("Song {i}"));
        t.artist = format!("Artist {}", (i / 12) % 500);
        t.album_artist = t.artist.clone();
        t.album = format!("Album {}", i / 12);
        db.upsert_track(&t, 1).unwrap();
    }
    db.commit_batch().unwrap();
    let started = std::time::Instant::now();
    let albums = db.all_albums(Some("local")).unwrap();
    let artists = db.all_artists(Some("local")).unwrap();
    assert_eq!(albums.len(), 20_000 / 12 + 1);
    assert_eq!(artists.len(), 500);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "grouping 20k tracks took {:?}",
        started.elapsed()
    );
}

#[test]
fn migration_v19_backfills_the_album_identity_and_adds_the_new_tables() {
    let db = LibraryDb::open_memory().unwrap();
    let first = insert_local(&db, Path::new("/music/a.flac"));
    let second = insert_local(&db, Path::new("/music/b.flac"));
    db.conn
        .execute_batch(&format!(
            "UPDATE tracks SET album = 'LP', album_artist = 'Band', artist = 'Band'
               WHERE id IN ({first}, {second});
             DROP INDEX idx_tracks_browse;
             DROP INDEX idx_tracks_provider_album;
             DROP INDEX idx_tracks_recent;
             DROP INDEX idx_tracks_favorites;
             DROP INDEX idx_tracks_missing;
             DROP INDEX idx_tracks_fingerprint;
             DROP TABLE probe_failures;
             ALTER TABLE tracks DROP COLUMN missing_since;
             ALTER TABLE tracks DROP COLUMN size;
             ALTER TABLE tracks DROP COLUMN group_artist;
             PRAGMA user_version=18;"
        ))
        .unwrap();
    assert!(!db.column_exists("tracks", "group_artist").unwrap());

    db.run_migration().unwrap();

    for column in ["missing_since", "size", "group_artist"] {
        assert!(db.column_exists("tracks", column).unwrap(), "{column}");
    }
    let rows: Vec<(String, i64, i64)> = db
        .conn
        .prepare("SELECT group_artist, size, missing_since FROM tracks ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, vec![("Band".into(), 0, 0), ("Band".into(), 0, 0)]);
    let objects: i64 = db
        .conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN
               ('probe_failures', 'idx_tracks_browse', 'idx_tracks_recent', 'idx_tracks_favorites',
                'idx_tracks_missing', 'idx_tracks_fingerprint')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(objects, 6);
}

#[test]
fn a_migration_of_a_file_database_leaves_a_snapshot_of_the_old_one() {
    let root = temp_root("snapshot");
    let path = root.join("library.db");
    {
        let db = LibraryDb::open(&path).unwrap();
        db.upsert_track(&local_track("/m/a.flac", "A"), 1).unwrap();
        db.conn
            .execute_batch(
                "DROP INDEX idx_tracks_browse;
                 DROP INDEX idx_tracks_provider_album;
                 DROP INDEX idx_tracks_recent;
             DROP INDEX idx_tracks_favorites;
                 DROP INDEX idx_tracks_missing;
                 DROP INDEX idx_tracks_fingerprint;
                 DROP TABLE probe_failures;
                 ALTER TABLE tracks DROP COLUMN missing_since;
                 ALTER TABLE tracks DROP COLUMN size;
                 ALTER TABLE tracks DROP COLUMN group_artist;
                 PRAGMA user_version=18;",
            )
            .unwrap();
    }
    LibraryDb::forget(&path);

    let db = LibraryDb::open(&path).unwrap();
    assert_eq!(db.track_count(None), 1);
    let snapshots: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains("pre-v19"))
        .collect();
    assert_eq!(snapshots.len(), 1, "one snapshot taken before v19");
    drop(db);
    LibraryDb::forget(&path);
    fs::remove_dir_all(root).ok();
}

#[test]
fn a_moved_file_takes_over_the_row_of_the_missing_one() {
    let db = LibraryDb::open_memory().unwrap();
    let stamp = FileStamp {
        mtime: 5,
        size: 1000,
    };
    let old = local_track("/m/old/a.flac", "A");
    let Upserted::Inserted(id) = db.upsert_scanned(&old, stamp).unwrap() else {
        panic!("a new file is inserted");
    };
    db.toggle_favorite(id).unwrap();
    db.set_rating(id, 5).unwrap();
    db.mark_missing_path("/m/old/a.flac").unwrap();

    let moved = local_track("/m/new/a.flac", "A");
    assert_eq!(
        db.upsert_scanned(&moved, stamp).unwrap(),
        Upserted::Relocated(id)
    );
    let tracks = db.all_tracks(Some("local")).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, id);
    assert_eq!(tracks[0].path, Path::new("/m/new/a.flac"));
    assert!(tracks[0].is_favorite);
    assert_eq!(tracks[0].rating, Some(5));

    // A different recording does not claim the history of a missing one.
    db.mark_missing_path("/m/new/a.flac").unwrap();
    let other = local_track("/m/other/b.flac", "B");
    assert!(matches!(
        db.upsert_scanned(&other, stamp).unwrap(),
        Upserted::Inserted(_)
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_database_file_backup_imports_like_an_export() {
    let root = temp_root("db-import");
    let source = LibraryDb::open_memory().unwrap();
    source
        .upsert_track(&local_track("/m/a.flac", "A"), 1)
        .unwrap();
    let a = source.all_tracks(Some("local")).unwrap()[0].id;
    source.toggle_favorite(a).unwrap();
    source.set_rating(a, 3).unwrap();
    source.create_playlist("Road").unwrap();
    let backup = root.join("backup.db");
    source.backup_to(&backup).unwrap();

    let fresh = LibraryDb::open_memory().unwrap();
    fresh
        .upsert_track(&local_track("/m/a.flac", "A"), 1)
        .unwrap();
    let summary = fresh.import_user_data_from(&backup).unwrap();
    let _ = summary;
    let track = &fresh.all_tracks(Some("local")).unwrap()[0];
    assert!(track.is_favorite);
    assert_eq!(track.rating, Some(3));
    assert_eq!(fresh.list_playlists().unwrap().len(), 1);
    fs::remove_dir_all(root).ok();
}

/// The query plan of `sql`, one line per step.
fn query_plan(db: &LibraryDb, sql: &str) -> Vec<String> {
    let mut stmt = db
        .conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let last = stmt.column_count() - 1;
    let args: Vec<rusqlite::types::Value> = (0..stmt.parameter_count())
        .map(|i| {
            if i == 0 {
                "local".to_string().into()
            } else {
                5i64.into()
            }
        })
        .collect();
    stmt.query_map(rusqlite::params_from_iter(args), |row| {
        row.get::<_, String>(last)
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

#[test]
fn the_library_queries_use_an_index_instead_of_scanning_the_table() {
    let db = LibraryDb::open_memory().unwrap();
    for i in 0..200 {
        db.upsert_track(&local_track(&format!("/m/{i}.flac"), "A"), 1)
            .unwrap();
    }
    db.conn.execute_batch("ANALYZE").unwrap();
    // The WHERE parts of the browse load, the favourites list and Home's
    // favourites shelf/count, the Home album shelves, "resume" and the path
    // lookups of the scanner (kept in step with the queries by hand).
    for sql in [
        "SELECT id FROM tracks WHERE missing_since = 0 AND provider = ?1
           ORDER BY group_artist, album, disc_number, track_number",
        "SELECT id FROM tracks WHERE is_favorite = 1 AND missing_since = 0 AND provider = ?1
           ORDER BY title",
        "SELECT id FROM tracks WHERE provider = ?1 AND is_favorite = 1 AND missing_since = 0
           AND favorited_at >= ?2 ORDER BY favorited_at DESC, title COLLATE NOCASE LIMIT ?3",
        "SELECT COUNT(*) FROM tracks
           WHERE provider = ?1 AND is_favorite = 1 AND missing_since = 0",
        "SELECT t.group_artist, t.album, MAX(t.year), 0, MAX(t.added_at) FROM tracks t
           WHERE t.provider = ?1 AND t.missing_since = 0 AND t.album != ''
           GROUP BY t.group_artist, t.album
           ORDER BY MAX(t.added_at) DESC, t.group_artist, t.album LIMIT ?2",
        "SELECT t.group_artist, t.album, MAX(t.year), COUNT(h.id), MAX(h.played_at)
           FROM play_history h JOIN tracks t ON t.id = h.track_id
           WHERE t.provider = ?1 AND t.missing_since = 0 AND t.album != ''
           GROUP BY t.group_artist, t.album
           ORDER BY MAX(h.played_at) DESC, MAX(h.id) DESC LIMIT ?2",
        "SELECT t.id, t.group_artist, t.album FROM play_history h JOIN tracks t ON t.id = h.track_id
           WHERE t.provider = ?1 AND t.missing_since = 0 AND t.album != ''
           ORDER BY h.played_at DESC, h.id DESC LIMIT 1",
        "SELECT id FROM tracks WHERE provider = ?1 AND missing_since = 0
           AND group_artist = ?2 AND album = ?3 ORDER BY disc_number, track_number, id",
        "SELECT id FROM tracks WHERE provider = ?1 AND path = ?2",
    ] {
        let plan = query_plan(&db, sql);
        assert!(
            plan.iter()
                .all(|step| !step.starts_with("SCAN") || step.contains("INDEX")),
            "{sql}\n{plan:#?}"
        );
    }
}

#[test]
fn two_rips_of_an_album_load_as_two_editions() {
    let db = LibraryDb::open_memory().unwrap();
    for (dir, title) in [
        ("/m/Abbey Road (1987)", "Come Together"),
        ("/m/Abbey Road (2019)", "Come Together"),
        ("/m/Abbey Road (1987)", "Something"),
        ("/m/Abbey Road (2019)", "Something"),
    ] {
        let mut t = local_track(&format!("{dir}/{title}.flac"), title);
        t.track_number = if title == "Something" { 2 } else { 1 };
        db.upsert_track(&t, 1).unwrap();
    }
    // A single-folder album is untouched.
    let mut other = local_track("/m/Other/Song.flac", "Song");
    other.album = "Other".into();
    db.upsert_track(&other, 1).unwrap();

    let albums = db.all_albums(Some("local")).unwrap();
    let editions: Vec<(&str, usize)> = albums
        .iter()
        .map(|a| (a.edition.as_str(), a.tracks.len()))
        .collect();
    assert_eq!(albums.len(), 3);
    assert!(editions.contains(&("Abbey Road (1987)", 2)));
    assert!(editions.contains(&("Abbey Road (2019)", 2)));
    assert!(editions.contains(&("", 1)));
}
