// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Import a user's listening history from ListenBrainz / Last.fm / Libre.fm
//! into the library's `play_history` table.
//!
//! The pipeline is deliberately split so that every interesting part is
//! testable without a network:
//!
//! - **sources** ([`ListenSource`]): paged, newest-first fetchers —
//!   [`ListenBrainzSource`] (`GET /1/user/{user}/listens`, `max_ts` paging,
//!   1000 per page, `X-RateLimit-*` honoured) and [`AudioscrobblerSource`]
//!   (`user.getRecentTracks`, 200 per page, paced below Last.fm's
//!   ~5 requests/s);
//! - **matching** ([`TrackIndex`]): listens are matched to library tracks by
//!   normalised artist + title (case, diacritics, punctuation, `feat.` and
//!   remaster annotations ignored; album as tiebreaker). Matching by
//!   recording MBID is not attempted: the library does not store MBIDs;
//! - **merging** ([`run_import`]): matched listens are written through
//!   `LibraryDb::import_plays`, which is idempotent.

use super::audioscrobbler::{self, Endpoint, encode_form};
use super::{ScrobbleError, Service, keys, net_error};
use crate::fl;
use crate::library::LibraryDb;
use crate::library::history::{ImportPlay, ImportTrack, LOCAL_PROVIDER};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Listens requested per ListenBrainz page (the API's maximum).
pub const LB_PAGE_SIZE: u32 = 1000;
/// Listens requested per Last.fm page (the API's maximum).
pub const LASTFM_PAGE_SIZE: u32 = 200;
/// Pause between Last.fm requests (keeps us at ≤ 4 requests/s).
const LASTFM_PACE: Duration = Duration::from_millis(250);
/// Attempts per page before the import gives up.
const MAX_ATTEMPTS: u32 = 4;
/// Longest single wait we accept from a rate-limit header.
const MAX_RATE_WAIT: Duration = Duration::from_secs(60);

mod matching;
mod sources;
#[allow(clippy::wildcard_imports)]
pub use matching::*;
#[allow(clippy::wildcard_imports)]
pub use sources::*;

// ---------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------

/// One listen reported by a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listen {
    pub artist: String,
    pub title: String,
    pub album: String,
    /// Unix seconds.
    pub timestamp: i64,
}

/// Running counters of an import.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportProgress {
    /// Listens read from the service so far.
    pub fetched: u64,
    /// Listens that matched a library track.
    pub matched: u64,
    /// Listens without a counterpart in the library.
    pub unmatched: u64,
    /// Plays actually added to the history (`matched` minus those already
    /// present).
    pub imported: u64,
    /// Total listens the service reports, when it says so.
    pub total: Option<u64>,
}

impl ImportProgress {
    /// Matched listens that were already in the history.
    pub fn skipped(&self) -> u64 {
        self.matched.saturating_sub(self.imported)
    }

    /// Completion in `0.0..=1.0`, when the total is known.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|t| *t > 0)?;
        Some((self.fetched as f32 / total as f32).clamp(0.0, 1.0))
    }
}

/// How an import ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOutcome {
    pub progress: ImportProgress,
    pub cancelled: bool,
    /// Set when fetching failed part-way; what was read before is kept.
    pub error: Option<String>,
}

// ---------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------

/// Read `source` page by page and merge the listens that match library
/// tracks into the play history. Pages already merged stay merged when a
/// later page fails or the import is cancelled. `report` is called after
/// every page.
pub fn run_import(
    source: &mut dyn ListenSource,
    db: &LibraryDb,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(ImportProgress),
) -> Result<ImportOutcome, String> {
    let index = TrackIndex::new(&db.import_tracks(LOCAL_PROVIDER)?);
    let snapshot = db.max_play_id()?;
    let mut progress = ImportProgress {
        total: source.total(),
        ..ImportProgress::default()
    };
    report(progress);

    let mut outcome = ImportOutcome {
        progress,
        cancelled: false,
        error: None,
    };
    loop {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        let page = match source.next_page(cancel) {
            Ok(Some(page)) => page,
            Ok(None) => break,
            Err(_) if cancel.load(Ordering::Relaxed) => {
                outcome.cancelled = true;
                break;
            }
            Err(e) => {
                outcome.error = Some(e);
                break;
            }
        };
        if progress.total.is_none() {
            progress.total = source.total();
        }
        let mut plays = Vec::with_capacity(page.len());
        for listen in &page {
            progress.fetched += 1;
            if listen.timestamp <= 0 {
                progress.unmatched += 1;
                continue;
            }
            match index.find(&listen.artist, &listen.title, &listen.album) {
                Some(m) => plays.push(ImportPlay {
                    track_id: m.track_id,
                    played_at: listen.timestamp,
                    window_secs: dedupe_window_secs(m.duration_secs),
                }),
                None => progress.unmatched += 1,
            }
        }
        progress.matched += plays.len() as u64;
        progress.imported += u64::from(db.import_plays(&plays, snapshot)?);
        report(progress);
    }
    outcome.progress = progress;
    Ok(outcome)
}

/// Everything an import needs, gathered on the UI thread.
#[derive(Debug, Clone)]
pub struct ImportRequest {
    pub service: Service,
    pub user: String,
    /// Last.fm API key (ignored for the other services).
    pub lastfm_api_key: String,
    /// Base URL of a self-hosted ListenBrainz (empty: listenbrainz.org).
    pub listenbrainz_url: String,
    pub db_path: PathBuf,
}

/// Build the source for `req` (reads the ListenBrainz token from the
/// keyring; it is optional for public profiles).
fn source_for(req: &ImportRequest) -> Result<Box<dyn ListenSource>, String> {
    match req.service {
        Service::ListenBrainz => {
            let token = crate::credentials::retrieve_password(&keys::listenbrainz_token())
                .ok()
                .flatten();
            Ok(Box::new(ListenBrainzSource::new(
                &super::listenbrainz::base_url_or_default(&req.listenbrainz_url),
                &req.user,
                token,
            )))
        }
        service => {
            let endpoint = Endpoint::for_service(service).ok_or("unsupported service")?;
            let (key, _) = audioscrobbler::api_credentials(service, &req.lastfm_api_key, "");
            if key.is_empty() {
                return Err(fl!("scrobble-error-no-keys"));
            }
            Ok(Box::new(AudioscrobblerSource::new(
                endpoint, &key, &req.user,
            )))
        }
    }
}

/// Blocking entry point used by the controller's background task.
pub fn run_request(
    req: &ImportRequest,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(ImportProgress),
) -> Result<ImportOutcome, String> {
    let mut source = source_for(req)?;
    let db = LibraryDb::open(&req.db_path)?;
    run_import(source.as_mut(), &db, cancel, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn track(id: i64, artist: &str, title: &str, album: &str) -> ImportTrack {
        ImportTrack {
            id,
            title: title.into(),
            artist: artist.into(),
            album_artist: artist.into(),
            album: album.into(),
            duration_secs: 200,
        }
    }

    #[test]
    fn normalisation_ignores_case_diacritics_and_punctuation() {
        assert_eq!(normalize_text("Beyoncé — Halo!"), "beyonce halo");
        assert_eq!(normalize_text("Sigur Rós"), "sigur ros");
        assert_eq!(normalize_text("Mötley Crüe"), normalize_text("MOTLEY CRUE"));
        assert_eq!(normalize_text("Don't Stop"), "dont stop");
        assert_eq!(normalize_text("Simon & Garfunkel"), "simon and garfunkel");
        assert_eq!(normalize_text("Æon Flux"), "aeon flux");
        // Decomposed input (e + combining acute) folds the same way.
        assert_eq!(normalize_text("Cafe\u{301}"), "cafe");
        assert_eq!(normalize_text("  A   B  "), "a b");
    }

    #[test]
    fn titles_ignore_feat_and_remaster_annotations() {
        let base = title_key("Hello");
        assert_eq!(title_key("Hello (feat. Someone)"), base);
        assert_eq!(title_key("Hello [ft. Someone Else]"), base);
        assert_eq!(title_key("Hello feat. Someone"), base);
        assert_eq!(title_key("Hello (Remastered 2011)"), base);
        assert_eq!(title_key("Hello - 2011 Remaster"), base);
        assert_eq!(title_key("Hello (with Friend)"), base);
        // A live version is a different recording.
        assert_ne!(title_key("Hello (Live)"), base);
        // Never reduces a title to nothing.
        assert!(!title_key("(feat. X)").is_empty());
    }

    #[test]
    fn artist_keys_cover_featured_and_joined_credits() {
        assert_eq!(artist_keys("The Beatles"), ["beatles"]);
        assert_eq!(artist_keys("Beyoncé feat. Jay-Z"), ["beyonce"]);
        assert_eq!(artist_keys("Hall & Oates"), ["hall and oates", "hall"]);
        assert_eq!(artist_keys("A; B"), ["a b", "a"]);
        assert!(artist_keys("   ").is_empty());
    }

    #[test]
    fn album_key_ignores_edition_suffix() {
        assert_eq!(
            album_key("OK Computer (Deluxe Edition)"),
            album_key("ok computer")
        );
    }

    #[test]
    fn index_matches_loosely_and_prefers_the_same_album() {
        let index = TrackIndex::new(&[
            track(1, "Björk", "Hunter", "Homogenic"),
            track(2, "Björk", "Hunter", "Greatest Hits"),
            track(3, "Hall & Oates", "Maneater", "H2O"),
            track(4, "Beyoncé", "Halo", "I Am"),
        ]);
        assert_eq!(index.len(), 4);
        let id = |a, t, al| index.find(a, t, al).map(|m| m.track_id);
        assert_eq!(id("bjork", "hunter", "Greatest Hits"), Some(2));
        assert_eq!(id("BJÖRK", "Hunter!", "homogenic"), Some(1));
        // No album → first candidate; unknown album → first candidate too.
        assert_eq!(id("Björk", "Hunter", ""), Some(1));
        assert_eq!(id("Björk", "Hunter", "Other"), Some(1));
        // First credited artist and featured artists.
        assert_eq!(id("Hall", "Maneater", ""), Some(3));
        assert_eq!(id("Beyonce feat. Jay-Z", "Halo (Remastered)", ""), Some(4));
        // Different artist or title: no match.
        assert_eq!(id("Hall & Oates", "Halo", ""), None);
        assert_eq!(id("Nobody", "Hunter", ""), None);
        assert_eq!(id("Björk", "", ""), None);
    }

    #[test]
    fn dedupe_window_is_clamped() {
        assert_eq!(dedupe_window_secs(0), 120);
        assert_eq!(dedupe_window_secs(200), 200);
        assert_eq!(dedupe_window_secs(5000), 900);
    }

    #[test]
    fn rate_limit_waits_only_when_budget_is_spent() {
        assert_eq!(rate_limit_delay(Some(20), Some(8)), None);
        assert_eq!(rate_limit_delay(None, None), None);
        assert_eq!(
            rate_limit_delay(Some(0), Some(8)),
            Some(Duration::from_secs(9))
        );
        assert_eq!(rate_limit_delay(Some(1), Some(3600)), Some(MAX_RATE_WAIT));
    }

    #[test]
    fn parses_listenbrainz_listens() {
        let v = json!({"payload": {
        "count": 3, "oldest_listen_ts": 100,
        "listens": [
            {"listened_at": 300, "track_metadata": {
                "artist_name": "A", "track_name": "T", "release_name": "R"}},
            {"listened_at": 200, "track_metadata": {"artist_name": "B", "track_name": "U"}},
            {"listened_at": 150, "track_metadata": {"artist_name": "", "track_name": "V"}},
        ]}});
        let (listens, oldest, user_oldest) = parse_lb_listens(&v);
        assert_eq!(listens.len(), 2, "listen without artist is dropped");
        assert_eq!(listens[0].album, "R");
        assert_eq!(listens[1].album, "");
        assert_eq!(oldest, Some(150));
        assert_eq!(user_oldest, Some(100));
        assert_eq!(parse_lb_listens(&json!({})).1, None);
    }

    #[test]
    fn parses_recent_tracks_skipping_now_playing() {
        let v = json!({"recenttracks": {
        "@attr": {"page": "1", "totalPages": "7", "total": "1234"},
        "track": [
            {"name": "Live", "artist": {"#text": "A"}, "album": {"#text": "X"},
             "@attr": {"nowplaying": "true"}},
            {"name": "Done", "artist": {"#text": "B"}, "album": {"#text": ""},
             "date": {"uts": "1700000000", "#text": "14 Nov 2023"}},
        ]}});
        let (listens, pages, total) = parse_recent_tracks(&v);
        assert_eq!((pages, total), (7, Some(1234)));
        assert_eq!(listens.len(), 1);
        assert_eq!(listens[0].timestamp, 1_700_000_000);
        assert_eq!(listens[0].artist, "B");

        // A single track arrives as a bare object.
        let single = json!({"recenttracks": {"track": {
            "name": "Solo", "artist": {"#text": "C"}, "date": {"uts": "5"}}}});
        let (listens, pages, total) = parse_recent_tracks(&single);
        assert_eq!((listens.len(), pages, total), (1, 1, None));
    }

    /// In-memory source: fixed pages, no network.
    struct Pages(Vec<Vec<Listen>>);

    impl ListenSource for Pages {
        fn total(&mut self) -> Option<u64> {
            Some(self.0.iter().map(|p| p.len() as u64).sum())
        }

        fn next_page(&mut self, _: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
            Ok((!self.0.is_empty()).then(|| self.0.remove(0)))
        }
    }

    fn listen(artist: &str, title: &str, ts: i64) -> Listen {
        Listen {
            artist: artist.into(),
            title: title.into(),
            album: String::new(),
            timestamp: ts,
        }
    }

    fn library() -> (LibraryDb, i64) {
        use crate::library::Track;
        use std::sync::Arc;
        let db = LibraryDb::open_memory().unwrap();
        let t = Track {
            id: 0,
            path: "/m/hunter.flac".into(),
            title: "Hunter".into(),
            artist: "Björk".into(),
            album_artist: "Björk".into(),
            album: "Homogenic".into(),
            genre: String::new(),
            track_number: 1,
            disc_number: 1,
            year: 1997,
            duration: Duration::from_secs(255),
            bitrate: 0,
            sample_rate: 0,
            provider_id: Arc::from("local"),
            source_uri: String::new(),
            is_favorite: false,
            rating: None,
            rg_track_gain: None,
            rg_album_gain: None,
            bit_depth: 0,
            release_type: String::new(),
            suffix: String::new(),
            added_at: 0,
            favorited_at: 0,
        };
        db.upsert_track(&t, 1).unwrap();
        let id = db.import_tracks("local").unwrap()[0].id;
        (db, id)
    }

    fn pages() -> Pages {
        Pages(vec![
            vec![
                listen("bjork", "hunter", 5_000),
                listen("Nobody", "Song", 4_000),
            ],
            vec![
                listen("Björk", "Hunter (Remastered)", 1_000),
                listen("Björk", "Hunter", 0),
            ],
        ])
    }

    #[test]
    fn import_counts_and_is_idempotent() {
        let (db, id) = library();
        let cancel = AtomicBool::new(false);
        let mut reports = Vec::new();
        let out = run_import(&mut pages(), &db, &cancel, &mut |p| reports.push(p)).unwrap();
        assert!(!out.cancelled && out.error.is_none());
        let p = out.progress;
        assert_eq!(
            (p.fetched, p.matched, p.unmatched, p.imported, p.total),
            (4, 2, 2, 2, Some(4))
        );
        assert_eq!(p.skipped(), 0);
        assert_eq!(db.play_count(id).unwrap(), 2);
        assert_eq!(reports.len(), 3, "initial report + one per page");
        assert_eq!(reports.last().unwrap().fraction(), Some(1.0));

        // Re-import: everything matched is already there.
        let out = run_import(&mut pages(), &db, &cancel, &mut |_| {}).unwrap();
        assert_eq!((out.progress.matched, out.progress.imported), (2, 0));
        assert_eq!(out.progress.skipped(), 2);
        assert_eq!(db.play_count(id).unwrap(), 2);
    }

    #[test]
    fn cancelled_import_stops_before_reading() {
        let (db, id) = library();
        let cancel = AtomicBool::new(true);
        let out = run_import(&mut pages(), &db, &cancel, &mut |_| {}).unwrap();
        assert!(out.cancelled);
        assert_eq!(out.progress.fetched, 0);
        assert_eq!(db.play_count(id).unwrap(), 0);
    }

    #[test]
    fn source_failure_keeps_earlier_pages() {
        struct Flaky(u8);
        impl ListenSource for Flaky {
            fn next_page(&mut self, _: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
                self.0 += 1;
                match self.0 {
                    1 => Ok(Some(vec![listen("Björk", "Hunter", 9_000)])),
                    _ => Err("boom".into()),
                }
            }
        }
        let (db, id) = library();
        let out = run_import(&mut Flaky(0), &db, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(out.error.as_deref(), Some("boom"));
        assert_eq!(out.progress.imported, 1);
        assert_eq!(db.play_count(id).unwrap(), 1);
    }
}
