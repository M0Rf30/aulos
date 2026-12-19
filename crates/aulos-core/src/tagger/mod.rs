// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The tag editor's model: everything that is not widgets or I/O.
//!
//! The editor works on a set of loaded files ([`TagFile`]), each with the
//! tags it had on disk (`original`) and the tags the user is building
//! (`edited`). This module owns the rules that decide what the editor shows
//! and writes — Picard-style clusters, the field table over a multi-file
//! selection, merging a MusicBrainz release onto the existing tags, picking
//! a release from AcoustID hits, per-file save status — as plain, testable
//! data and functions. The I/O (reading, writing, MusicBrainz, AcoustID) lives
//! in [`work`] as futures resolving to [`TaggerEvent`]s; the UI runs them,
//! feeds the events back through [`TaggerState`] and renders it.

pub mod batch;
pub mod cancel;
pub mod cluster;
pub mod cover;
pub mod disk;
pub mod edit;
pub mod facts;
pub mod file;
pub mod jobs;
pub mod labels;
pub mod lookup;
pub mod message;
pub mod naming;
pub mod pick;
pub mod release;
pub mod settings;
pub mod state;
pub mod thumbs;
pub mod undo;
pub mod work;

pub use cancel::CancelToken;
pub use cluster::{Cluster, ClusterKey};
pub use disk::{DiskStamp, SaveError, SaveSpec, SavedFile};
pub use edit::{FieldRow, FieldValue, PictureRow};
pub use facts::Facts;
pub use file::{AcoustIdHit, FileId, FileStatus, SubmissionState, TagFile, TrackAssignment};
pub use message::{TaggerEvent, TaggerMessage};
pub use settings::TaggerSettings;
pub use state::{
    AddFieldDraft, AddFieldError, Confirm, CoverSource, EditPreview, FieldChange, LoadRequest,
    LoadedFile, LookupSource, LookupState, MatchField, Notice, Remote, RenameJob, RenameSummary,
    SaveJob, SaveMode, SaveSummary, ScanFileResult, ScanPhase, ScanStart, ScanState, ScanStep,
    SeedFile, SubmitJob, SubmitResult, SubmitStart, TaggerState, VersionsRequest,
};
pub use tagcore::keys;
pub use tagcore::release::Source;
pub use tagcore::{ImageType, settings::MetadataSettings};

use crate::library::Track;

/// Keyring entry holding the user's own AcoustID API key (needed to submit
/// fingerprints). The application key lives in `Config::acoustid_api_key`.
pub const ACOUSTID_USER_KEY_ENTRY: &str = "acoustid-user-key";

/// Keyring entry holding the user's Discogs personal access token (searching
/// Discogs needs one; reading a release does not, but a token lifts the rate
/// limit and unlocks the full-size images).
pub const DISCOGS_TOKEN_ENTRY: &str = "discogs-token";

/// Where users get an AcoustID application key.
pub const ACOUSTID_NEW_APPLICATION_URL: &str = "https://acoustid.org/new-application";
/// Where users find their personal AcoustID API key.
pub const ACOUSTID_USER_KEY_URL: &str = "https://acoustid.org/api-key";

/// What a library context-menu entry asks the tag editor to do once the
/// tracks it was opened on are loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagAction {
    /// "Edit tags…": just load and select the files.
    Edit,
    /// "Look up on MusicBrainz": load, then search releases for the cluster.
    LookUp,
    /// "Scan with AcoustID": load, then fingerprint and identify the files.
    AcoustId,
}

/// The file extensions the tag editor's file picker offers: audio only.
pub fn audio_extensions() -> impl Iterator<Item = &'static str> {
    playcore::format::SCAN_EXTENSIONS
        .iter()
        .copied()
        .filter(|e| !playcore::format::VIDEO_CONTAINER_EXTENSIONS.contains(e))
}

/// Whether this build can write tags at all: not in a browser, where there
/// are no files to rewrite. On Android a file the platform will not let the
/// app change is listed read-only when it is loaded.
#[must_use]
pub const fn saving_supported() -> bool {
    cfg!(not(target_arch = "wasm32"))
}

/// Whether `track` is a file Aulos can edit tags of: a file of the local
/// library (MPD and Subsonic tracks live on servers) on a platform that can
/// write files.
#[must_use]
pub fn is_taggable(track: &Track) -> bool {
    saving_supported() && track.provider_id.as_ref() == "local"
}

/// The editable (local-file) tracks of `tracks`, cloned for the tag editor.
#[must_use]
pub fn taggable_tracks(tracks: &[Track]) -> Vec<Track> {
    tracks
        .iter()
        .filter(|track| is_taggable(track))
        .cloned()
        .collect()
}
