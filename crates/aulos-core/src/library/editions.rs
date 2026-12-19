// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Telling the editions of an album apart.
//!
//! Two rips of the same album (a 1987 CD and its 2019 remaster) carry the same
//! album and artist tags, so grouping by those alone merges them into one
//! album with every track twice. They sit in different folders, though, and
//! their track numbers collide: that is what marks them as separate releases,
//! as opposed to one album spread over folders (`CD1`/`CD2`, or parts that
//! number their tracks on from each other), which stays one.
//!
//! The split happens when albums are built from the database rows: nothing is
//! stored, and an album with no such evidence is grouped exactly as before.

use super::Track;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

/// Folders found to hold one release: they, their track numbers and tracks.
type Edition = (Vec<PathBuf>, HashSet<(u32, u32)>, Vec<Track>);

/// Splits the tracks of one album (same name and album artist) into its
/// editions: `(label, tracks)`, the label being the folder the edition lives
/// in (empty when the album is a single edition, which is the usual case).
/// The order of the tracks is kept within each edition.
#[must_use]
pub fn split(tracks: Vec<Track>) -> Vec<(String, Vec<Track>)> {
    let mut releases: BTreeMap<PathBuf, Vec<Track>> = BTreeMap::new();
    for track in tracks {
        releases
            .entry(release_dir(&track.path))
            .or_default()
            .push(track);
    }
    if releases.len() < 2 {
        return releases
            .into_values()
            .map(|tracks| (String::new(), tracks))
            .collect();
    }

    // Folders that share a track number cannot hold the same release.
    let mut editions: Vec<Edition> = Vec::new();
    for (dir, tracks) in releases {
        let numbers: HashSet<(u32, u32)> = tracks
            .iter()
            .filter(|t| t.track_number > 0)
            .map(|t| (t.disc_number, t.track_number))
            .collect();
        match editions
            .iter_mut()
            .find(|(_, taken, _)| taken.is_disjoint(&numbers))
        {
            Some((dirs, taken, all)) => {
                dirs.push(dir);
                taken.extend(numbers);
                all.extend(tracks);
            }
            None => editions.push((vec![dir], numbers, tracks)),
        }
    }
    if editions.len() == 1 {
        return editions
            .into_iter()
            .map(|(_, _, tracks)| (String::new(), tracks))
            .collect();
    }
    let dirs: Vec<&Path> = editions
        .iter()
        .map(|(dirs, ..)| dirs[0].as_path())
        .collect();
    let labels: Vec<String> = dirs.iter().map(|dir| label(dir, &dirs)).collect();
    editions
        .into_iter()
        .zip(labels)
        .map(|((_, _, mut tracks), label)| {
            tracks.sort_by(Track::disc_track_order);
            (label, tracks)
        })
        .collect()
}

/// The folder a file's release lives in: its own, or the one holding the
/// `CD1`/`Disc 2` folders it is in.
fn release_dir(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new(""));
    if is_disc_folder(dir) {
        dir.parent().unwrap_or(dir).to_path_buf()
    } else {
        dir.to_path_buf()
    }
}

fn is_disc_folder(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let name = name.trim().to_lowercase();
    ["cd", "disc", "disk", "dvd"].iter().any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|rest| {
            let rest = rest.trim_start_matches([' ', '.', '_', '-']);
            rest.chars().next().is_some_and(|c| c.is_ascii_digit())
        })
    })
}

/// The folder's name, with its parent's when another edition's folder has the
/// same name.
fn label(dir: &Path, all: &[&Path]) -> String {
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let own = name(dir);
    if all.iter().filter(|other| name(other) == own).count() < 2 {
        return own;
    }
    match dir.parent() {
        Some(parent) => format!("{}/{own}", name(parent)),
        None => own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    fn at(path: &str, disc: u32, number: u32) -> Track {
        Track {
            id: 0,
            path: path.into(),
            title: String::new(),
            artist: "Artist".into(),
            album_artist: "Artist".into(),
            album: "Album".into(),
            genre: String::new(),
            track_number: number,
            disc_number: disc,
            year: 2000,
            duration: Duration::from_secs(60),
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
        }
    }

    fn labels(split: &[(String, Vec<Track>)]) -> Vec<&str> {
        split.iter().map(|(l, _)| l.as_str()).collect()
    }

    #[test]
    fn colliding_track_numbers_in_two_folders_make_two_editions() {
        let tracks = vec![
            at("/m/Abbey Road (1987)/01.flac", 1, 1),
            at("/m/Abbey Road (1987)/02.flac", 1, 2),
            at("/m/Abbey Road (2019)/01.flac", 1, 1),
            at("/m/Abbey Road (2019)/02.flac", 1, 2),
        ];
        let editions = split(tracks);
        assert_eq!(
            labels(&editions),
            ["Abbey Road (1987)", "Abbey Road (2019)"]
        );
        assert!(editions.iter().all(|(_, tracks)| tracks.len() == 2));
    }

    #[test]
    fn an_album_in_one_folder_or_without_collisions_stays_whole() {
        let one = split(vec![at("/m/a/01.flac", 1, 1), at("/m/a/02.flac", 1, 2)]);
        assert_eq!(labels(&one), [""]);
        // Parts numbered on from each other are one album.
        let parts = split(vec![
            at("/m/a/part 1/01.flac", 1, 1),
            at("/m/a/part 2/02.flac", 1, 2),
        ]);
        assert_eq!(labels(&parts), [""]);
        assert_eq!(parts[0].1.len(), 2);
    }

    #[test]
    fn disc_folders_are_one_release_even_without_disc_tags() {
        let tracks = vec![
            at("/m/Album/CD1/01.flac", 0, 1),
            at("/m/Album/CD2/01.flac", 0, 1),
            at("/m/Album/Disc 3/01.flac", 0, 1),
        ];
        let editions = split(tracks);
        assert_eq!(editions.len(), 1);
        assert_eq!(editions[0].1.len(), 3);
    }

    #[test]
    fn editions_of_a_disc_folder_layout_are_told_apart_by_their_release_folder() {
        let tracks = vec![
            at("/m/Album/CD1/01.flac", 1, 1),
            at("/m/Album/CD2/01.flac", 2, 1),
            at("/m/Album (Remaster)/CD1/01.flac", 1, 1),
            at("/m/Album (Remaster)/CD2/01.flac", 2, 1),
        ];
        let editions = split(tracks);
        assert_eq!(labels(&editions), ["Album", "Album (Remaster)"]);
    }

    #[test]
    fn equal_folder_names_are_told_apart_by_their_parent() {
        let tracks = vec![
            at("/m/Rips/Album/01.flac", 1, 1),
            at("/m/Store/Album/01.flac", 1, 1),
        ];
        let editions = split(tracks);
        assert_eq!(labels(&editions), ["Rips/Album", "Store/Album"]);
    }
}
