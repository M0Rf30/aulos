// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Choosing one release for a set of files from their AcoustID hits.
//!
//! A fingerprint resolves to recordings, and a recording appears on many
//! releases (the album, singles, compilations, regional editions…). For a
//! cluster the right release is the one most of its files appear on. Ties
//! go to the release most files individually prefer: each file's own
//! `album`, `date` and `totaltracks`, the preferred countries, formats and
//! release types of the settings and AcoustID's own score decide that
//! (`tagcore::matching::best_acoustid_match`), so a single never beats the
//! album a track is already tagged with. Then come releases whose size fits
//! a cluster of several files, the surer AcoustID score and the earliest
//! release.

use super::file::FileId;
use std::cmp::Ordering;
use std::collections::HashSet;
use tagcore::acoustid::{LookupResult, ReleaseRef};
use tagcore::settings::MetadataSettings;
use tagcore::{Metadata, keys};

/// Results below this score are guesses and ignored.
pub const MIN_SCORE: f32 = 0.8;

/// The result to use for a fingerprint: the highest-scoring one that is
/// good enough and maps to at least one recording.
#[must_use]
pub fn best_result(results: &[LookupResult]) -> Option<&LookupResult> {
    results
        .iter()
        .filter(|r| r.score >= MIN_SCORE && !r.recordings.is_empty())
        .max_by(|a, b| a.score.total_cmp(&b.score))
}

/// The release chosen for a cluster.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseChoice {
    /// MusicBrainz release MBID.
    pub release_id: String,
    pub title: String,
    pub date: Option<String>,
    /// Tracks on the release (`totaltracks`), as AcoustID reports them (0 when unknown).
    pub track_count: u32,
    /// The files whose fingerprint appears on the release.
    pub covered: Vec<FileId>,
}

/// One identified file: its tags on disk and what AcoustID answered.
#[derive(Debug, Clone, Copy)]
pub struct Hit<'a> {
    pub file: FileId,
    pub tags: &'a Metadata,
    pub result: &'a LookupResult,
}

struct Candidate<'a> {
    release: &'a ReleaseRef,
    covered: Vec<FileId>,
    /// Files whose best release (by their own tags and the preferences) this is.
    preferred_by: usize,
    score_sum: f32,
}

impl Candidate<'_> {
    fn date(&self) -> Option<&str> {
        self.release.metadata.get(keys::DATE)
    }

    /// The release has as many tracks as there are files. A single file
    /// says nothing about the release's size.
    fn fits(&self, file_count: usize) -> bool {
        file_count > 1 && self.track_count() as usize == file_count
    }

    fn track_count(&self) -> u32 {
        self.release
            .metadata
            .get(keys::TOTALTRACKS)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// Earlier dates first; unknown dates last. `"2013"` < `"2013-08"` < `"2014"`.
fn date_order(a: Option<&str>, b: Option<&str>) -> Ordering {
    fn known(d: Option<&str>) -> Option<&str> {
        d.filter(|d| !d.is_empty())
    }
    match (known(a), known(b)) {
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The release that covers most of the files whose best hit is in `hits`;
/// `file_count` is the number of files that were scanned (hit or not).
/// `None` when no file has a hit with a release.
#[must_use]
pub fn choose_release(
    hits: &[Hit<'_>],
    file_count: usize,
    settings: &MetadataSettings,
) -> Option<ReleaseChoice> {
    let mut candidates: Vec<Candidate<'_>> = Vec::new();
    for hit in hits {
        let Hit { file, tags, result } = *hit;
        let preferred = tagcore::matching::best_acoustid_match(
            tags,
            std::slice::from_ref(result),
            settings,
            0.0,
        )
        .map(|(_, release)| release);
        let mut seen: HashSet<&str> = HashSet::new();
        for release in result.recordings.iter().flat_map(|r| &r.releases) {
            if release.id.is_empty() || !seen.insert(release.id.as_str()) {
                continue;
            }
            let vote = usize::from(preferred.as_deref() == Some(release.id.as_str()));
            match candidates.iter_mut().find(|c| c.release.id == release.id) {
                Some(c) => {
                    c.covered.push(file);
                    c.preferred_by += vote;
                    c.score_sum += result.score;
                }
                None => candidates.push(Candidate {
                    release,
                    covered: vec![file],
                    preferred_by: vote,
                    score_sum: result.score,
                }),
            }
        }
    }

    candidates
        .into_iter()
        .max_by(|a, b| {
            a.covered
                .len()
                .cmp(&b.covered.len())
                .then(a.preferred_by.cmp(&b.preferred_by))
                .then(a.fits(file_count).cmp(&b.fits(file_count)))
                .then(a.score_sum.total_cmp(&b.score_sum))
                // `max_by`: the *better* candidate must compare greater, so
                // an earlier date / smaller id compares greater.
                .then_with(|| date_order(b.date(), a.date()))
                .then_with(|| b.release.id.cmp(&a.release.id))
        })
        .map(|c| ReleaseChoice {
            release_id: c.release.id.clone(),
            title: c
                .release
                .metadata
                .get(keys::ALBUM)
                .unwrap_or_default()
                .to_owned(),
            date: c.date().map(str::to_owned),
            track_count: c.track_count(),
            covered: c.covered,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tagcore::Metadata;
    use tagcore::acoustid::Recording;

    fn release(id: &str, tracks: u32, date: Option<&str>) -> ReleaseRef {
        let mut metadata = Metadata::new();
        metadata.set(keys::ALBUM, format!("Release {id}"));
        metadata.set(keys::TOTALTRACKS, tracks.to_string());
        if let Some(date) = date {
            metadata.set(keys::DATE, date);
        }
        ReleaseRef {
            id: id.into(),
            metadata,
        }
    }

    fn result(score: f32, releases: Vec<ReleaseRef>) -> LookupResult {
        LookupResult {
            acoustid: "acoustid".into(),
            score,
            recordings: vec![Recording {
                id: "rec".into(),
                metadata: Metadata::new(),
                sources: 1,
                releases,
            }],
        }
    }

    /// `choose_release` for files that carry no tags.
    fn pick(hits: &[(FileId, LookupResult)], file_count: usize) -> Option<ReleaseChoice> {
        let tags = Metadata::new();
        pick_tagged(
            &hits
                .iter()
                .map(|(file, result)| (*file, tags.clone(), result.clone()))
                .collect::<Vec<_>>(),
            file_count,
        )
    }

    fn pick_tagged(
        hits: &[(FileId, Metadata, LookupResult)],
        file_count: usize,
    ) -> Option<ReleaseChoice> {
        let hits: Vec<Hit<'_>> = hits
            .iter()
            .map(|(file, tags, result)| Hit {
                file: *file,
                tags,
                result,
            })
            .collect();
        choose_release(&hits, file_count, &MetadataSettings::default())
    }

    #[test]
    fn a_lone_track_keeps_the_album_it_is_tagged_with_not_a_single() {
        // Both releases hold the recording; the file says it is on the album.
        // The single has one track, which used to "fit" a one-file scan.
        let album = release("album", 12, Some("2013"));
        let single = release("single", 1, Some("2012"));
        let mut tags = Metadata::new();
        tags.set(keys::ALBUM, "Release album");
        tags.set(keys::DATE, "2013");
        let hit = (1, tags, result(0.97, vec![single, album]));
        assert_eq!(pick_tagged(&[hit], 1).unwrap().release_id, "album");
    }

    #[test]
    fn the_release_covering_most_files_wins() {
        let album = release("album", 12, Some("2013"));
        let single = release("single", 2, Some("2012"));
        let hits = vec![
            (1, result(0.97, vec![album.clone(), single.clone()])),
            (2, result(0.95, vec![album.clone()])),
            (3, result(0.99, vec![album.clone(), single])),
        ];
        let choice = pick(&hits, 12).unwrap();
        assert_eq!(choice.release_id, "album");
        assert_eq!(choice.title, "Release album");
        assert_eq!(choice.date.as_deref(), Some("2013"));
        assert_eq!(choice.track_count, 12);
        assert_eq!(choice.covered, vec![1, 2, 3]);
    }

    #[test]
    fn a_tie_goes_to_the_release_that_fits_the_file_count() {
        // Both releases cover both files; the deluxe edition has 20 tracks,
        // the standard one 10, and 10 files were scanned.
        let standard = release("standard", 10, Some("2015"));
        let deluxe = release("deluxe", 20, Some("2014"));
        let hits = vec![
            (1, result(0.9, vec![deluxe.clone(), standard.clone()])),
            (2, result(0.9, vec![standard, deluxe])),
        ];
        assert_eq!(pick(&hits, 10).unwrap().release_id, "standard");
        assert_eq!(
            pick(&hits, 20).unwrap().release_id,
            "deluxe",
            "fit is relative to the number of files"
        );
    }

    #[test]
    fn when_files_disagree_the_earlier_release_wins() {
        // Each file lists a different release first, so each prefers another
        // one; nothing else tells them apart.
        let early = release("early", 10, Some("2001"));
        let late = release("late", 10, Some("2005"));
        let hits = vec![
            (1, result(0.9, vec![late.clone(), early.clone()])),
            (2, result(0.9, vec![early, late.clone()])),
        ];
        assert_eq!(pick(&hits, 10).unwrap().release_id, "early");
        let undated = release("undated", 10, None);
        let hits = vec![
            (1, result(0.9, vec![undated.clone(), late.clone()])),
            (2, result(0.9, vec![late, undated])),
        ];
        assert_eq!(pick(&hits, 10).unwrap().release_id, "late");
    }

    #[test]
    fn a_release_listed_twice_for_one_file_counts_once() {
        let album = release("album", 10, None);
        let mut r = result(0.9, vec![album.clone()]);
        r.recordings.push(Recording {
            id: "rec2".into(),
            metadata: Metadata::new(),
            sources: 1,
            releases: vec![album],
        });
        let choice = pick(&[(1, r)], 10).unwrap();
        assert_eq!(choice.covered, vec![1]);
    }

    #[test]
    fn no_hits_no_release() {
        assert!(pick(&[], 5).is_none());
        let no_releases = result(0.99, vec![]);
        assert!(pick(&[(1, no_releases)], 5).is_none());
    }

    #[test]
    fn best_result_ignores_weak_matches_and_empty_ones() {
        let strong = result(0.93, vec![release("a", 1, None)]);
        let weak = result(0.4, vec![release("b", 1, None)]);
        let empty = LookupResult {
            acoustid: "e".into(),
            score: 0.99,
            recordings: vec![],
        };
        let results = vec![weak.clone(), empty, strong.clone()];
        assert_eq!(best_result(&results), Some(&strong));
        assert_eq!(best_result(&[weak]), None);
        assert_eq!(best_result(&[]), None);
    }
}
