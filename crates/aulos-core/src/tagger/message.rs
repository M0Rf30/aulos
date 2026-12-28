// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The two message families of the tag editor page, dispatched from
//! `app::update` like the Convert page's: [`TaggerMessage`] for what the
//! user does, [`TaggerEvent`] for results of work the page started.

use super::batch::BatchOp;
use super::cluster::ClusterKey;
use super::cover::Covers;
use super::disk::{SaveError, SavedFile};
use super::file::FileId;
use super::naming::{FilenamePattern, MoveOutcome, RenameOptions};
use super::state::{LoadedFile, ScanFileResult, SubmitResult};
use std::path::PathBuf;
use tagcore::mb::ReleaseVersion;
use tagcore::naming::Script;
use tagcore::release::Source;
use tagcore::{CoverImage, ImageType, Release, ReleaseCandidate};

/// Direct UI actions, emitted by `views::tagger`.
#[derive(Debug, Clone)]
pub enum TaggerMessage {
    // --- Files ---
    /// "Add files…": opens the file picker.
    AddFiles,
    /// "Add folder…": opens the folder picker; its audio files are added.
    AddFolder,
    /// Select only this file.
    SelectFile(FileId),
    /// Add the file to the selection, or remove it.
    ToggleFile(FileId),
    /// Select exactly the files of a cluster.
    SelectCluster(ClusterKey),
    /// Add a cluster to the selection, or remove it when it is all selected.
    ToggleCluster(ClusterKey),
    SelectAll,
    ClearSelection,
    /// Stop reading the files being added (those already read stay).
    CancelLoad,
    /// Remove the selected files (asks first when they have unsaved edits).
    RemoveSelected,
    /// Remove every file (asks first when some have unsaved edits).
    ClearAll,
    /// Answer "discard unsaved edits?" with yes.
    ConfirmDiscard,
    /// Answer it with no.
    CancelDiscard,

    // --- Metadata table (applies to the selection) ---
    /// Text typed into the box of a field.
    EditField {
        key: String,
        text: String,
    },
    /// Put a field back to what is on disk.
    RevertField(String),
    /// Remove a field.
    DeleteField(String),
    /// A well-known field was chosen in the "add field" dropdown (index into
    /// `KNOWN_KEYS`).
    AddFieldKnown(usize),
    /// The custom field name of the "add field" form changed.
    AddFieldCustom(String),
    /// The value of the "add field" form changed.
    AddFieldValue(String),
    /// Add the field of the form.
    AddFieldCommit,

    // --- History ---
    Undo,
    Redo,

    // --- Tools (apply to `ids`, in that order) ---
    /// Run a batch operation over the files.
    ApplyBatch {
        op: BatchOp,
        ids: Vec<FileId>,
    },
    /// Read tags off the files' names.
    ApplyFilename {
        pattern: FilenamePattern,
        underscores: bool,
        ids: Vec<FileId>,
    },
    /// Rename (and move) the files from their tags. `base` is the folder the
    /// script's paths are relative to; `None` keeps each file's own folder.
    RenameFiles {
        script: Script,
        base: Option<PathBuf>,
        options: RenameOptions,
        ids: Vec<FileId>,
    },

    // --- Cover art (applies to the selection) ---
    /// "Add image…": pick an image file and add it as the chosen type.
    AddPicture,
    /// Download an image from a URL and add it as the chosen type.
    AddPictureUrl(String),
    /// The type new pictures are added as was chosen (index into
    /// `edit::PICTURE_KINDS`).
    NewPictureKind(usize),
    RemovePicture {
        hash: u64,
        kind: ImageType,
    },
    SetPictureKind {
        hash: u64,
        kind: ImageType,
        new_kind: ImageType,
    },
    /// Put the pictures back to what is on disk.
    RevertPictures,
    /// Fetch the loaded release's front cover from the Cover Art Archive.
    FetchCover,

    // --- Save / revert ---
    /// Write every file with unsaved edits.
    Save,
    /// Stop saving: files not written yet stay modified.
    CancelSave,
    /// Write the files that changed on disk since they were read anyway.
    SaveOverwrite,
    /// Put back the tags the files had before their last save and write them.
    UndoSave,
    /// Read the selected files (every file when nothing is selected) from disk
    /// again, dropping their edits (asks first when they have unsaved edits).
    Reload,
    /// Drop the selected files' edits.
    RevertSelected,
    /// Drop every file's edits.
    RevertAll,

    // --- MusicBrainz ---
    /// Look up the selected files (every file when nothing is selected).
    Lookup,
    /// Select a cluster and look it up.
    LookupCluster(ClusterKey),
    /// The artist / album terms of the lookup panel changed.
    QueryArtist(String),
    QueryAlbum(String),
    SearchAgain,
    /// Search another catalogue (MusicBrainz or Discogs).
    SetProvider(Source),
    /// A release was chosen from the candidates (MBID).
    ChooseRelease(String),
    /// Undo the applied release.
    DiscardRelease,
    /// Keep the files' own values of a field instead of the release's (or
    /// take the release's again).
    ToggleKeep(String),
    /// Keep every field of the release's changes, or take them all.
    KeepAll(bool),
    /// Match a file to another track of the release (`None`: to no track).
    AssignTrack {
        file: FileId,
        track: Option<usize>,
    },
    /// List the other versions (releases of the same group) of the chosen
    /// release.
    LoadVersions,
    /// Apply the chosen release again after it was undone.
    ReapplyRelease,
    /// Hide the lookup panel (applied tags stay as edits).
    CloseLookup,
    /// Open a release / recording / AcoustID page in the browser (a MusicBrainz
    /// or Discogs release id, MBID or AcoustID).
    OpenReleasePage(String),
    OpenRecordingPage(String),
    OpenAcoustIdPage(String),
    /// "Add cluster as release on MusicBrainz": the cluster, or the
    /// selection (every file when nothing is selected) for `None`.
    AddAsRelease(Option<ClusterKey>),
    /// Stop the search, release or cover download in progress.
    CancelLookup,

    // --- AcoustID ---
    /// Fingerprint and identify the selected files (every file when nothing
    /// is selected).
    Scan,
    /// Select a cluster and scan it.
    ScanCluster(ClusterKey),
    CancelScan,
    /// Submit the fingerprints of the files that have a recording id.
    SubmitAcoustIds,
    /// Stop submitting fingerprints.
    CancelSubmit,

    // --- Page chrome ---
    /// Open the Settings drawer (to set the AcoustID keys).
    OpenSettings,
    DismissNotice,
}

/// Results of work started by the page, sent back to `update`.
#[derive(Debug, Clone)]
pub enum TaggerEvent {
    /// The "Add files" picker finished (also carries a picked folder's
    /// audio files).
    FilesPicked(Result<Vec<PathBuf>, String>),
    /// The "Add folder" picker finished.
    FolderPicked(Result<PathBuf, String>),
    /// The image picked for "Add image…", read and checked. `files` were
    /// selected when it was asked for.
    ImagePicked {
        files: Vec<FileId>,
        result: Result<CoverImage, String>,
    },
    /// A batch of files was read. `generation` is the load it belongs to.
    FilesLoaded {
        generation: u64,
        files: Vec<LoadedFile>,
    },
    /// A cover thumbnail was decoded (`None`: undecodable).
    ThumbDecoded {
        hash: u64,
        pixels: Option<(u32, u32, Vec<u8>)>,
    },
    SearchFinished {
        request: u64,
        result: Result<Vec<ReleaseCandidate>, String>,
    },
    ReleaseFetched {
        request: u64,
        /// Boxed: a release is far larger than every other event payload.
        result: Result<Box<Release>, String>,
    },
    VersionsFetched {
        request: u64,
        result: Result<Vec<ReleaseVersion>, String>,
    },
    CoverFetched {
        request: u64,
        result: Result<Covers, String>,
    },
    /// One file of a scan was fingerprinted and looked up.
    FileScanned {
        generation: u64,
        file: FileId,
        result: ScanFileResult,
    },
    /// One file was written.
    FileSaved {
        file: FileId,
        result: Result<SavedFile, SaveError>,
    },
    /// A fingerprint submission batch finished.
    Submitted {
        generation: u64,
        results: Vec<SubmitResult>,
    },
    /// A submission could not run at all (no keys, keyring unavailable…).
    SubmitAborted { generation: u64, error: String },
    /// "Add as release" prepared its form (or failed to).
    SeedOpened(Result<(), String>),
    /// A rename finished: how each file went.
    FilesRenamed(Vec<MoveOutcome>),
}
