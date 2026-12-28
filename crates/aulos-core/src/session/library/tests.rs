use super::super::test_support::{test_session, track};
use super::*;
use crate::library::Playlist;
use bytes::Bytes;

fn album(name: &str, artist: &str, first_track_id: i64) -> Arc<Album> {
    let mut t = track(first_track_id);
    t.title = format!("{name} song");
    t.album = name.into();
    t.artist = artist.into();
    Arc::new(Album::new(name.into(), artist.into(), 2000, vec![t], None))
}

fn thumb(fingerprint: u64) -> CoverThumb {
    CoverThumb {
        width: 1,
        height: 1,
        encoded: Bytes::from_static(&[0, 0, 0, 255]),
        fingerprint,
    }
}

fn covers(items: &[(&str, u64)]) -> CoverSet {
    items
        .iter()
        .map(|(k, f)| ((*k).to_string(), thumb(*f)))
        .collect()
}

fn loaded(session: &mut Session, albums: Vec<Arc<Album>>, covers: CoverSet) -> LibraryApplied {
    let generation = session.library.begin_reload_generation();
    let tracks = albums.iter().flat_map(|a| a.tracks.clone()).collect();
    session.apply_library_event(LibraryEvent::Loaded {
        generation,
        provider_id: session.providers.registry.active_id().to_string(),
        tracks,
        albums,
        covers,
    })
}

fn visible_names(session: &Session) -> Vec<&str> {
    session
        .library
        .visible_albums()
        .iter()
        .map(|a| a.name.as_str())
        .collect()
}

#[test]
fn sync_is_skipped_only_for_a_cache_at_the_servers_marker() {
    assert!(can_skip_sync(true, Some(5), Some(5)));
    assert!(!can_skip_sync(true, Some(5), Some(6)));
    assert!(!can_skip_sync(true, None, Some(5)));
    assert!(!can_skip_sync(true, Some(5), None));
    assert!(!can_skip_sync(true, None, None));
    assert!(!can_skip_sync(false, Some(5), Some(5)));
}

#[test]
fn search_waits_for_the_debounce_and_the_latest_change_wins() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![
            album("Abbey Road", "Beatles", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

    let first = session.set_search_query("thr".into());
    assert!(!first.is_none());
    let second = session.set_search_query("abbey".into());
    assert!(!second.is_none());
    // Nothing is filtered before a debounce lands.
    assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

    // The superseded debounce (generation 1) is ignored…
    session.apply_library_event(LibraryEvent::SearchDebounced(1));
    assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);
    // …the latest one (2) refreshes.
    session.apply_library_event(LibraryEvent::SearchDebounced(2));
    assert_eq!(visible_names(&session), ["Abbey Road"]);
    assert_eq!(session.library.search_query(), "abbey");
}

/// The covers a local load ends up with: the first paint (`Loaded`), then
/// every correction that follows.
/// The first event of a load, which is all a failed one has.
async fn first_event(stream: impl futures::Stream<Item = LibraryEvent>) -> LibraryEvent {
    use futures::StreamExt;
    Box::pin(stream)
        .next()
        .await
        .expect("a load sends an event")
}

async fn final_covers(provider: Arc<dyn MusicProvider>) -> CoverSet {
    use futures::StreamExt;
    let mut events = Box::pin(load_local(provider, 1, "local".into()));
    let mut covers = CoverSet::new();
    while let Some(event) = events.next().await {
        match event {
            LibraryEvent::Loaded { covers: shown, .. } => covers = shown,
            LibraryEvent::CoversResolved { found, none, .. } => {
                covers.extend(found);
                for key in none {
                    covers.remove(&key);
                }
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    covers
}

#[test]
fn local_load_reuses_persisted_thumbnails_until_the_file_changes() {
    use crate::provider::local::LocalProvider;
    let dir = super::super::test_support::scratch_dir("cover-cache");
    let audio = dir.join("a.mp3");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tagio/plain.mp3"
        ),
        &audio,
    )
    .unwrap();
    let png = |shade: u8| {
        let mut out = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut out),
            &[shade; 8 * 8 * 3],
            8,
            8,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
        out
    };
    std::fs::write(dir.join("cover.png"), png(10)).unwrap();

    let db = LibraryDb::open_memory().unwrap();
    let mut t = track(1);
    t.path = audio.clone();
    t.source_uri = audio.to_string_lossy().into_owned();
    db.upsert_track(&t, 0).unwrap();
    let provider = Arc::new(LocalProvider::new(db, Vec::new()));
    let key = CoverArt::album_key("", "album");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        let load = || final_covers(provider.clone());
        // The write-back runs detached: wait for it.
        let persisted = || async {
            for _ in 0..200 {
                let all = provider.cached_thumbs();
                if !all.is_empty() {
                    return all;
                }
                crate::task::sleep(Duration::from_millis(10)).await;
            }
            panic!("thumbnail never persisted");
        };

        let first = load().await;
        let real = first[&key].fingerprint;
        let stored = persisted().await;
        assert_eq!(stored[&key].thumb.as_ref().unwrap().fingerprint, real);

        // Swap in a marker thumbnail carrying the same stamp: a second
        // load that returns it never decoded the cover again.
        let mut marked = stored[&key].clone();
        marked.thumb.as_mut().unwrap().fingerprint = 42;
        provider.store_thumbs(&[(key.clone(), marked)], &[key.clone()].into());
        assert_eq!(load().await[&key].fingerprint, 42);

        // The cover file is replaced (new content and size): the stale
        // stamp is ignored and the cover decoded afresh.
        std::fs::write(
            audio.clone(),
            [std::fs::read(&audio).unwrap(), vec![0; 7]].concat(),
        )
        .unwrap();
        let after = load().await;
        assert_ne!(after[&key].fingerprint, 42);
        assert_eq!(after[&key].fingerprint, real);
    });
}

#[test]
fn local_load_remembers_coverless_albums_until_a_cover_appears() {
    use crate::provider::local::LocalProvider;
    let dir = super::super::test_support::scratch_dir("coverless");
    let audio = dir.join("a.mp3");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tagio/plain.mp3"
        ),
        &audio,
    )
    .unwrap();
    let db = LibraryDb::open_memory().unwrap();
    let mut t = track(1);
    t.path = audio.clone();
    t.source_uri = audio.to_string_lossy().into_owned();
    db.upsert_track(&t, 0).unwrap();
    let provider = Arc::new(LocalProvider::new(db, Vec::new()));
    let key = CoverArt::album_key("", "album");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    rt.block_on(async {
        let load = || final_covers(provider.clone());
        assert!(load().await.is_empty());
        let mut stored = provider.cached_thumbs();
        for _ in 0..200 {
            if !stored.is_empty() {
                break;
            }
            crate::task::sleep(Duration::from_millis(10)).await;
            stored = provider.cached_thumbs();
        }
        assert!(
            stored[&key].thumb.is_none(),
            "no-cover result not persisted"
        );

        // Still coverless: the entry holds.
        assert!(load().await.is_empty());

        // A cover dropped next to the tracks makes the entry stale.
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &[9u8; 8 * 8 * 3],
            8,
            8,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
        std::fs::write(dir.join("cover.png"), png).unwrap();
        assert!(load().await.contains_key(&key));
    });
}

#[test]
fn local_load_shows_the_library_before_its_covers_are_resolved() {
    use crate::provider::local::LocalProvider;
    use futures::StreamExt;
    let dir = super::super::test_support::scratch_dir("load-order");
    let audio = dir.join("a.mp3");
    std::fs::copy(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/tagio/plain.mp3"
        ),
        &audio,
    )
    .unwrap();
    let db = LibraryDb::open_memory().unwrap();
    let mut t = track(1);
    t.path = audio.clone();
    t.source_uri = audio.to_string_lossy().into_owned();
    db.upsert_track(&t, 0).unwrap();
    let provider = Arc::new(LocalProvider::new(db, Vec::new()));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let events: Vec<LibraryEvent> = rt.block_on(load_local(provider, 1, "local".into()).collect());
    assert!(
        matches!(&events[0], LibraryEvent::Loaded { tracks, albums, .. }
            if tracks.len() == 1 && albums.len() == 1),
        "the first event carries the whole library"
    );
    assert!(
        events[1..]
            .iter()
            .all(|e| matches!(e, LibraryEvent::CoversResolved { .. })),
        "only cover results follow"
    );
    assert!(!events[1..].is_empty(), "the albums' covers are checked");
}

#[test]
fn resolved_covers_replace_and_remove_the_shown_thumbnails() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![album("A", "x", 1), album("B", "x", 2)],
        covers(&[("a", 1), ("b", 2)]),
    );
    let generation = session.library.reload_generation();
    let provider_id = session.providers.registry.active_id().to_string();
    let applied = session.apply_library_event(LibraryEvent::CoversResolved {
        generation,
        provider_id: provider_id.clone(),
        found: covers(&[("b", 3), ("c", 4)]),
        none: vec!["a".into()],
    });
    assert!(matches!(applied, LibraryApplied::Batch { .. }));
    assert!(!session.library.covers.contains("a"));
    assert!(session.library.covers.contains("b"));
    assert!(session.library.covers.contains("c"));

    // Results of a reload that has been superseded change nothing.
    let applied = session.apply_library_event(LibraryEvent::CoversResolved {
        generation: generation - 1,
        provider_id,
        found: CoverSet::new(),
        none: vec!["b".into()],
    });
    assert!(matches!(applied, LibraryApplied::Stale));
    assert!(session.library.covers.contains("b"));
}

#[test]
fn debounce_effect_yields_the_generation_it_was_scheduled_for() {
    use futures::StreamExt;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let mut session = test_session();
        let mut stream = session
            .set_search_query("x".into())
            .into_stream()
            .expect("a debounce effect");
        assert!(matches!(
            stream.next().await,
            Some(LibraryEvent::SearchDebounced(1))
        ));
    });
}

#[test]
fn clearing_the_query_refreshes_at_once_without_an_effect() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![
            album("Abbey Road", "Beatles", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    let effect = session.set_search_query("thr".into());
    drop(effect);
    session.apply_library_event(LibraryEvent::SearchDebounced(1));
    assert_eq!(visible_names(&session), ["Thriller"]);

    assert!(session.set_search_query("  ".into()).is_none());
    assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);

    drop(session.set_search_query("thr".into()));
    session.apply_library_event(LibraryEvent::SearchDebounced(3));
    assert_eq!(visible_names(&session), ["Thriller"]);
    session.clear_search();
    assert_eq!(visible_names(&session), ["Abbey Road", "Thriller"]);
    assert_eq!(session.library.search_query(), "");
}

#[test]
fn visible_indices_map_back_to_the_library() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![
            album("Abbey Road", "Beatles", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    drop(session.set_search_query("jackson".into()));
    session.apply_library_event(LibraryEvent::SearchDebounced(1));

    let lib = &session.library;
    assert_eq!(lib.visible_albums().len(), 1);
    assert_eq!(lib.albums[lib.album_index(0)].name, "Thriller");
    assert_eq!(lib.tracks[lib.track_index(0)].album, "Thriller");
    assert_eq!(lib.artists[lib.artist_index(0)].name, "Jackson");
}

#[test]
fn loading_refreshes_the_active_search() {
    let mut session = test_session();
    drop(session.set_search_query("thr".into()));
    session.apply_library_event(LibraryEvent::SearchDebounced(1));
    assert!(session.library.visible_albums().is_empty());

    loaded(
        &mut session,
        vec![
            album("Abbey Road", "Beatles", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    assert_eq!(visible_names(&session), ["Thriller"]);
}

#[test]
fn playlists_and_genres_follow_the_query() {
    let mut session = test_session();
    session.library.genres = vec!["Rock".into(), "Pop".into()];
    session.playlists.playlists = ["Road trip", "Focus"]
        .into_iter()
        .map(|name| Playlist {
            id: name.into(),
            name: name.into(),
            tracks: Vec::new(),
            track_count: 0,
            total_duration: Duration::ZERO,
        })
        .collect();
    drop(session.set_search_query("road".into()));
    session.apply_library_event(LibraryEvent::SearchDebounced(1));
    // Genres only refresh with a genre or query event; the playlist
    // list is whatever the last refresh saw.
    session.refresh_search();
    let lib = &session.library;
    let playlists = lib.visible_playlists(&session.playlists.playlists);
    assert_eq!(playlists.len(), 1);
    assert_eq!(playlists[0].name, "Road trip");
    assert_eq!(lib.playlist_index(0), 0);
    assert!(lib.visible_genres().is_empty());

    let provider_id = session.providers.registry.active_id().to_owned();
    session.apply_library_event(LibraryEvent::GenresLoaded {
        provider_id,
        genres: vec!["Rock".into(), "Roadhouse".into()],
    });
    assert_eq!(session.library.visible_genres(), ["Roadhouse"]);
    // Loading sorts the genres: "Roadhouse" now precedes "Rock".
    assert_eq!(session.library.genre_index(0), 0);
}

#[test]
fn favorite_changes_reach_the_search_results() {
    let mut session = super::super::test_support::session_with_two_sources().0;
    loaded(
        &mut session,
        vec![
            album("Abbey Road", "Beatles", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    drop(session.set_search_query("thriller".into()));
    session.apply_library_event(LibraryEvent::SearchDebounced(1));
    session.set_favorite_local("local", "2", true);
    assert!(session.library.visible_tracks()[0].is_favorite);
    assert!(session.library.visible_albums()[0].tracks[0].is_favorite);
}

#[test]
fn hiding_compilations_refreshes_the_artist_list() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![
            album("Hits", "Various Artists", 1),
            album("Thriller", "Jackson", 2),
        ],
        CoverSet::new(),
    );
    assert_eq!(session.library.visible_artists().len(), 2);
    session.set_show_compilations_in_artists(false);
    let artists = session.library.visible_artists();
    assert_eq!(artists.len(), 1);
    assert_eq!(artists[0].name, "Jackson");
    assert_eq!(
        session.library.artists[session.library.artist_index(0)].name,
        "Jackson"
    );
    session.set_show_compilations_in_artists(true);
    assert_eq!(session.library.visible_artists().len(), 2);
}

#[test]
fn single_shot_load_reports_changed_and_removed_covers() {
    let mut session = test_session();
    let LibraryApplied::Loaded { covers: delta } = loaded(
        &mut session,
        vec![album("A", "x", 1), album("B", "x", 2)],
        covers(&[("a", 1), ("b", 2)]),
    ) else {
        panic!("expected Loaded");
    };
    assert_eq!(delta.changed.len(), 2);
    assert!(session.library.covers.contains("a"));

    let LibraryApplied::Loaded { covers: delta } = loaded(
        &mut session,
        vec![album("A", "x", 1)],
        covers(&[("a", 1), ("c", 3)]),
    ) else {
        panic!("expected Loaded");
    };
    assert_eq!(delta.changed, ["c"]);
    assert_eq!(delta.removed, ["b"]);
}

fn batch(
    session: &mut Session,
    generation: u64,
    albums: Vec<Arc<Album>>,
    c: CoverSet,
) -> LibraryApplied {
    session.apply_library_event(LibraryEvent::Batch {
        generation,
        provider_id: session.providers.registry.active_id().to_string(),
        albums,
        covers: c,
    })
}

fn complete(session: &mut Session, generation: u64) -> LibraryApplied {
    session.apply_library_event(LibraryEvent::LoadComplete {
        generation,
        provider_id: session.providers.registry.active_id().to_string(),
    })
}

#[test]
fn progressive_first_load_fills_covers_batch_by_batch() {
    let mut session = test_session();
    let generation = session.library.begin_reload_generation();
    assert!(!session.library.begin_incremental_reload(generation));

    let LibraryApplied::Batch { covers, staged } = batch(
        &mut session,
        generation,
        vec![album("A", "x", 1)],
        covers(&[("a", 1)]),
    ) else {
        panic!("expected Batch");
    };
    assert!(!staged);
    assert_eq!(covers.changed, ["a"]);
    assert!(session.library.covers.contains("a"));
    assert_eq!(session.library.albums.len(), 1);

    let LibraryApplied::Completed { covers } = complete(&mut session, generation) else {
        panic!("expected Completed");
    };
    assert!(covers.is_empty());
}

#[test]
fn staged_refresh_keeps_covers_visible_until_completed() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![album("A", "x", 1), album("B", "x", 2)],
        covers(&[("a", 1), ("b", 2)]),
    );
    let generation = session.library.begin_reload_generation();
    assert!(session.library.begin_incremental_reload(generation));
    session.library.covers.begin_staging();

    let LibraryApplied::Batch {
        covers: delta,
        staged,
    } = batch(
        &mut session,
        generation,
        vec![album("A", "x", 1), album("C", "x", 3)],
        covers(&[("a", 1), ("c", 3)]),
    )
    else {
        panic!("expected Batch");
    };
    assert!(staged && delta.is_empty());
    // Old library and covers still on screen.
    assert_eq!(session.library.albums.len(), 2);
    assert!(session.library.covers.contains("b") && !session.library.covers.contains("c"));

    let LibraryApplied::Completed { covers: delta } = complete(&mut session, generation) else {
        panic!("expected Completed");
    };
    assert_eq!(delta.changed, ["c"]);
    assert_eq!(delta.removed, ["b"]);
    assert!(!delta.cleared);
    assert!(session.library.covers.contains("c") && !session.library.covers.contains("b"));
    assert_eq!(visible_names(&session), ["A", "C"]);
}

#[test]
fn cache_seeded_stages_the_following_batches_instead_of_duplicating_them() {
    let mut session = test_session();
    let generation = session.library.begin_reload_generation();
    let provider_id = session.providers.registry.active_id().to_string();

    // A snapshot cached by an earlier sync paints the view right away.
    let cached = album("Abbey Road", "Beatles", 1);
    let applied = session.apply_library_event(LibraryEvent::CacheSeeded {
        generation,
        provider_id: provider_id.clone(),
        tracks: cached.tracks.clone(),
        albums: vec![cached],
        covers: covers(&[("abbey-road", 1)]),
    });
    assert!(matches!(applied, LibraryApplied::Loaded { .. }));
    assert_eq!(visible_names(&session), ["Abbey Road"]);

    // The fresh network reload's first batch stages instead of
    // appending straight to the visible lists, so the cached row is
    // not duplicated alongside it.
    let LibraryApplied::Batch { staged, .. } = batch(
        &mut session,
        generation,
        vec![album("Thriller", "Jackson", 2)],
        covers(&[("thriller", 2)]),
    ) else {
        panic!("expected Batch");
    };
    assert!(staged);
    assert_eq!(visible_names(&session), ["Abbey Road"]);

    // `LoadComplete` swaps the staged batch in atomically, replacing
    // the cached snapshot instead of piling onto it.
    let LibraryApplied::Completed { .. } = complete(&mut session, generation) else {
        panic!("expected Completed");
    };
    assert_eq!(visible_names(&session), ["Thriller"]);
}

fn load_failed(session: &mut Session, generation: u64) -> LibraryApplied {
    session.apply_library_event(LibraryEvent::LoadFailed {
        generation,
        provider_id: session.providers.registry.active_id().to_string(),
        reason: "boom".into(),
        unauthorized: false,
    })
}

#[test]
fn failed_reload_keeps_the_visible_library_and_covers() {
    let mut session = test_session();
    loaded(
        &mut session,
        vec![album("A", "x", 1), album("B", "x", 2)],
        covers(&[("a", 1), ("b", 2)]),
    );
    let generation = session.library.begin_reload_generation();
    session.library.scanning = true;
    assert!(session.library.begin_incremental_reload(generation));
    session.library.covers.begin_staging();
    // Only part of the library arrived before the failure.
    batch(
        &mut session,
        generation,
        vec![album("C", "x", 3)],
        covers(&[("c", 3)]),
    );

    let applied = load_failed(&mut session, generation);
    assert!(matches!(applied, LibraryApplied::LoadFailed(r) if r == "boom"));
    assert!(!session.library.scanning);
    assert_eq!(visible_names(&session), ["A", "B"]);
    assert!(session.library.covers.contains("a") && session.library.covers.contains("b"));
    assert!(!session.library.covers.contains("c"));
    // The dropped staging cannot be swapped in by a late completion.
    assert!(!session.library.is_staging(generation));
}

#[test]
fn failed_reload_is_ignored_once_superseded() {
    let mut session = test_session();
    let generation = session.library.begin_reload_generation();
    session.library.begin_reload_generation();
    assert!(matches!(
        load_failed(&mut session, generation),
        LibraryApplied::Stale
    ));
}

/// A local provider whose library query always fails with the given error.
struct FailingProvider(ProviderError);

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl MusicProvider for FailingProvider {
    fn id(&self) -> &str {
        "local"
    }
    fn name(&self) -> &str {
        "failing"
    }
    fn provider_type(&self) -> ProviderType {
        ProviderType::Local
    }
    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
        Err(self.0.clone())
    }
    async fn browse_artists(&self) -> Result<Vec<crate::library::Artist>, ProviderError> {
        Ok(Vec::new())
    }
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        Ok(Vec::new())
    }
    async fn search(&self, _query: &str) -> Result<Vec<Track>, ProviderError> {
        Ok(Vec::new())
    }
    async fn get_cover_art(&self, _album: &Album) -> Result<Option<Vec<u8>>, ProviderError> {
        Ok(None)
    }
    async fn get_lyrics(
        &self,
        _track: &Track,
    ) -> Result<Option<crate::library::Lyrics>, ProviderError> {
        Ok(None)
    }
    async fn sync_library(
        &self,
        _progress: Arc<crate::library::scan_progress::ScanProgress>,
    ) -> Result<usize, ProviderError> {
        Ok(0)
    }
}

#[tokio::test]
async fn local_database_error_keeps_the_library() {
    let mut session = test_session();
    loaded(&mut session, vec![album("A", "x", 1)], covers(&[("a", 1)]));
    let generation = session.library.begin_reload_generation();
    let id = session.providers.registry.active_id().to_string();
    let event = first_event(load_local(
        Arc::new(FailingProvider(ProviderError::Database("disk I/O".into()))),
        generation,
        id,
    ))
    .await;
    assert!(matches!(
        event,
        LibraryEvent::LoadFailed {
            unauthorized: false,
            ..
        }
    ));

    let applied = session.apply_library_event(event);
    assert!(matches!(applied, LibraryApplied::LoadFailed(r) if r.contains("disk I/O")));
    assert_eq!(visible_names(&session), ["A"]);
    assert!(session.library.covers.contains("a"));
}

#[tokio::test]
async fn rejected_credentials_in_a_load_are_reported_as_unauthorized() {
    let mut session = test_session();
    loaded(&mut session, vec![album("A", "x", 1)], covers(&[("a", 1)]));
    let generation = session.library.begin_reload_generation();
    let id = session.providers.registry.active_id().to_string();
    let rejected = ProviderError::Unauthorized("Wrong username or password".into());
    let event = first_event(load_local(
        Arc::new(FailingProvider(rejected)),
        generation,
        id.clone(),
    ))
    .await;
    assert!(matches!(
        event,
        LibraryEvent::LoadFailed {
            unauthorized: true,
            ..
        }
    ));

    // The visible library is kept, and the rejection reaches the UI as
    // a typed outcome rather than a generic failure.
    let applied = session.apply_library_event(event);
    assert!(matches!(
        applied,
        LibraryApplied::Unauthorized { provider_id, reason }
            if provider_id == id && reason == "Wrong username or password"
    ));
    assert_eq!(visible_names(&session), ["A"]);
    assert!(session.library.covers.contains("a"));
}

fn scan_complete(session: &mut Session, generation: u64, count: usize) -> LibraryApplied {
    session.apply_library_event(LibraryEvent::ScanComplete {
        generation,
        provider_id: session.providers.registry.active_id().to_string(),
        count: Ok(count),
    })
}

#[test]
fn scan_superseded_by_a_reload_still_reloads_when_it_finishes() {
    let mut session = test_session();
    session.library.scanning = true;
    let scan = session.library.begin_reload_generation();
    // A reload (e.g. a settings change) supersedes the running scan.
    session.library.begin_reload_generation();

    let applied = scan_complete(&mut session, scan, 5);
    assert!(matches!(applied, LibraryApplied::ScanComplete { .. }));
}

#[test]
fn superseded_scan_that_changed_nothing_stays_stale() {
    let mut session = test_session();
    let scan = session.library.begin_reload_generation();
    session.library.begin_reload_generation();
    assert!(matches!(
        scan_complete(&mut session, scan, 0),
        LibraryApplied::Stale
    ));
    // ...unless the watcher flagged changes meanwhile.
    session.library.reload_after_scan = true;
    assert!(matches!(
        scan_complete(&mut session, scan, 0),
        LibraryApplied::ScanComplete { .. }
    ));
    assert!(!session.library.reload_after_scan);
}

#[test]
fn rating_reaches_playlist_copies_and_the_current_track() {
    let mut session = test_session();
    let db = crate::library::LibraryDb::open_memory().expect("db");
    let local = crate::provider::local::LocalProvider::new(db, Vec::new());
    session.providers.registry.register(Arc::new(local));
    assert!(session.providers.registry.set_active("local"));
    let rated = track(7);
    session.playlists.playlists.push(Playlist {
        id: "p".into(),
        name: "P".into(),
        tracks: vec![rated.clone(), track(8)],
        track_count: 2,
        total_duration: Duration::ZERO,
    });
    session.playlists.smart_playlist_tracks = vec![rated.clone()];
    session.playback.current_track = Some(rated.clone());

    session.set_rating_local("local", &rated.key(), Some(4));
    let p = &session.playlists.playlists[0];
    assert_eq!(p.tracks[0].rating, Some(4));
    assert_eq!(p.tracks[1].rating, None);
    assert_eq!(session.playlists.smart_playlist_tracks[0].rating, Some(4));
    assert_eq!(
        session.playback.current_track.as_ref().unwrap().rating,
        Some(4)
    );
}

#[test]
fn stored_library_shows_while_the_launch_scan_runs() {
    let mut session = test_session();
    session.library.scan_running = true;
    session.library.scanning = true;
    let scan = session.library.begin_reload_generation();
    // The launch loads the stored library after starting the scan.
    let load = session.library.begin_reload_generation();
    let applied = session.apply_library_event(LibraryEvent::Loaded {
        generation: load,
        provider_id: session.providers.registry.active_id().to_string(),
        tracks: Vec::new(),
        albums: vec![album("A", "x", 1)],
        covers: covers(&[]),
    });
    assert!(matches!(applied, LibraryApplied::Loaded { .. }));
    assert_eq!(visible_names(&session), ["A"]);
    // The scan's progress stays up until the scan itself ends.
    assert!(session.library.scanning);

    assert!(matches!(
        scan_complete(&mut session, scan, 0),
        LibraryApplied::Stale
    ));
    assert!(!session.library.scanning);
    assert!(!session.library.scan_running);
    assert_eq!(visible_names(&session), ["A"]);
}

#[test]
fn scan_of_another_provider_stays_stale() {
    let mut session = test_session();
    let scan = session.library.begin_reload_generation();
    session.library.begin_reload_generation();
    let applied = session.apply_library_event(LibraryEvent::ScanComplete {
        generation: scan,
        provider_id: "elsewhere".into(),
        count: Ok(5),
    });
    assert!(matches!(applied, LibraryApplied::Stale));
}

#[test]
fn stale_events_change_no_covers() {
    let mut session = test_session();
    let generation = session.library.begin_reload_generation();
    session.library.begin_reload_generation();
    let applied = batch(
        &mut session,
        generation,
        vec![album("A", "x", 1)],
        covers(&[("a", 1)]),
    );
    assert!(matches!(applied, LibraryApplied::Stale));
    assert!(session.library.covers.is_empty());
}

#[test]
fn a_favorite_toggle_stays_with_the_provider_of_the_track() {
    use super::super::test_support::session_with_two_sources;
    let (mut session, remote) = session_with_two_sources();
    // The browsed local library holds a track with the very same key.
    session.library.tracks = vec![Arc::new(track(7))];
    session.playback.current_track = Some(remote.clone());

    drop(session.toggle_favorite(&remote));
    assert!(session.playback.current_track.as_ref().unwrap().is_favorite);
    assert!(!session.library.tracks[0].is_favorite);

    // Toggling again flips the playing copy back, not the library's.
    let mut stale = remote.clone();
    stale.is_favorite = false;
    drop(session.toggle_favorite(&stale));
    assert!(!session.playback.current_track.as_ref().unwrap().is_favorite);
    assert!(!session.library.tracks[0].is_favorite);

    // And the local track is its own.
    let local = Track::clone(&session.library.tracks[0]);
    drop(session.toggle_favorite(&local));
    assert!(session.library.tracks[0].is_favorite);
    assert!(!session.playback.current_track.as_ref().unwrap().is_favorite);
}

#[test]
fn a_rating_stays_with_the_provider_of_the_track() {
    use super::super::test_support::session_with_two_sources;
    let (mut session, remote) = session_with_two_sources();
    session.library.tracks = vec![Arc::new(track(7))];
    session.playback.current_track = Some(remote.clone());

    drop(session.set_rating(&remote, 5));
    assert_eq!(
        session.playback.current_track.as_ref().unwrap().rating,
        Some(5)
    );
    assert_eq!(session.library.tracks[0].rating, None);
}

#[test]
fn a_track_of_an_unregistered_provider_is_left_alone() {
    let mut session = test_session();
    let mut radio = track(1);
    radio.provider_id = "radio".into();
    assert!(session.toggle_favorite(&radio).is_none());
    assert!(session.set_rating(&radio, 3).is_none());
}
