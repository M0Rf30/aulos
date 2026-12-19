// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Finding the release of a set of files on MusicBrainz.
//!
//! The search starts from what the files already say. A release id, barcode
//! or catalogue number in their tags finds that exact release (a file tagged
//! with `musicbrainz_albumid` is re-tagged from the same edition, not from a
//! look-alike); the album and artist (and the track count, which is dropped
//! again when it finds nothing relevant) find the rest; a loose track with
//! no album is looked up as a recording and offered with the releases it
//! appears on. Every candidate is scored against the files with tagcore's
//! release preferences (`tagcore::matching::release_score`: title, artist,
//! track count, date, preferred country, format and type) and the list comes
//! back best first, so the first row is the one to try.
//!
//! Everything here blocks; call it from a worker thread.

use super::cancel::CancelToken;
use crate::fl;
use std::collections::HashSet;
use tagcore::mb::search::{search_recordings_query, search_releases_query};
use tagcore::release::{ReleaseId, Source};
use tagcore::settings::MetadataSettings;
use tagcore::{Metadata, Release, ReleaseCandidate};

/// Candidates kept per search.
pub const SEARCH_LIMIT: u32 = 25;
/// A text search whose best candidate scores below this is retried without
/// the track count (a wrong `totaltracks` makes MusicBrainz rank by it).
const RELEVANT: f32 = 0.4;

/// What to look for: the editable search terms and the identifiers found in
/// the files' tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookupQuery {
    pub artist: String,
    pub album: String,
    pub tracks: Option<u32>,
    /// Title of a loose track, searched as a recording when there is no album.
    pub title: String,
    /// A release MBID (or a MusicBrainz release URL).
    pub release_id: String,
    pub barcode: String,
    pub catalog_number: String,
}

impl LookupQuery {
    /// Nothing to search for.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        [
            &self.artist,
            &self.album,
            &self.title,
            &self.release_id,
            &self.barcode,
            &self.catalog_number,
        ]
        .iter()
        .all(|t| t.trim().is_empty())
    }

    fn release_id(&self) -> Option<String> {
        ReleaseId::parse(&self.release_id)
            .filter(|id| id.source == Source::MusicBrainz)
            .map(|id| id.id)
    }
}

/// What the candidates are scored against.
#[derive(Debug, Clone)]
pub struct Context {
    /// The files' common tags (album, artist, date…).
    pub cluster: Metadata,
    pub file_count: usize,
    pub settings: MetadataSettings,
}

fn phrase(field: &str, value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| format!("{field}:\"{}\"", tagcore::mb::escape_lucene(value)))
}

/// The Lucene queries that find a release by identifier: its id, barcode and
/// catalogue number.
fn id_queries(query: &LookupQuery) -> Vec<String> {
    let barcode: String = query.barcode.chars().filter(char::is_ascii_digit).collect();
    [
        query.release_id().map(|id| format!("reid:{id}")),
        (!barcode.is_empty()).then(|| format!("barcode:{barcode}")),
        phrase("catno", &query.catalog_number),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// `release:".." AND artist:".." AND tracks:N`, without the empty parts. A
/// track count alone is no query: it would match half the database.
fn text_query(query: &LookupQuery, with_tracks: bool) -> Option<String> {
    let text = [
        phrase("release", &query.album),
        phrase("artist", &query.artist),
    ];
    if text.iter().all(Option::is_none) {
        return None;
    }
    let tracks = query
        .tracks
        .filter(|&n| with_tracks && n > 0)
        .map(|n| format!("tracks:{n}"));
    let [album, artist] = text;
    let parts: Vec<String> = [album, artist, tracks].into_iter().flatten().collect();
    Some(parts.join(" AND "))
}

fn recording_query(query: &LookupQuery) -> Option<String> {
    let parts: Vec<String> = [
        phrase("recording", &query.title),
        phrase("artist", &query.artist),
        phrase("release", &query.album),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" AND "))
}

fn check(cancel: &CancelToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        Err(fl!("tagger-cancelled"))
    } else {
        Ok(())
    }
}

fn releases(lucene: &str, cancel: &CancelToken) -> Result<Vec<ReleaseCandidate>, String> {
    check(cancel)?;
    let page = search_releases_query(lucene, true, SEARCH_LIMIT, 0).map_err(|e| e.to_string())?;
    Ok(page.items.into_iter().map(|hit| hit.candidate).collect())
}

fn recordings(lucene: &str, cancel: &CancelToken) -> Result<Vec<ReleaseCandidate>, String> {
    check(cancel)?;
    let page = search_recordings_query(lucene, true, SEARCH_LIMIT, 0).map_err(|e| e.to_string())?;
    Ok(page
        .items
        .into_iter()
        .filter_map(|hit| {
            Some(ReleaseCandidate {
                id: ReleaseId {
                    source: Source::MusicBrainz,
                    id: hit.release_id?,
                },
                search_score: hit.score,
                metadata: hit.candidate.metadata,
            })
        })
        .collect())
}

/// Scores `found` against `context` and orders it: releases found by
/// identifier first, then best score first. A candidate seen twice keeps its
/// first appearance. `search_score` becomes the 0–100 fit.
#[must_use]
pub fn rank(
    found: Vec<(ReleaseCandidate, bool)>,
    context: &Context,
    limit: usize,
) -> Vec<ReleaseCandidate> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut scored: Vec<(bool, f32, ReleaseCandidate)> = found
        .into_iter()
        .filter(|(c, _)| seen.insert(c.id.id.clone()))
        .map(|(mut candidate, exact)| {
            let score = tagcore::matching::release_score(
                &context.cluster,
                context.file_count,
                &candidate,
                &context.settings,
            );
            let score = if exact { score.max(0.99) } else { score };
            candidate.search_score = (score * 100.0).round().clamp(0.0, 100.0) as u8;
            (exact, score, candidate)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, _, c)| c).collect()
}

/// Searches MusicBrainz for the release of the files `context` describes.
pub fn search(
    query: &LookupQuery,
    context: &Context,
    cancel: &CancelToken,
) -> Result<Vec<ReleaseCandidate>, String> {
    let mut found: Vec<(ReleaseCandidate, bool)> = Vec::new();
    for lucene in id_queries(query) {
        found.extend(releases(&lucene, cancel)?.into_iter().map(|c| (c, true)));
    }

    if let Some(lucene) = text_query(query, true) {
        let mut hits = releases(&lucene, cancel)?;
        let relevant = |hits: &[ReleaseCandidate]| {
            hits.iter().any(|c| {
                tagcore::matching::release_score(
                    &context.cluster,
                    context.file_count,
                    c,
                    &context.settings,
                ) >= RELEVANT
            })
        };
        if !relevant(&hits)
            && query.tracks.is_some()
            && let Some(relaxed) = text_query(query, false)
        {
            hits.extend(releases(&relaxed, cancel)?);
        }
        found.extend(hits.into_iter().map(|c| (c, false)));
    }

    if found.is_empty()
        && query.album.trim().is_empty()
        && let Some(lucene) = recording_query(query)
    {
        found.extend(recordings(&lucene, cancel)?.into_iter().map(|c| (c, false)));
    }
    Ok(rank(found, context, SEARCH_LIMIT as usize))
}

/// Fetches a MusicBrainz release with the editor's metadata preferences.
pub fn fetch_release(mbid: &str, settings: &MetadataSettings) -> Result<Release, String> {
    if !tagcore::mb::is_mbid(mbid) {
        return Err(fl!("tagger-lookup-bad-release-id", id = mbid.to_owned()));
    }
    tagcore::mb::lookup_release(mbid, settings, None).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tagcore::keys;

    fn candidate(id: &str, album: &str, tracks: u32, score: u8) -> ReleaseCandidate {
        let mut metadata = Metadata::new();
        metadata.set(keys::ALBUM, album);
        metadata.set(keys::ALBUMARTIST, "Moderat");
        metadata.set(keys::TOTALTRACKS, tracks.to_string());
        ReleaseCandidate {
            id: ReleaseId {
                source: Source::MusicBrainz,
                id: id.to_owned(),
            },
            search_score: score,
            metadata,
        }
    }

    fn context() -> Context {
        let mut cluster = Metadata::new();
        cluster.set(keys::ALBUM, "II");
        cluster.set(keys::ALBUMARTIST, "Moderat");
        Context {
            cluster,
            file_count: 12,
            settings: MetadataSettings::default(),
        }
    }

    #[test]
    fn identifiers_become_exact_queries() {
        let query = LookupQuery {
            release_id: "https://musicbrainz.org/release/00398749-1816-4c98-8a39-377627740365"
                .into(),
            barcode: " 0 5414939 62631 ".into(),
            catalog_number: "BPC-246".into(),
            ..LookupQuery::default()
        };
        assert_eq!(
            id_queries(&query),
            [
                "reid:00398749-1816-4c98-8a39-377627740365",
                "barcode:0541493962631",
                "catno:\"BPC\\-246\"",
            ]
        );
        let bad = LookupQuery {
            release_id: "not an id".into(),
            ..LookupQuery::default()
        };
        assert!(id_queries(&bad).is_empty());
    }

    #[test]
    fn text_queries_never_search_by_track_count_alone() {
        let query = LookupQuery {
            tracks: Some(12),
            ..LookupQuery::default()
        };
        assert_eq!(text_query(&query, true), None);
        let query = LookupQuery {
            album: "II".into(),
            artist: "Moderat".into(),
            tracks: Some(12),
            ..LookupQuery::default()
        };
        assert_eq!(
            text_query(&query, true).as_deref(),
            Some("release:\"II\" AND artist:\"Moderat\" AND tracks:12")
        );
        assert_eq!(
            text_query(&query, false).as_deref(),
            Some("release:\"II\" AND artist:\"Moderat\"")
        );
    }

    #[test]
    fn a_title_alone_is_a_recording_search() {
        let query = LookupQuery {
            title: "Bad Kingdom".into(),
            ..LookupQuery::default()
        };
        assert_eq!(text_query(&query, true), None);
        assert_eq!(
            recording_query(&query).as_deref(),
            Some("recording:\"Bad Kingdom\"")
        );
        assert!(!query.is_empty());
        assert!(LookupQuery::default().is_empty());
    }

    #[test]
    fn ranking_puts_the_id_match_first_then_the_best_fit() {
        let found = vec![
            (candidate("single", "II (single)", 1, 100), false),
            (candidate("album", "II", 12, 80), false),
            (candidate("exact", "II (deluxe)", 20, 60), true),
            (candidate("album", "II", 12, 80), false),
        ];
        let ranked = rank(found, &context(), 10);
        let ids: Vec<&str> = ranked.iter().map(|c| c.id.id.as_str()).collect();
        assert_eq!(ids, ["exact", "album", "single"], "duplicates are dropped");
        assert!(ranked[0].search_score >= 99);
        assert!(ranked[1].search_score > ranked[2].search_score);
    }
}
