// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Picard-style clusters: loaded files grouped by album artist and album.
//!
//! Clusters are derived from the tags *on disk* (`TagFile::original`), not
//! from the edited ones, so a file doesn't jump between groups while its
//! album field is being typed; after a save the new tags become the on-disk
//! ones and the files regroup.

use super::file::{FileId, TagFile};
use std::collections::HashMap;
use tagcore::metadata::split_position;
use tagcore::{Metadata, keys};

/// What makes two files part of one album: the normalised album artist (empty
/// when the group has none) and album. An empty album means "unclustered".
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClusterKey {
    album_artist: String,
    album: String,
}

/// Lowercase, trimmed, whitespace collapsed.
fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `tagcore::cluster` names a group of files with different track artists
/// and no album artist after this.
const VARIOUS_ARTISTS: &str = "various artists";

impl ClusterKey {
    fn new(artist: &str, album: &str) -> Self {
        Self {
            album_artist: normalize(artist),
            album: normalize(album),
        }
    }

    /// The key of files no album could be derived for.
    #[must_use]
    pub fn unclustered() -> Self {
        Self {
            album_artist: String::new(),
            album: String::new(),
        }
    }

    #[must_use]
    pub fn is_unclustered(&self) -> bool {
        self.album.is_empty()
    }
}

/// One group of files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cluster {
    pub key: ClusterKey,
    /// The album name as most files write it (empty when unclustered).
    pub album: String,
    /// The album artist, or the common track artist; left empty for the view
    /// to localise as "Various Artists" when `various` is set.
    pub artist: String,
    /// The files carry no album artist and several different track artists.
    pub various: bool,
    /// Files in disc, track, file-name order.
    pub files: Vec<FileId>,
}

fn number(tags: &Metadata, key: &str) -> u32 {
    tags.get(key).and_then(|v| split_position(v).0).unwrap_or(0)
}

/// Two album titles or album artists are the same when their similarity
/// reaches this (the threshold `tagcore::cluster` uses).
const SIMILARITY: f32 = 0.85;

/// What decides whether a file joins a group: the album (the parent
/// directory's name stands in for a missing one) and the album artist when
/// the file states one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Identity {
    album: String,
    album_artist: Option<String>,
}

/// A string and a cheap summary of it that bounds how similar it can be to
/// another one, so most pairs are rejected without computing a similarity.
#[derive(Debug, Clone)]
struct Text {
    raw: String,
    /// Counts of `a-z`, `0-9` and everything else alphanumeric.
    histogram: [u16; 37],
    /// Alphanumeric characters.
    len: u16,
    /// Characters outside ASCII, which the similarity folds (accents, …).
    non_ascii: u16,
}

impl Text {
    fn new(raw: &str) -> Self {
        let mut histogram = [0u16; 37];
        let (mut len, mut non_ascii) = (0u16, 0u16);
        for c in raw.chars().filter(|c| c.is_alphanumeric()) {
            len = len.saturating_add(1);
            let bin = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as usize - 'a' as usize,
                c @ '0'..='9' => 26 + (c as usize - '0' as usize),
                _ => {
                    non_ascii = non_ascii.saturating_add(1);
                    36
                }
            };
            histogram[bin] = histogram[bin].saturating_add(1);
        }
        Self {
            raw: raw.to_owned(),
            histogram,
            len,
            non_ascii,
        }
    }

    /// Whether `self` is similar enough to `other`. An edit changes two
    /// histogram bins by one at most, so the histograms bound the edit
    /// distance from below; only pairs that pass are really compared.
    fn similar(&self, other: &Self) -> bool {
        let longest = u32::from(self.len.max(other.len));
        let apart: u32 = self
            .histogram
            .iter()
            .zip(&other.histogram)
            .map(|(a, b)| u32::from(a.abs_diff(*b)))
            .sum();
        let folded = 2 * u32::from(self.non_ascii + other.non_ascii);
        // distance <= (1 - SIMILARITY) * longest, plus slack for the
        // separators the similarity counts and the folding it does.
        let allowed_distance = longest * 15 / 100 + 2;
        if apart > 2 * allowed_distance + folded {
            return false;
        }
        tagcore::matching::string_similarity(&self.raw, &other.raw) >= SIMILARITY
    }
}

/// A file as a group remembers it: enough to order the group's files.
#[derive(Debug, Clone)]
struct Member {
    id: FileId,
    disc: u32,
    track: u32,
    path: std::path::PathBuf,
}

/// Counts values by their normalised form and remembers the first spelling,
/// to name a group after what most of its files say.
#[derive(Debug, Clone, Default)]
struct Tally {
    index: HashMap<String, usize>,
    /// `(first spelling, count)` in order of first appearance.
    items: Vec<(String, usize)>,
}

impl Tally {
    fn add(&mut self, value: &str) {
        let key = normalize(value);
        match self.index.get(&key) {
            Some(&i) => self.items[i].1 += 1,
            None => {
                self.index.insert(key, self.items.len());
                self.items.push((value.to_owned(), 1));
            }
        }
    }

    /// The most frequent spelling; ties go to the one seen first.
    fn best(&self) -> Option<&str> {
        let mut best: Option<&(String, usize)> = None;
        for item in &self.items {
            if best.is_none_or(|b| item.1 > b.1) {
                best = Some(item);
            }
        }
        best.map(|b| b.0.as_str())
    }

    fn distinct(&self) -> usize {
        self.items.len()
    }
}

#[derive(Debug, Clone)]
struct Group {
    members: Vec<Member>,
    /// The distinct identities of the members, with their summaries.
    identities: Vec<(Text, Option<Text>)>,
    albums: Tally,
    album_artists: Tally,
    artists: Tally,
    /// The cluster as last computed; `None` after the group changed.
    cluster: Option<Cluster>,
}

impl Group {
    /// Whether a file with this identity belongs to the group: the same as
    /// some member's, album artists only separating groups when both sides
    /// state one (track artists never do: compilations).
    fn accepts(&self, album: &Text, album_artist: Option<&Text>) -> bool {
        self.identities.iter().any(|(a, aa)| {
            let artist_ok = match (aa, album_artist) {
                (Some(x), Some(y)) => x.similar(y),
                _ => true,
            };
            artist_ok && a.similar(album)
        })
    }

    fn cluster(&mut self) -> &Cluster {
        if self.cluster.is_none() {
            let album = self.albums.best().unwrap_or_default().to_owned();
            let artist = self
                .album_artists
                .best()
                .or_else(|| {
                    if self.artists.distinct() > 1 {
                        Some("Various Artists")
                    } else {
                        self.artists.best()
                    }
                })
                .unwrap_or_default()
                .to_owned();
            let various = normalize(&artist) == VARIOUS_ARTISTS;
            let artist = if various { String::new() } else { artist };
            let mut members = self.members.clone();
            members.sort_by(|a, b| {
                a.disc
                    .cmp(&b.disc)
                    .then(a.track.cmp(&b.track))
                    .then_with(|| a.path.cmp(&b.path))
            });
            self.cluster = Some(Cluster {
                key: ClusterKey::new(&artist, &album),
                album,
                artist,
                various,
                files: members.iter().map(|m| m.id).collect(),
            });
        }
        self.cluster.as_ref().expect("computed above")
    }
}

/// Picard-style clusters of the loaded files, built one file at a time.
///
/// Adding a file costs a hash lookup when its album was seen already and a
/// comparison against the distinct albums of the other groups otherwise, so
/// loading a library in chunks does not redo the work of the earlier chunks.
/// Files join the first group that accepts them, in the order they were
/// added, exactly as `tagcore::cluster::cluster` does for a whole slice.
#[derive(Debug, Default)]
pub struct ClusterIndex {
    groups: Vec<Group>,
    /// Identities seen so far and the group they went to.
    seen: HashMap<Identity, usize>,
    /// Files with neither album nor directory.
    unclustered: Vec<Member>,
    /// The sorted clusters; `None` after a change.
    snapshot: Option<Vec<Cluster>>,
}

impl ClusterIndex {
    /// The index of `files`, added in order.
    #[must_use]
    pub fn build<'a>(files: impl IntoIterator<Item = &'a TagFile>) -> Self {
        let mut index = Self::default();
        for file in files {
            index.add(file);
        }
        index
    }

    /// Adds `file`, grouped by its on-disk tags.
    pub fn add(&mut self, file: &TagFile) {
        self.snapshot = None;
        let member = Member {
            id: file.id,
            disc: number(&file.original, keys::DISCNUMBER),
            track: number(&file.original, keys::TRACKNUMBER),
            path: file.path.clone(),
        };
        let album = file
            .original
            .get(keys::ALBUM)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| {
                file.directory()
                    .and_then(|d| d.to_str())
                    .map(last_component)
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
            });
        let Some(album) = album else {
            self.unclustered.push(member);
            return;
        };
        let album_artist = file.original.get(keys::ALBUMARTIST);
        let identity = Identity {
            album: normalize(album),
            album_artist: album_artist.map(normalize),
        };
        let group = match self.seen.get(&identity) {
            Some(&group) => group,
            None => {
                let (album_text, artist_text) = (Text::new(album), album_artist.map(Text::new));
                let found = self
                    .groups
                    .iter()
                    .position(|g| g.accepts(&album_text, artist_text.as_ref()));
                let group = found.unwrap_or_else(|| {
                    self.groups.push(Group {
                        members: Vec::new(),
                        identities: Vec::new(),
                        albums: Tally::default(),
                        album_artists: Tally::default(),
                        artists: Tally::default(),
                        cluster: None,
                    });
                    self.groups.len() - 1
                });
                self.groups[group]
                    .identities
                    .push((album_text, artist_text));
                self.seen.insert(identity, group);
                group
            }
        };
        let group = &mut self.groups[group];
        group.cluster = None;
        group.members.push(member);
        group.albums.add(album);
        if let Some(artist) = album_artist {
            group.album_artists.add(artist);
        }
        if let Some(artist) = file.original.get(keys::ARTIST) {
            group.artists.add(artist);
        }
    }

    /// The clusters: albums alphabetically by artist then title, the files no
    /// group could be made for last. Only the groups that changed since the
    /// last call are recomputed.
    pub fn clusters(&mut self) -> &[Cluster] {
        if self.snapshot.is_none() {
            let mut clusters: Vec<(Cluster, FileId)> = self
                .groups
                .iter_mut()
                .map(|g| {
                    let first = g.members.first().map_or(0, |m| m.id);
                    (g.cluster().clone(), first)
                })
                .collect();
            clusters.sort_by_cached_key(|(c, first)| {
                let artist = if c.various {
                    "various artists".to_owned()
                } else {
                    c.artist.to_lowercase()
                };
                (artist, c.album.to_lowercase(), *first)
            });
            let mut clusters: Vec<Cluster> = clusters.into_iter().map(|(c, _)| c).collect();
            if !self.unclustered.is_empty() {
                let mut rest = self.unclustered.clone();
                rest.sort_by(|a, b| {
                    a.disc
                        .cmp(&b.disc)
                        .then(a.track.cmp(&b.track))
                        .then_with(|| a.path.cmp(&b.path))
                });
                clusters.push(Cluster {
                    key: ClusterKey::unclustered(),
                    album: String::new(),
                    artist: String::new(),
                    various: false,
                    files: rest.iter().map(|m| m.id).collect(),
                });
            }
            self.snapshot = Some(clusters);
        }
        self.snapshot.as_deref().unwrap_or_default()
    }
}

/// The last component of a directory path.
fn last_component(dir: &str) -> &str {
    dir.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

/// Groups `files` into clusters (see [`ClusterIndex`]).
#[must_use]
pub fn group(files: &[TagFile]) -> Vec<Cluster> {
    ClusterIndex::build(files).clusters().to_vec()
}

#[cfg(test)]
mod tests {
    use super::super::file::testing::*;
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn groups_by_album_artist_and_album_ignoring_case_and_spacing() {
        let files = vec![
            track(1, "Moderat", "II", 2, "Bad Kingdom"),
            track(2, "moderat ", "ii", 1, "Versions"),
            track(3, "Moderat", "Moderat", 1, "Bad Kingdom"),
            track(4, "Other", "II", 1, "Different artist, same album"),
        ];
        let clusters = group(&files);
        assert_eq!(clusters.len(), 3);
        let ii = clusters
            .iter()
            .find(|c| {
                c.album.eq_ignore_ascii_case("ii") && c.artist.eq_ignore_ascii_case("moderat")
            })
            .unwrap();
        assert_eq!(ii.files, vec![2, 1], "ordered by track number");
    }

    #[test]
    fn albums_are_sorted_by_artist_then_title() {
        let files = vec![
            track(1, "Zed", "A", 1, "x"),
            track(2, "Abe", "B", 1, "y"),
            track(3, "Abe", "A", 1, "z"),
        ];
        let order: Vec<(String, String)> = group(&files)
            .into_iter()
            .map(|c| (c.artist, c.album))
            .collect();
        assert_eq!(
            order,
            vec![
                ("Abe".to_owned(), "A".to_owned()),
                ("Abe".to_owned(), "B".to_owned()),
                ("Zed".to_owned(), "A".to_owned()),
            ]
        );
    }

    #[test]
    fn files_without_an_album_cluster_by_their_directory() {
        let files = vec![
            file(1, &[(keys::TITLE, "a"), (keys::ARTIST, "X")]),
            file(2, &[(keys::TITLE, "b"), (keys::ARTIST, "X")]),
        ];
        let clusters = group(&files);
        assert_eq!(clusters.len(), 1);
        assert!(!clusters[0].key.is_unclustered());
        assert_eq!(clusters[0].album, "music");
        assert_eq!(clusters[0].artist, "X");
        assert_eq!(clusters[0].files.len(), 2);
    }

    #[test]
    fn files_with_neither_album_nor_directory_are_unclustered_last() {
        let mut loose = file(1, &[(keys::TITLE, "Loose")]);
        loose.path = PathBuf::from("loose.flac");
        let files = vec![loose, track(2, "Abe", "A", 1, "z")];
        let clusters = group(&files);
        assert_eq!(clusters.len(), 2);
        assert!(!clusters[0].key.is_unclustered());
        assert!(clusters[1].key.is_unclustered());
        assert_eq!(clusters[1].files, vec![1]);
    }

    #[test]
    fn multi_disc_albums_sort_by_disc_then_track() {
        let mut a = track(1, "A", "Box", 1, "d2t1");
        a.original.set(keys::DISCNUMBER, "2/2");
        let mut b = track(2, "A", "Box", 2, "d1t2");
        b.original.set(keys::DISCNUMBER, "1/2");
        let mut c = track(3, "A", "Box", 1, "d1t1");
        c.original.set(keys::DISCNUMBER, "1/2");
        let clusters = group(&[a, b, c]);
        assert_eq!(clusters[0].files, vec![3, 2, 1]);
    }

    #[test]
    fn albums_without_album_artist_cluster_by_album_and_report_various_artists() {
        let mut a = file(1, &[(keys::ALBUM, "Mix"), (keys::ARTIST, "One")]);
        let mut b = file(2, &[(keys::ALBUM, "Mix"), (keys::ARTIST, "Two")]);
        a.edited = a.original.clone();
        b.edited = b.original.clone();
        let clusters = group(&[a, b]);
        assert_eq!(clusters.len(), 1);
        assert!(clusters[0].various);
        assert!(clusters[0].artist.is_empty());
    }

    /// Files of assorted albums whose titles differ by case, accents,
    /// punctuation and typos, plus compilations and untagged files.
    fn assorted() -> Vec<TagFile> {
        let albums = [
            ("Moderat", "II"),
            ("moderat", "ii"),
            ("Beyoncé", "Lemonade"),
            ("Beyonce", "Lemonade "),
            ("Pink Floyd", "The Dark Side of the Moon"),
            ("Pink Floyd", "The Dark Side Of The Moon!"),
            ("Pink Floyd", "The Wall"),
            ("Daft Punk", "Random Access Memories"),
            ("Daft Punk", "Random Acess Memories"),
            ("Other", "Random Access Memories"),
        ];
        let mut files = Vec::new();
        for (i, (artist, album)) in albums.iter().enumerate() {
            for t in 1..=3u32 {
                let id = (i as u64) * 10 + u64::from(t);
                files.push(track(id, artist, album, t, "x"));
            }
        }
        let mut mix1 = file(900, &[(keys::ALBUM, "Mix"), (keys::ARTIST, "One")]);
        let mut mix2 = file(901, &[(keys::ALBUM, "Mix"), (keys::ARTIST, "Two")]);
        mix1.path = PathBuf::from("/a/900.flac");
        mix2.path = PathBuf::from("/a/901.flac");
        files.push(mix1);
        files.push(mix2);
        let mut loose = file(902, &[(keys::TITLE, "Loose")]);
        loose.path = PathBuf::from("loose.flac");
        files.push(loose);
        files
    }

    fn partition(clusters: &[Cluster]) -> Vec<Vec<FileId>> {
        let mut sets: Vec<Vec<FileId>> = clusters
            .iter()
            .map(|c| {
                let mut ids = c.files.clone();
                ids.sort_unstable();
                ids
            })
            .collect();
        sets.sort();
        sets
    }

    #[test]
    fn grouping_matches_tagcores_clustering() {
        let files = assorted();
        let tags: Vec<&Metadata> = files.iter().map(|f| &f.original).collect();
        let dirs: Vec<Option<&str>> = files
            .iter()
            .map(|f| f.directory().and_then(|d| d.to_str()))
            .collect();
        let mut expected: Vec<Vec<FileId>> = tagcore::cluster::cluster(&tags, &dirs)
            .into_iter()
            .map(|g| {
                let mut ids: Vec<FileId> = g.members.iter().map(|&i| files[i].id).collect();
                ids.sort_unstable();
                ids
            })
            .collect();
        expected.sort();
        let ours = group(&files);
        let mut ours: Vec<Vec<FileId>> = partition(&ours);
        // Untagged files without a directory are the trailing "unclustered".
        let loose = ours.iter().position(|ids| ids == &[902]).unwrap();
        ours.remove(loose);
        assert_eq!(ours, expected);
    }

    #[test]
    fn adding_files_chunk_by_chunk_groups_like_adding_them_at_once() {
        let files = assorted();
        let whole = group(&files);
        let mut index = ClusterIndex::default();
        for chunk in files.chunks(4) {
            for f in chunk {
                index.add(f);
            }
            // Reading the clusters between chunks changes nothing.
            let _ = index.clusters();
        }
        assert_eq!(index.clusters(), whole.as_slice());
    }

    #[test]
    fn many_albums_in_small_chunks_stay_fast() {
        // 3000 files over 300 distinct albums, loaded 16 at a time: the
        // earlier clustering redid all pairwise comparisons per chunk.
        let started = std::time::Instant::now();
        let mut index = ClusterIndex::default();
        let mut all = Vec::new();
        let mut seed = 12345u64;
        let mut name = move || -> String {
            (0..12)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    char::from(b'a' + ((seed >> 33) % 26) as u8)
                })
                .collect()
        };
        for album in 0..300u64 {
            let title = name();
            for t in 1..=10u32 {
                let id = album * 10 + u64::from(t);
                all.push(track(id, &format!("Artist {}", album % 40), &title, t, "x"));
            }
        }
        for chunk in all.chunks(16) {
            for f in chunk {
                index.add(f);
            }
            let _ = index.clusters();
        }
        assert_eq!(index.clusters().len(), 300);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "clustering 3000 files took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn clusters_ignore_unsaved_edits() {
        let mut f = track(1, "A", "Old", 1, "t");
        f.edited.set(keys::ALBUM, "New");
        let clusters = group(&[f]);
        assert_eq!(clusters[0].album, "Old");
    }
}
