// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! MusicBrainz ids of a listen, read from the audio file's tags.
//!
//! The ids make a listen match the exact recording on ListenBrainz (and
//! Last.fm) instead of guessing from names. Reading the tags opens the file,
//! so it happens on the scrobbler thread, once per track.

use super::ScrobbleTrack;
use std::path::{Path, PathBuf};
use tagcore::{Metadata, keys};

/// The MusicBrainz ids a file's tags hold.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Ids {
    recording: String,
    release: String,
    artists: Vec<String>,
}

impl Ids {
    /// The valid ids among `tags`; malformed ones are left out.
    pub(super) fn from_tags(tags: &Metadata) -> Self {
        let one = |key: &str| {
            tags.get(key)
                .map(str::trim)
                .filter(|id| tagcore::mb::is_mbid(id))
                .map(str::to_ascii_lowercase)
                .unwrap_or_default()
        };
        Self {
            recording: one(keys::MUSICBRAINZ_RECORDINGID),
            release: one(keys::MUSICBRAINZ_ALBUMID),
            artists: tags
                .get_all(keys::MUSICBRAINZ_ARTISTID)
                .iter()
                .map(|id| id.trim())
                .filter(|id| tagcore::mb::is_mbid(id))
                .map(str::to_ascii_lowercase)
                .collect(),
        }
    }

    fn apply(&self, track: &mut ScrobbleTrack) {
        track.recording_mbid.clone_from(&self.recording);
        track.release_mbid.clone_from(&self.release);
        track.artist_mbids.clone_from(&self.artists);
    }
}

/// The ids of the file read last: a track is announced as now playing and
/// scrobbled with the same file.
#[derive(Default)]
pub(super) struct Cache {
    last: Option<(PathBuf, Ids)>,
}

impl Cache {
    /// Puts the ids of `file` on `track`; a file that cannot be read leaves
    /// the listen to be matched by name.
    pub(super) fn fill(&mut self, track: &mut ScrobbleTrack, file: Option<&Path>) {
        let Some(file) = file else { return };
        if let Some((path, ids)) = &self.last
            && path == file
        {
            ids.apply(track);
            return;
        }
        let ids = match tagcore::file::load(file) {
            Ok(loaded) => Ids::from_tags(&loaded.metadata),
            Err(e) => {
                tracing::debug!("No MusicBrainz ids from {}: {e}", file.display());
                Ids::default()
            }
        };
        ids.apply(track);
        self.last = Some((file.to_path_buf(), ids));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REC: &str = "8f3471b5-7e6a-48da-86a9-c1c07a0f47ae";
    const ART: &str = "5441C29D-3602-4898-B1A1-B77FA23B8E50";

    #[test]
    fn only_well_formed_ids_are_kept_and_normalised() {
        let mut tags = Metadata::new();
        tags.set(keys::MUSICBRAINZ_RECORDINGID, format!(" {REC} "));
        tags.set(keys::MUSICBRAINZ_ALBUMID, "not-an-id");
        tags.set(keys::MUSICBRAINZ_ARTISTID, ART);
        let ids = Ids::from_tags(&tags);
        assert_eq!(ids.recording, REC);
        assert_eq!(ids.release, "");
        assert_eq!(ids.artists, [ART.to_ascii_lowercase()]);

        let mut track = ScrobbleTrack::default();
        ids.apply(&mut track);
        assert_eq!(track.recording_mbid, REC);
        assert_eq!(track.artist_mbids.len(), 1);
    }
}
