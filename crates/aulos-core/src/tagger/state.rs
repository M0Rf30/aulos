// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The tag editor's state and every transition on it that doesn't need I/O.
//!
//! The page logic asks the state for work
//! (`begin_*` methods return the job to run), runs it off the UI thread,
//! and hands each result back through the matching `finish_*` method. Every
//! piece of async work carries an id the state checks, so a result that
//! belongs to a session the user has since cleared, restarted or replaced is
//! dropped instead of landing on the wrong files.

use super::TagAction;
use super::cancel::CancelToken;
use super::cluster::{Cluster, ClusterIndex, ClusterKey};
use super::cover::Covers;
use super::disk::{DiskStamp, SaveError, SaveSpec, SavedFile};
use super::edit::{self, FieldRow, PICTURE_KINDS, PictureHashes, PictureRow};
use super::file::{AcoustIdHit, FileId, FileStatus, SubmissionState, TagFile};
use super::lookup::{self, LookupQuery};
use super::pick::{self, ReleaseChoice};
use super::release::{self, ReleasePlan};
use super::settings::{CoverSettings, TaggerSettings};
use super::undo::{FileChange, UndoStack};
use crate::library::CoverArt;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tagcore::acoustid::LookupResult;
use tagcore::file::Container;
use tagcore::fingerprint::Fingerprint;
use tagcore::keys::{self, KNOWN_KEYS};
use tagcore::mb::ReleaseVersion;
use tagcore::release::{Artwork, ReleaseId, Source};
use tagcore::settings::MetadataSettings;
use tagcore::{CoverImage, ImageType, Metadata, Release, ReleaseCandidate};

mod workbench;
pub use workbench::{EditPreview, FieldChange, MatchField, RenameJob, RenameSummary};

/// A result that is still coming, has arrived, or failed.
#[derive(Debug, Clone, Default)]
pub enum Remote<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Remote<T> {
    #[must_use]
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    #[must_use]
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    #[must_use]
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(error) => Some(error),
            _ => None,
        }
    }
}

// --- Payloads of async work -------------------------------------------------

/// A file read off the UI thread.
#[derive(Debug, Clone)]
pub struct LoadedFile {
    pub path: PathBuf,
    pub read: Result<(Container, Metadata), String>,
    pub duration_secs: Option<f64>,
    /// The file's size and modification time when it was read.
    pub stamp: Option<DiskStamp>,
    /// Why the platform will not let the app write this readable file.
    pub write_block: Option<String>,
}

/// What to read, and which load it belongs to.
#[derive(Debug, Clone)]
pub struct LoadRequest {
    pub generation: u64,
    pub paths: Vec<PathBuf>,
    /// Fires when the load is stopped or the editor cleared.
    pub cancel: CancelToken,
}

/// A release search to run.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    pub request: u64,
    /// The catalogue to search.
    pub provider: Source,
    pub query: LookupQuery,
    /// What the candidates are scored against.
    pub context: lookup::Context,
    pub cancel: CancelToken,
}

/// A release to fetch.
#[derive(Debug, Clone)]
pub struct ReleaseRequest {
    pub request: u64,
    pub release_id: String,
    /// The release preferences the tags are built with.
    pub settings: Arc<MetadataSettings>,
    pub cancel: CancelToken,
}

/// The releases of a release group to list ("other versions").
#[derive(Debug, Clone)]
pub struct VersionsRequest {
    pub request: u64,
    pub release_group_id: String,
    pub cancel: CancelToken,
}

/// Where a release's cover art is fetched from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverSource {
    /// The Cover Art Archive: the release's images, and the release group's
    /// front cover standing in for a missing one.
    Archive {
        release_id: String,
        release_group_id: Option<String>,
    },
    /// The primary image of a Discogs release.
    Discogs { url: String },
}

/// Cover art to fetch.
#[derive(Debug, Clone)]
pub struct CoverRequest {
    pub request: u64,
    pub source: CoverSource,
    pub settings: CoverSettings,
    pub cancel: CancelToken,
}

/// A file to write.
#[derive(Debug, Clone)]
pub struct SaveJob {
    pub file: FileId,
    pub path: PathBuf,
    pub tags: Metadata,
    /// How to write (shared by the jobs of a batch).
    pub spec: Arc<SaveSpec>,
    /// The stamp the file must still have; `None` writes regardless.
    pub expected: Option<DiskStamp>,
    pub cancel: CancelToken,
}

/// How a save treats a file that changed on disk since it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    /// Leave such files alone and report them.
    Careful,
    /// Write over the files that were reported as changed on disk (and only
    /// those), whatever the disk has now.
    Overwrite,
}

/// Outcome of the last write of a save batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSummary {
    /// Files written successfully.
    pub written: Vec<PathBuf>,
    /// Files that failed for a reason other than the two below.
    pub failed: usize,
    /// Files left alone because they changed on disk after they were read.
    pub conflicts: usize,
    /// Files that were never reached because the save was cancelled.
    pub cancelled: usize,
    /// Per written file, the fields that did not come back as written.
    pub altered: Vec<(PathBuf, Vec<String>)>,
    /// Library cover keys (`CoverArt::album_key`) of the albums the written
    /// files belonged to before and after the edit.
    pub album_keys: Vec<String>,
}

/// A file's facts for MusicBrainz's "add release" seeding.
#[derive(Debug, Clone)]
pub struct SeedFile {
    /// The edited tags, without pictures.
    pub tags: Metadata,
    pub duration_secs: Option<f64>,
    /// The file name without extension, a title fallback.
    pub file_stem: Option<String>,
}

/// Fingerprint scan work.
#[derive(Debug, Clone)]
pub struct ScanStart {
    pub generation: u64,
    pub files: Vec<(FileId, PathBuf)>,
    pub cancel: CancelToken,
}

/// What came out of fingerprinting and looking up one file.
#[derive(Debug, Clone)]
pub struct ScanFileResult {
    pub fingerprint: Result<Fingerprint, String>,
    /// `None` when there was no fingerprint to look up.
    pub lookup: Option<Result<Vec<LookupResult>, String>>,
}

/// Where a scan goes after a file's result.
#[derive(Debug, Clone)]
pub enum ScanStep {
    /// More files are still being scanned (or the result was stale).
    Pending,
    /// The scan found a release; fetch it.
    FetchRelease(ReleaseRequest),
    /// The scan is over without finding a release.
    NoMatch,
}

/// A fingerprint submission to send.
#[derive(Debug, Clone)]
pub struct SubmitStart {
    pub generation: u64,
    pub jobs: Vec<SubmitJob>,
    pub cancel: CancelToken,
}

#[derive(Debug, Clone)]
pub struct SubmitJob {
    pub file: FileId,
    pub path: PathBuf,
    /// The file's tags without pictures.
    pub tags: Metadata,
    pub recording_id: String,
    /// `None`: compute it first.
    pub fingerprint: Option<Arc<Fingerprint>>,
}

#[derive(Debug, Clone)]
pub struct SubmitResult {
    pub file: FileId,
    /// A fingerprint computed for the submission, to keep for later.
    pub fingerprint: Option<Fingerprint>,
    /// `Ok` when AcoustID received the fingerprint, else why it did not.
    pub outcome: Result<(), String>,
}

// --- Sessions ----------------------------------------------------------------

/// Where the release being looked at came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupSource {
    /// A MusicBrainz search; the user picks the release.
    Search,
    /// An AcoustID scan picked the release.
    AcoustId,
}

/// What a fetched Cover Art Archive cover is applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoverTarget {
    /// The files matched by the release (when it is applied).
    Matched,
    /// The selected files ("fetch cover" button).
    Selection,
}

/// A MusicBrainz lookup in progress: the search, the chosen release and how
/// the files line up with it.
#[derive(Debug)]
pub struct LookupState {
    pub source: LookupSource,
    /// The catalogue searched: MusicBrainz, or Discogs when the user took
    /// the search there (or pasted a Discogs release link).
    pub provider: Source,
    /// The files the lookup is for, in display order.
    pub targets: Vec<FileId>,
    /// The search terms (editable before searching again).
    pub artist: String,
    pub album: String,
    pub track_count: Option<u32>,
    /// Further search terms, filled from the files' tags: the title of a
    /// loose track, a release id, barcode and catalogue number.
    pub title: String,
    pub release_id: String,
    pub barcode: String,
    pub catalog_number: String,
    pub candidates: Remote<Vec<ReleaseCandidate>>,
    /// MBID of the chosen release.
    pub chosen: Option<String>,
    pub release: Remote<Arc<Release>>,
    /// How the targets map onto the chosen release; its tags are applied to
    /// the files' edits as soon as it exists.
    pub plan: Option<ReleasePlan>,
    /// The front cover from the Cover Art Archive; `Ready(None)` when the
    /// release has none.
    pub cover: Remote<Option<CoverImage>>,
    /// The other image types the settings ask for (back, booklet…), fetched
    /// with the front cover and applied to the matched files.
    pub extra_covers: Vec<CoverImage>,
    /// The other releases of the chosen release's group ("other versions"),
    /// once asked for.
    pub versions: Remote<Vec<ReleaseVersion>>,
    /// The release group `versions` lists; it stays while the chosen release
    /// changes within the group.
    versions_group: Option<String>,
    /// The AcoustID scan's pick, for the summary line.
    pub acoustid_choice: Option<ReleaseChoice>,
    /// Whether the plan's cover is added to the matched files.
    pub use_cover: bool,
    /// Fields of the release the user chose not to take: the files keep
    /// their own values there.
    pub keep: BTreeSet<String>,

    search_request: u64,
    release_request: u64,
    cover_request: u64,
    versions_request: u64,
    /// Stop the matching request when it is replaced or the lookup closed.
    search_cancel: CancelToken,
    release_cancel: CancelToken,
    cover_cancel: CancelToken,
    versions_cancel: CancelToken,
    cover_target: CoverTarget,
    /// The targets' edits before the first release was applied; every
    /// release applied afterwards starts from these, so switching release
    /// doesn't pile one release's fields on another's.
    baseline: HashMap<FileId, Metadata>,
    /// What the lookup last wrote into each file's edits. Whatever differs
    /// from it later is the user's own work, kept when the release changes
    /// or is discarded.
    applied_tags: HashMap<FileId, Metadata>,
    /// Recording MBIDs AcoustID identified per file.
    hints: HashMap<FileId, Vec<String>>,
}

impl Drop for LookupState {
    /// A lookup that goes away takes its requests with it.
    fn drop(&mut self) {
        self.search_cancel.cancel();
        self.release_cancel.cancel();
        self.cover_cancel.cancel();
        self.versions_cancel.cancel();
    }
}

/// The image of a Discogs release that serves as its front cover: the
/// primary one, else the first.
fn discogs_cover_url(images: &[(String, bool)]) -> Option<String> {
    images
        .iter()
        .find(|(_, primary)| *primary)
        .or_else(|| images.first())
        .map(|(url, _)| url.clone())
}

/// Stops what `token` guards and hands out a fresh token for the next job.
fn renew(token: &mut CancelToken) -> CancelToken {
    token.cancel();
    *token = CancelToken::new();
    token.clone()
}

impl LookupState {
    /// The release group of the loaded release, which has the other versions
    /// of the same album (MusicBrainz releases only).
    #[must_use]
    pub fn release_group_id(&self) -> Option<&str> {
        match &self.release.ready()?.artwork {
            Artwork::CoverArtArchive {
                release_group_id, ..
            } => release_group_id.as_deref(),
            _ => None,
        }
    }

    /// Whether a release's tags are applied to the files.
    #[must_use]
    pub fn applied(&self) -> bool {
        !self.baseline.is_empty()
    }
}

/// Where a fingerprint scan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
    /// Fingerprinting and looking up files.
    Running,
    /// Every file is done; the chosen release is being fetched.
    Resolving,
    /// Done, a release was applied.
    Done,
    /// Done, nothing identified (or nothing on a release).
    NoMatch,
    Cancelled,
}

/// An AcoustID scan in progress.
#[derive(Debug)]
pub struct ScanState {
    pub files: Vec<FileId>,
    /// Files finished (successfully or not).
    pub done: usize,
    /// Files AcoustID identified.
    pub identified: usize,
    pub failures: Vec<(FileId, String)>,
    pub phase: ScanPhase,
    generation: u64,
    hits: Vec<(FileId, LookupResult)>,
    cancel: CancelToken,
}

impl Drop for ScanState {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Fingerprint submission in progress.
#[derive(Debug, Default)]
struct SubmitBatch {
    generation: u64,
    pending: usize,
    cancel: CancelToken,
}

impl Drop for SubmitBatch {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// A question the user must answer before files with unsaved edits are
/// dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    ClearAll,
    Remove(Vec<FileId>),
    /// Read these files from disk again, dropping their edits.
    Reload(Vec<FileId>),
}

/// A message under the toolbar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub error: bool,
    pub text: String,
}

/// Why the "add field" form can't add what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddFieldError {
    /// No file that can be edited is selected.
    NoSelection,
    /// Neither a known field nor a custom name was given.
    NoKey,
    /// The custom name can't be a tag name.
    InvalidKey,
    NoValue,
}

/// The "add field" form: a field from [`KNOWN_KEYS`] or a custom name, and
/// its value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddFieldDraft {
    /// Index into [`KNOWN_KEYS`].
    pub known: Option<usize>,
    /// A custom field name; takes precedence over `known` when not empty.
    pub custom: String,
    pub value: String,
}

impl AddFieldDraft {
    /// The key the form would add: the custom name (normalised; `None`
    /// when invalid) or the chosen known field.
    #[must_use]
    pub fn key(&self) -> Option<String> {
        if self.custom.trim().is_empty() {
            self.known
                .and_then(|i| KNOWN_KEYS.get(i))
                .map(|k| (*k).to_owned())
        } else {
            edit::normalize_key(&self.custom)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EditBuffer {
    key: String,
    text: String,
    /// Whether the field held several values when the typing began.
    as_list: bool,
}

#[derive(Debug, Default)]
struct SaveBatch {
    total: usize,
    pending: usize,
    written: Vec<PathBuf>,
    failed: usize,
    conflicts: usize,
    cancelled: usize,
    altered: Vec<(PathBuf, Vec<String>)>,
    album_keys: BTreeSet<String>,
    cancel: CancelToken,
}

/// The library album key a file's tags put it under (see the scanner's
/// album-artist fallback): used to invalidate cached covers.
#[must_use]
pub fn library_album_key(tags: &Metadata) -> String {
    // The scanner joins every ARTIST value with "; ".
    let artist = tags
        .get(keys::ALBUMARTIST)
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if tags.get(keys::COMPILATION) == Some("1") {
                crate::library::compilations::VARIOUS_ARTISTS.to_owned()
            } else {
                tags.get_all(keys::ARTIST).join("; ")
            }
        });
    CoverArt::album_key(&artist, tags.get(keys::ALBUM).unwrap_or_default())
}

/// While files are still loading, selections larger than this are not
/// re-tabulated after every chunk (once at the end instead).
const DEFER_TABLE_ABOVE: usize = 256;

/// The state of the whole tag editor page.
#[derive(Debug, Default)]
pub struct TaggerState {
    files: Vec<TagFile>,
    /// Position of each file in `files`.
    index: HashMap<FileId, usize>,
    /// The file loaded from each path.
    paths: HashMap<PathBuf, FileId>,
    next_file_id: FileId,
    next_request: u64,
    selection: BTreeSet<FileId>,

    load_generation: u64,
    load_cancel: CancelToken,
    loading: usize,
    in_flight: HashSet<PathBuf>,
    /// Paths of the loads that should end up selected.
    select_paths: HashSet<PathBuf>,
    /// Already loaded files that join them in the selection.
    select_known: BTreeSet<FileId>,
    /// The selection is replaced by the first of those that arrives.
    replace_selection: bool,
    pending_action: Option<TagAction>,

    cluster_index: ClusterIndex,
    clusters: Vec<Cluster>,
    /// Every file, cluster by cluster.
    display: Vec<FileId>,
    /// The selected files in display order.
    selected_order: Vec<FileId>,
    /// Where a shift-click range starts.
    anchor: Option<FileId>,
    rows: Vec<FieldRow>,
    pictures: Vec<PictureRow>,
    picture_hashes: PictureHashes,
    edit_buffer: Option<EditBuffer>,
    add_field: AddFieldDraft,
    add_field_error: Option<AddFieldError>,
    /// Index into [`PICTURE_KINDS`].
    new_picture_kind: usize,
    /// Undo and redo of the edits to the tags being built.
    undo: UndoStack,
    /// Counts changes to the files' tags, selection and clusters, so views
    /// can cache what they derive from them.
    revision: u64,
    /// Files are being renamed on disk.
    renaming: bool,

    lookup: Option<LookupState>,
    scan: Option<ScanState>,
    submit: Option<SubmitBatch>,
    save: Option<SaveBatch>,
    confirm: Option<Confirm>,
    notice: Option<Notice>,
    settings: TaggerSettings,
}

impl TaggerState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The settings the editor writes and looks releases up with.
    #[must_use]
    pub fn settings(&self) -> &TaggerSettings {
        &self.settings
    }

    /// Takes over the app's tag editor settings; jobs started from now on use
    /// them. Cheap when nothing changed.
    pub fn sync_settings(&mut self, settings: &TaggerSettings) {
        if self.settings != *settings {
            self.settings = settings.clone();
        }
    }

    fn request_id(&mut self) -> u64 {
        self.next_request += 1;
        self.next_request
    }

    // --- Reading ----------------------------------------------------------

    #[must_use]
    pub fn files(&self) -> &[TagFile] {
        &self.files
    }

    #[must_use]
    pub fn file(&self, id: FileId) -> Option<&TagFile> {
        self.index.get(&id).map(|&i| &self.files[i])
    }

    fn file_mut(&mut self, id: FileId) -> Option<&mut TagFile> {
        let i = *self.index.get(&id)?;
        self.files.get_mut(i)
    }

    /// The file loaded from `path`.
    #[must_use]
    pub fn file_at(&self, path: &std::path::Path) -> Option<&TagFile> {
        self.paths.get(path).and_then(|id| self.file(*id))
    }

    /// Rebuilds the id and path lookups after files were added in bulk or removed.
    fn reindex(&mut self) {
        self.index.clear();
        self.paths.clear();
        for (i, f) in self.files.iter().enumerate() {
            self.index.insert(f.id, i);
            self.paths.insert(f.path.clone(), f.id);
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    #[must_use]
    pub fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }

    /// Files in the order they are listed (cluster by cluster).
    #[must_use]
    pub fn display_order(&self) -> &[FileId] {
        &self.display
    }

    #[must_use]
    pub fn is_selected(&self, id: FileId) -> bool {
        self.selection.contains(&id)
    }

    #[must_use]
    pub fn selected_count(&self) -> usize {
        self.selection.len()
    }

    /// The selected files in display order.
    #[must_use]
    pub fn selected_files(&self) -> Vec<&TagFile> {
        self.selected_order
            .iter()
            .filter_map(|id| self.file(*id))
            .collect()
    }

    /// The ids of the selected files in display order.
    #[must_use]
    pub fn selected_ids(&self) -> &[FileId] {
        &self.selected_order
    }

    /// The files "Add as release" sends to MusicBrainz: those of `cluster`,
    /// else the selected files, else every file, in display order.
    #[must_use]
    pub fn seed_files(&self, cluster: Option<&ClusterKey>) -> Vec<SeedFile> {
        let ids: Vec<FileId> = match cluster {
            Some(key) => self
                .clusters
                .iter()
                .find(|c| c.key == *key)
                .map(|c| c.files.clone())
                .unwrap_or_default(),
            None => {
                if self.selected_order.is_empty() {
                    self.display.clone()
                } else {
                    self.selected_order.clone()
                }
            }
        };
        ids.iter()
            .filter_map(|id| self.file(*id))
            .map(|f| {
                let mut tags = f.edited.clone();
                tags.images.clear();
                SeedFile {
                    tags,
                    duration_secs: f.duration_secs,
                    file_stem: f.path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                }
            })
            .collect()
    }

    /// Whether every file of `cluster` is selected.
    #[must_use]
    pub fn cluster_selected(&self, cluster: &Cluster) -> bool {
        !cluster.files.is_empty() && cluster.files.iter().all(|id| self.selection.contains(id))
    }

    /// The files the metadata table and cover panel describe: the selected
    /// files that can be edited, or when none can, the selected ones.
    fn table_files(&self) -> Vec<&TagFile> {
        let selected = self.selected_files();
        let editable: Vec<&TagFile> = selected
            .iter()
            .copied()
            .filter(|f| f.is_editable())
            .collect();
        if editable.is_empty() {
            selected
        } else {
            editable
        }
    }

    /// Whether the table can be edited: some selected file is editable.
    #[must_use]
    pub fn selection_editable(&self) -> bool {
        self.selected_files()
            .iter()
            .any(|f| f.is_editable() && f.status != FileStatus::Saving)
    }

    /// The metadata table for the selection.
    #[must_use]
    pub fn rows(&self) -> &[FieldRow] {
        &self.rows
    }

    /// What the text box of `row` shows: what is being typed into it, else
    /// the row's new value.
    #[must_use]
    pub fn input_text(&self, row: &FieldRow) -> String {
        match &self.edit_buffer {
            Some(buffer) if buffer.key == row.key => buffer.text.clone(),
            _ => row.new.display(),
        }
    }

    /// The distinct pictures of the selection.
    #[must_use]
    pub fn pictures(&self) -> &[PictureRow] {
        &self.pictures
    }

    /// The type new pictures are added as.
    #[must_use]
    pub fn new_picture_kind(&self) -> ImageType {
        PICTURE_KINDS[self.new_picture_kind]
    }

    #[must_use]
    pub fn add_field(&self) -> &AddFieldDraft {
        &self.add_field
    }

    #[must_use]
    pub fn add_field_error(&self) -> Option<AddFieldError> {
        self.add_field_error
    }

    /// Files still being read.
    #[must_use]
    pub fn loading(&self) -> usize {
        self.loading
    }

    #[must_use]
    pub fn lookup(&self) -> Option<&LookupState> {
        self.lookup.as_ref()
    }

    #[must_use]
    pub fn scan(&self) -> Option<&ScanState> {
        self.scan.as_ref()
    }

    #[must_use]
    pub fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    #[must_use]
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn set_notice(&mut self, error: bool, text: impl Into<String>) {
        self.notice = Some(Notice {
            error,
            text: text.into(),
        });
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    /// Files with edits that were not saved.
    #[must_use]
    pub fn unsaved_count(&self) -> usize {
        self.files.iter().filter(|f| f.has_unsaved_edits()).count()
    }

    /// Files a save would write.
    #[must_use]
    pub fn savable_count(&self) -> usize {
        self.files.iter().filter(|f| Self::savable(f)).count()
    }

    /// Files whose last save was refused because they changed on disk.
    #[must_use]
    pub fn conflict_count(&self) -> usize {
        self.files.iter().filter(|f| f.conflict).count()
    }

    fn savable(file: &TagFile) -> bool {
        file.is_editable() && file.has_unsaved_edits()
    }

    #[must_use]
    pub fn is_saving(&self) -> bool {
        self.save.is_some()
    }

    /// `(finished, total)` of the running save.
    #[must_use]
    pub fn save_progress(&self) -> Option<(usize, usize)> {
        self.save
            .as_ref()
            .map(|batch| (batch.total - batch.pending, batch.total))
    }

    /// Whether any long-running job is active (clearing is refused then).
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.is_saving()
            || self.renaming
            || self.is_submitting()
            || self
                .scan
                .as_ref()
                .is_some_and(|s| matches!(s.phase, ScanPhase::Running | ScanPhase::Resolving))
    }

    // --- Derived data -------------------------------------------------------

    /// Publishes the clusters (only the groups that changed are recomputed)
    /// and what depends on their order.
    fn refresh_clusters(&mut self) {
        self.revision += 1;
        self.clusters = self.cluster_index.clusters().to_vec();
        self.display = self
            .clusters
            .iter()
            .flat_map(|c| c.files.iter().copied())
            .collect();
        self.refresh_selected_order();
    }

    /// Groups every file again from its on-disk tags (after files were removed
    /// or saved).
    fn rebuild_clusters(&mut self) {
        self.cluster_index = ClusterIndex::build(&self.files);
        self.refresh_clusters();
    }

    fn refresh_selected_order(&mut self) {
        self.selected_order = self
            .display
            .iter()
            .copied()
            .filter(|id| self.selection.contains(id))
            .collect();
    }

    fn refresh_rows(&mut self) {
        self.revision += 1;
        self.rows = edit::field_rows(&self.table_files());
    }

    /// Recomputes the row of `key` only: what editing one field changes.
    fn refresh_row(&mut self, key: &str) {
        self.revision += 1;
        let row = edit::field_row(&self.table_files(), key);
        match (edit::row_position(&self.rows, key), row) {
            (Ok(i), Some(row)) => self.rows[i] = row,
            (Ok(i), None) => {
                self.rows.remove(i);
            }
            (Err(i), Some(row)) => self.rows.insert(i, row),
            (Err(_), None) => {}
        }
    }

    fn refresh_pictures(&mut self) {
        self.revision += 1;
        let mut hashes = std::mem::take(&mut self.picture_hashes);
        self.pictures = edit::picture_rows(&self.table_files(), &mut hashes);
        hashes.prune();
        self.picture_hashes = hashes;
    }

    /// Recomputes the table and the picture list of the selection.
    fn refresh_table(&mut self) {
        self.refresh_rows();
        self.refresh_pictures();
    }

    fn refresh_all(&mut self) {
        self.rebuild_clusters();
        self.refresh_table();
    }

    // --- Loading files --------------------------------------------------------

    /// Starts loading `paths` (those not already loaded or loading). With
    /// `select`, the files end up selected (replacing the selection) once
    /// read; `action` runs when everything requested has been read — fetch it
    /// with [`Self::take_ready_action`].
    pub fn begin_load(
        &mut self,
        paths: Vec<PathBuf>,
        select: bool,
        action: Option<TagAction>,
    ) -> Option<LoadRequest> {
        if action.is_some() {
            self.pending_action = action;
        }
        let mut fresh: Vec<PathBuf> = Vec::new();
        let mut queued: HashSet<PathBuf> = HashSet::new();
        let mut known: Vec<FileId> = Vec::new();
        for path in paths {
            if let Some(&id) = self.paths.get(&path) {
                known.push(id);
            } else if !self.in_flight.contains(&path) && queued.insert(path.clone()) {
                fresh.push(path);
            }
        }
        if select {
            if fresh.is_empty() {
                // Everything is loaded already: select it right away.
                if !known.is_empty() {
                    self.selection = known.into_iter().collect();
                    self.selection_changed();
                }
            } else {
                // The files read now replace the selection when they arrive,
                // together with those that were loaded before.
                self.select_paths.extend(fresh.iter().cloned());
                self.select_known.extend(known);
                self.replace_selection = true;
            }
        }
        if fresh.is_empty() {
            return None;
        }
        self.in_flight.extend(fresh.iter().cloned());
        self.loading += fresh.len();
        Some(LoadRequest {
            generation: self.load_generation,
            paths: fresh,
            cancel: self.load_cancel.clone(),
        })
    }

    /// Adds the files of a finished read. A result of a load that was
    /// cleared in the meantime is dropped.
    pub fn finish_load(&mut self, generation: u64, loaded: Vec<LoadedFile>) {
        if generation != self.load_generation {
            tracing::debug!(generation, "dropping stale file load");
            return;
        }
        let mut new_ids: Vec<FileId> = Vec::new();
        for item in loaded {
            self.in_flight.remove(&item.path);
            self.loading = self.loading.saturating_sub(1);
            if self.paths.contains_key(&item.path) {
                continue;
            }
            self.next_file_id += 1;
            let id = self.next_file_id;
            let selected = self.select_paths.remove(&item.path);
            let mut file = TagFile::new(id, item.path, item.read, item.duration_secs);
            file.stamp = item.stamp;
            file.write_block = item.write_block;
            self.cluster_index.add(&file);
            self.index.insert(id, self.files.len());
            self.paths.insert(file.path.clone(), id);
            self.files.push(file);
            if selected {
                new_ids.push(id);
            }
        }
        if !new_ids.is_empty() {
            if self.replace_selection {
                self.selection = std::mem::take(&mut self.select_known);
                self.replace_selection = false;
            }
            self.selection.extend(new_ids);
        }
        if self.loading == 0 {
            self.select_paths.clear();
            self.select_known.clear();
            self.replace_selection = false;
        }
        self.refresh_clusters();
        self.selection.retain(|id| self.index.contains_key(id));
        self.refresh_selected_order();
        self.edit_buffer = None;
        self.add_field_error = None;
        // A big selection that is still growing is tabulated once, when the
        // last chunk arrives, not again after every chunk.
        if self.loading == 0 || self.selection.len() <= DEFER_TABLE_ABOVE {
            self.refresh_table();
        }
    }

    /// The action requested with the loaded files, once all of them are read.
    pub fn take_ready_action(&mut self) -> Option<TagAction> {
        if self.loading == 0 {
            self.pending_action.take()
        } else {
            None
        }
    }

    // --- Selection ------------------------------------------------------------

    fn selection_changed(&mut self) {
        self.selection.retain(|id| self.index.contains_key(id));
        self.refresh_selected_order();
        self.edit_buffer = None;
        self.add_field_error = None;
        self.undo.seal();
        self.refresh_table();
    }

    /// Selects only `id`.
    pub fn select_only(&mut self, id: FileId) {
        self.selection = BTreeSet::from([id]);
        self.anchor = Some(id);
        self.selection_changed();
    }

    /// Adds `id` to the selection, or removes it.
    pub fn toggle(&mut self, id: FileId) {
        if !self.selection.remove(&id) {
            self.selection.insert(id);
        }
        self.anchor = Some(id);
        self.selection_changed();
    }

    /// Selects `ids` (those that exist) in one step: the table is worked out
    /// once, not once per file. Without `additive` they replace the selection.
    pub fn select_many(&mut self, ids: &[FileId], additive: bool) {
        if !additive {
            self.selection.clear();
        }
        self.selection
            .extend(ids.iter().copied().filter(|id| self.index.contains_key(id)));
        self.anchor = ids.last().copied().or(self.anchor);
        self.selection_changed();
    }

    /// Shift-click: selects the files between the last clicked one and
    /// `target` in `visible` (the files the list shows, in order). Without
    /// `additive` the range replaces the selection. With no usable anchor
    /// only `target` is selected.
    pub fn select_range(&mut self, target: FileId, visible: &[FileId], additive: bool) {
        let position = |id: FileId| visible.iter().position(|v| *v == id);
        let range = match (self.anchor.and_then(position), position(target)) {
            (Some(a), Some(b)) => visible[a.min(b)..=a.max(b)].to_vec(),
            _ => vec![target],
        };
        let anchor = self.anchor;
        self.select_many(&range, additive);
        self.anchor = anchor.or(Some(target));
    }

    /// Selects exactly the files of the cluster `key`.
    pub fn select_cluster(&mut self, key: &ClusterKey) {
        if let Some(cluster) = self.clusters.iter().find(|c| &c.key == key) {
            self.selection = cluster.files.iter().copied().collect();
            self.selection_changed();
        }
    }

    /// Adds the cluster `key` to the selection, or removes it when it is
    /// selected entirely.
    pub fn toggle_cluster(&mut self, key: &ClusterKey) {
        if let Some(cluster) = self.clusters.iter().find(|c| &c.key == key) {
            let all = cluster.files.iter().all(|id| self.selection.contains(id));
            for id in &cluster.files {
                if all {
                    self.selection.remove(id);
                } else {
                    self.selection.insert(*id);
                }
            }
            self.selection_changed();
        }
    }

    pub fn select_all(&mut self) {
        self.selection = self.files.iter().map(|f| f.id).collect();
        self.anchor = None;
        self.selection_changed();
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.anchor = None;
        self.selection_changed();
    }

    // --- Editing the selection ------------------------------------------------

    /// Applies `f` to every selected file that can be edited, then updates
    /// their status and the derived data.
    fn edit_selection(&mut self, f: impl FnMut(&mut TagFile)) -> bool {
        self.edit_selection_merged(None, f)
    }

    /// [`Self::edit_selection`], recorded for undo. Typing into a field
    /// passes its name as `merge`, so a whole typing session is one undo step.
    fn edit_selection_merged(&mut self, merge: Option<&str>, f: impl FnMut(&mut TagFile)) -> bool {
        self.edit_files(&self.selection_ids(), merge, f)
    }

    fn edit_files(
        &mut self,
        ids: &[FileId],
        merge: Option<&str>,
        mut f: impl FnMut(&mut TagFile),
    ) -> bool {
        let mut touched = false;
        let mut changes = Vec::new();
        for id in ids {
            let Some(&i) = self.index.get(id) else {
                continue;
            };
            let file = &mut self.files[i];
            if file.is_editable() && file.status != FileStatus::Saving {
                let before = file.edited.clone();
                f(file);
                file.refresh_status();
                touched = true;
                // A typing session lists every file typed into, also those
                // this keystroke happens to leave as they were.
                if merge.is_some() || file.edited != before {
                    changes.push(FileChange {
                        file: file.id,
                        before,
                        after: file.edited.clone(),
                    });
                }
            }
        }
        self.undo.push(changes, merge);
        touched
    }

    /// The user typed `text` into the box of `key`.
    pub fn set_field_text(&mut self, key: &str, text: String) {
        let row = edit::row_position(&self.rows, key)
            .ok()
            .map(|i| &self.rows[i]);
        // Emptying one value of "A; B" on the way to typing another must not
        // turn the rest into a single text.
        let as_list = match &self.edit_buffer {
            Some(buffer) if buffer.key == key => buffer.as_list,
            _ => row.is_some_and(|r| r.as_list),
        };
        if row.is_some_and(|r| r.new.is_mixed()) && text.trim().is_empty() {
            // Clearing the box of a field the files disagree on is not a
            // request to wipe it (the box shows nothing for "mixed"): only
            // an explicit delete removes it.
            self.edit_buffer = Some(EditBuffer {
                key: key.to_owned(),
                text,
                as_list,
            });
            return;
        }
        if self.edit_selection_merged(Some(key), |file| {
            edit::apply_text(&mut file.edited, key, &text, as_list);
        }) {
            self.refresh_row(key);
            self.edit_buffer = Some(EditBuffer {
                key: key.to_owned(),
                text,
                as_list,
            });
        }
    }

    /// Puts `key` of the selected files back to what is on disk.
    pub fn revert_field(&mut self, key: &str) {
        if self.edit_selection(|file| edit::revert_field(&mut file.edited, &file.original, key)) {
            self.edit_buffer = None;
            self.refresh_row(key);
        }
    }

    /// Removes `key` from the selected files.
    pub fn delete_field(&mut self, key: &str) {
        if self.edit_selection(|file| {
            file.edited.remove(key);
        }) {
            self.edit_buffer = None;
            self.refresh_row(key);
        }
    }

    /// Drops the edits of the selected files.
    pub fn revert_selected(&mut self) {
        self.edit_selection(|file| {
            file.edited = file.original.clone();
            file.assignment = None;
        });
        self.after_bulk_edit();
    }

    /// Drops the edits of every file (those not being saved).
    pub fn revert_all(&mut self) {
        let before = self.edited_snapshot(|f| f.status != FileStatus::Saving);
        for file in self
            .files
            .iter_mut()
            .filter(|f| f.status != FileStatus::Saving)
        {
            file.edited = file.original.clone();
            file.assignment = None;
            file.refresh_status();
        }
        self.record_since(before);
        self.after_bulk_edit();
    }

    fn after_bulk_edit(&mut self) {
        self.edit_buffer = None;
        self.lookup_reverted();
        self.refresh_table();
    }

    /// The applied release is gone with the edits it made (undone, or
    /// reverted): there is nothing to switch back from.
    fn lookup_reverted(&mut self) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        // Files back at their earlier tags no longer carry the release:
        // keeping it here would take its absence for a manual edit, and
        // applying it again would change nothing.
        lookup.applied_tags.retain(|id, _| {
            self.index.get(id).is_none_or(|&i| {
                let file = &self.files[i];
                file.edited != file.original && lookup.baseline.get(id) != Some(&file.edited)
            })
        });
        lookup.baseline.clear();
    }

    pub fn set_add_known(&mut self, index: Option<usize>) {
        self.add_field.known = index.filter(|&i| i < KNOWN_KEYS.len());
        self.add_field_error = None;
    }

    pub fn set_add_custom(&mut self, name: String) {
        self.add_field.custom = name;
        self.add_field_error = None;
    }

    pub fn set_add_value(&mut self, value: String) {
        self.add_field.value = value;
        self.add_field_error = None;
    }

    /// Adds the field of the "add field" form to the selected files.
    pub fn commit_add_field(&mut self) -> Result<(), AddFieldError> {
        let result = self.try_add_field();
        self.add_field_error = result.err();
        result
    }

    fn try_add_field(&mut self) -> Result<(), AddFieldError> {
        if !self.selection_editable() {
            return Err(AddFieldError::NoSelection);
        }
        let draft = self.add_field.clone();
        let key = match draft.key() {
            Some(key) => key,
            None if draft.custom.trim().is_empty() => return Err(AddFieldError::NoKey),
            None => return Err(AddFieldError::InvalidKey),
        };
        if draft.value.trim().is_empty() {
            return Err(AddFieldError::NoValue);
        }
        self.edit_selection(|file| edit::apply_text(&mut file.edited, &key, &draft.value, false));
        self.add_field = AddFieldDraft::default();
        self.edit_buffer = None;
        self.refresh_row(&key);
        Ok(())
    }

    // --- Pictures ---------------------------------------------------------------

    /// Chooses the type new pictures are added as (one of [`PICTURE_KINDS`]).
    pub fn set_new_picture_kind(&mut self, kind: ImageType) {
        if let Some(index) = PICTURE_KINDS.iter().position(|k| *k == kind) {
            self.new_picture_kind = index;
        }
    }

    /// Adds `picture` to `files` (see [`edit::add_picture`]): those selected
    /// when it was asked for, not when it finished loading.
    pub fn add_picture(&mut self, files: &[FileId], picture: &CoverImage) {
        if self.edit_files(files, None, |file| {
            edit::add_picture(&mut file.edited, picture.clone());
        }) {
            self.refresh_pictures();
        }
    }

    pub fn remove_picture(&mut self, hash: u64, kind: ImageType) {
        let mut hashes = std::mem::take(&mut self.picture_hashes);
        let touched = self.edit_selection(|file| {
            edit::remove_picture(&mut file.edited, &mut hashes, hash, kind);
        });
        self.picture_hashes = hashes;
        if touched {
            self.refresh_pictures();
        }
    }

    pub fn set_picture_kind(&mut self, hash: u64, kind: ImageType, new_kind: ImageType) {
        let mut hashes = std::mem::take(&mut self.picture_hashes);
        let touched = self.edit_selection(|file| {
            edit::set_picture_kind(&mut file.edited, &mut hashes, hash, kind, new_kind);
        });
        self.picture_hashes = hashes;
        if touched {
            self.refresh_pictures();
        }
    }

    /// Puts the selected files' pictures back to what is on disk.
    pub fn revert_pictures(&mut self) {
        if self.edit_selection(|file| file.edited.images = file.original.images.clone()) {
            self.refresh_pictures();
        }
    }

    /// The image bytes of the shown picture with `hash` (see [`Self::pictures`]).
    #[must_use]
    pub fn picture_data(&self, hash: u64) -> Option<Vec<u8>> {
        self.table_files()
            .iter()
            .flat_map(|f| f.edited.images.iter())
            .find(|p| self.picture_hashes.peek(p) == hash)
            .map(|p| p.data.to_vec())
    }

    // --- Removing and clearing -----------------------------------------------------

    /// Removes the selected files. Returns `false` when the files have
    /// unsaved edits and [`Confirm`] was raised instead.
    pub fn request_remove_selected(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        let ids: Vec<FileId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| {
                self.file(*id)
                    .is_some_and(|f| f.status != FileStatus::Saving)
            })
            .collect();
        if ids.is_empty() {
            return true;
        }
        let unsaved = ids
            .iter()
            .any(|id| self.file(*id).is_some_and(TagFile::has_unsaved_edits));
        if unsaved {
            self.confirm = Some(Confirm::Remove(ids));
            return false;
        }
        self.remove_files(&ids);
        true
    }

    /// Removes every file. Returns `false` when [`Confirm`] was raised.
    pub fn request_clear(&mut self) -> bool {
        if self.is_busy() {
            return false;
        }
        if self.unsaved_count() > 0 {
            self.confirm = Some(Confirm::ClearAll);
            return false;
        }
        self.clear();
        true
    }

    /// Reads the selected files (every file when nothing is selected) from
    /// disk again and drops their edits, as when they are added anew.
    /// Returns the read to run; `None` when [`Confirm`] was raised because
    /// some of them have unsaved edits, or there is nothing to reload.
    pub fn request_reload(&mut self) -> Option<LoadRequest> {
        if self.is_busy() {
            return None;
        }
        let ids: Vec<FileId> = if self.selection.is_empty() {
            self.display.clone()
        } else {
            self.selected_order.clone()
        }
        .into_iter()
        .filter(|id| {
            self.file(*id)
                .is_some_and(|f| f.status != FileStatus::Saving)
        })
        .collect();
        if ids.is_empty() {
            return None;
        }
        if ids
            .iter()
            .any(|id| self.file(*id).is_some_and(TagFile::has_unsaved_edits))
        {
            self.confirm = Some(Confirm::Reload(ids));
            return None;
        }
        self.reload_files(&ids)
    }

    fn reload_files(&mut self, ids: &[FileId]) -> Option<LoadRequest> {
        let paths: Vec<PathBuf> = ids
            .iter()
            .filter_map(|id| self.file(*id).map(|f| f.path.clone()))
            .collect();
        self.remove_files(ids);
        self.begin_load(paths, true, None)
    }

    /// The user agreed to lose the unsaved edits. Returns the read of files
    /// to reload, when that is what was asked.
    pub fn accept_confirm(&mut self) -> Option<LoadRequest> {
        match self.confirm.take() {
            Some(Confirm::ClearAll) if !self.is_busy() => self.clear(),
            Some(Confirm::Remove(ids)) => self.remove_files(&ids),
            Some(Confirm::Reload(ids)) if !self.is_busy() => return self.reload_files(&ids),
            _ => {}
        }
        None
    }

    pub fn cancel_confirm(&mut self) {
        self.confirm = None;
    }

    fn remove_files(&mut self, ids: &[FileId]) {
        let doomed: HashSet<FileId> = ids.iter().copied().collect();
        self.files
            .retain(|f| !doomed.contains(&f.id) || f.status == FileStatus::Saving);
        self.reindex();
        self.undo.forget(&doomed);
        for id in ids {
            self.selection.remove(id);
        }
        if let Some(lookup) = &mut self.lookup {
            lookup.targets.retain(|t| !doomed.contains(t));
            lookup.baseline.retain(|f, _| !doomed.contains(f));
            lookup.applied_tags.retain(|f, _| !doomed.contains(f));
            if lookup.targets.is_empty() {
                self.lookup = None;
            }
        }
        self.refresh_all();
    }

    fn clear(&mut self) {
        self.files.clear();
        self.reindex();
        self.selection.clear();
        self.anchor = None;
        self.cancel_load();
        self.lookup = None;
        self.scan = None;
        self.submit = None;
        self.confirm = None;
        self.edit_buffer = None;
        self.undo.clear();
        self.refresh_all();
    }

    // --- Saving ------------------------------------------------------------------------

    /// Stops reading files: those still queued are never read and what is on
    /// its way is dropped. Files already added stay.
    pub fn cancel_load(&mut self) {
        renew(&mut self.load_cancel);
        self.load_generation += 1;
        self.loading = 0;
        self.in_flight.clear();
        self.select_paths.clear();
        self.select_known.clear();
        self.replace_selection = false;
        self.pending_action = None;
    }

    /// Marks every file with unsaved edits as being written and returns what
    /// to write. A file that changed on disk since it was read is refused
    /// when the job runs; see [`Self::begin_save_with`].
    pub fn begin_save(&mut self) -> Vec<SaveJob> {
        self.begin_save_with(SaveMode::Careful)
    }

    /// [`Self::begin_save`], choosing what happens to files that changed on
    /// disk meanwhile.
    pub fn begin_save_with(&mut self, mode: SaveMode) -> Vec<SaveJob> {
        if self.save.is_some() || self.renaming {
            return Vec::new();
        }
        self.undo.seal();
        let spec = Arc::new(SaveSpec {
            options: self.settings.write.to_options(),
            preserve_timestamps: self.settings.preserve_timestamps,
            verify: self.settings.verify_after_save,
        });
        let mut batch = SaveBatch::default();
        let mut jobs = Vec::new();
        for file in self
            .files
            .iter_mut()
            .filter(|f| Self::savable(f) && (mode == SaveMode::Careful || f.conflict))
        {
            file.status = FileStatus::Saving;
            batch.album_keys.insert(library_album_key(&file.original));
            batch.album_keys.insert(library_album_key(&file.edited));
            jobs.push(SaveJob {
                file: file.id,
                path: file.path.clone(),
                tags: file.edited.clone(),
                spec: Arc::clone(&spec),
                expected: match mode {
                    SaveMode::Careful => file.stamp,
                    SaveMode::Overwrite => None,
                },
                cancel: batch.cancel.clone(),
            });
        }
        batch.pending = jobs.len();
        batch.total = jobs.len();
        if jobs.is_empty() {
            return jobs;
        }
        self.save = Some(batch);
        jobs
    }

    /// Stops the running save: files not written yet stay modified. A write
    /// in progress finishes, so no file is left half-written.
    pub fn cancel_save(&mut self) {
        if let Some(batch) = &self.save {
            batch.cancel.cancel();
        }
    }

    /// Takes a written file's new state from the read-back (or the written
    /// tags) and remembers what it was before, to undo the save.
    fn record_saved(f: &mut TagFile, saved: SavedFile) {
        let before = std::mem::replace(&mut f.original, saved.tags.clone());
        f.before_save = Some(before);
        f.edited = saved.tags;
        f.stamp = saved.stamp.or(f.stamp);
        f.duration_secs = saved.duration_secs.or(f.duration_secs);
        f.altered = saved.altered;
        f.conflict = false;
        f.assignment = None;
        f.status = FileStatus::Saved;
    }

    /// Records the result of writing `file`. Returns the batch summary when
    /// that was the last write of the batch.
    pub fn finish_save(
        &mut self,
        file: FileId,
        result: Result<SavedFile, SaveError>,
    ) -> Option<SaveSummary> {
        let Some(batch) = self.save.as_mut() else {
            // The batch was dropped by `abort_jobs`, but a write that still
            // finished is on disk: record it and let the library refresh.
            let saved = result.ok()?;
            let f = self.file_mut(file)?;
            let album_keys: Vec<String> = [
                library_album_key(&f.original),
                library_album_key(&saved.tags),
            ]
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
            let altered = vec![(f.path.clone(), saved.altered.clone())];
            Self::record_saved(f, saved);
            let written = vec![f.path.clone()];
            self.lookup_forget(&[file]);
            self.refresh_all();
            return Some(SaveSummary {
                written,
                failed: 0,
                conflicts: 0,
                cancelled: 0,
                altered: altered.into_iter().filter(|(_, a)| !a.is_empty()).collect(),
                album_keys,
            });
        };
        batch.pending = batch.pending.saturating_sub(1);
        let mut saved_file = None;
        if let Some(f) = self.index.get(&file).and_then(|&i| self.files.get_mut(i)) {
            match result {
                Ok(saved) => {
                    batch.album_keys.insert(library_album_key(&saved.tags));
                    if !saved.altered.is_empty() {
                        batch.altered.push((f.path.clone(), saved.altered.clone()));
                    }
                    Self::record_saved(f, saved);
                    batch.written.push(f.path.clone());
                    saved_file = Some(f.id);
                }
                Err(SaveError::Cancelled) => {
                    f.status = FileStatus::Modified;
                    batch.cancelled += 1;
                }
                Err(SaveError::ChangedOnDisk) => {
                    f.conflict = true;
                    f.status = FileStatus::Error(SaveError::ChangedOnDisk.to_string());
                    batch.conflicts += 1;
                }
                Err(error) => {
                    f.status = FileStatus::Error(error.to_string());
                    batch.failed += 1;
                }
            }
        } else {
            batch.failed += 1;
        }
        let pending = batch.pending;
        if let Some(id) = saved_file {
            self.lookup_forget(&[id]);
        }
        if pending > 0 {
            // The table is brought up to date once, when the batch is done.
            return None;
        }
        let batch = self.save.take()?;
        self.refresh_all();
        Some(SaveSummary {
            written: batch.written,
            failed: batch.failed,
            conflicts: batch.conflicts,
            cancelled: batch.cancelled,
            altered: batch.altered,
            album_keys: batch.album_keys.into_iter().collect(),
        })
    }

    /// Files whose last save can be undone.
    #[must_use]
    pub fn undoable_saves(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.before_save.is_some() && f.status == FileStatus::Saved)
            .count()
    }

    /// Puts the tags every file had before its last save back as edits and
    /// returns the jobs writing them: the save of the files is undone. Files
    /// edited since their save are left alone.
    pub fn begin_undo_save(&mut self) -> Vec<SaveJob> {
        if self.save.is_some() || self.renaming {
            return Vec::new();
        }
        let before = self.edited_snapshot(|f| f.status == FileStatus::Saved);
        for file in &mut self.files {
            if file.status == FileStatus::Saved
                && let Some(previous) = file.before_save.take()
            {
                file.edited = previous;
                file.refresh_status();
            }
        }
        // The restored tags are an edit like any other: undoing the undo
        // brings the saved tags back (and they are written again on save).
        self.record_since(before);
        self.refresh_all();
        self.begin_save()
    }

    /// Forgets the earlier tags of files that were just written: a release
    /// applied before the save is not something to switch back from.
    fn lookup_forget(&mut self, ids: &[FileId]) {
        if let Some(lookup) = &mut self.lookup {
            for id in ids {
                lookup.baseline.remove(id);
                lookup.applied_tags.remove(id);
            }
        }
    }

    // --- Lookup ------------------------------------------------------------------------

    /// The files a lookup or scan works on: the selected editable files in
    /// display order, or every editable file when nothing is selected.
    #[must_use]
    pub fn target_files(&self) -> Vec<FileId> {
        let selected: Vec<FileId> = self
            .selected_order
            .iter()
            .copied()
            .filter(|id| self.file(*id).is_some_and(TagFile::is_editable))
            .collect();
        if !selected.is_empty() {
            return selected;
        }
        if !self.selection.is_empty() {
            return Vec::new();
        }
        self.display
            .iter()
            .copied()
            .filter(|id| self.file(*id).is_some_and(TagFile::is_editable))
            .collect()
    }

    fn files_of(&self, ids: &[FileId]) -> Vec<&TagFile> {
        ids.iter().filter_map(|id| self.file(*id)).collect()
    }

    /// Opens a lookup for the target files and returns the search to run.
    /// `None` when there is nothing to look up or nothing searchable.
    pub fn begin_lookup(&mut self) -> Option<SearchRequest> {
        let targets = self.target_files();
        if targets.is_empty() {
            return None;
        }
        let query = release::lookup_query(&self.files_of(&targets));
        let request = self.request_id();
        self.lookup = Some(LookupState {
            source: LookupSource::Search,
            provider: Source::MusicBrainz,
            targets,
            artist: query.artist.clone(),
            album: query.album.clone(),
            track_count: query.tracks,
            title: query.title,
            release_id: query.release_id,
            barcode: query.barcode,
            catalog_number: query.catalog_number,
            candidates: Remote::Idle,
            chosen: None,
            release: Remote::Idle,
            plan: None,
            cover: Remote::Idle,
            extra_covers: Vec::new(),
            versions: Remote::Idle,
            versions_group: None,
            acoustid_choice: None,
            use_cover: true,
            keep: BTreeSet::new(),
            search_request: request,
            release_request: 0,
            cover_request: 0,
            versions_request: 0,
            search_cancel: CancelToken::new(),
            release_cancel: CancelToken::new(),
            cover_cancel: CancelToken::new(),
            versions_cancel: CancelToken::new(),
            cover_target: CoverTarget::Matched,
            baseline: HashMap::new(),
            applied_tags: HashMap::new(),
            hints: HashMap::new(),
        });
        self.search_now()
    }

    pub fn set_query_artist(&mut self, artist: String) {
        if let Some(lookup) = &mut self.lookup {
            lookup.artist = artist;
        }
    }

    pub fn set_query_album(&mut self, album: String) {
        if let Some(lookup) = &mut self.lookup {
            lookup.album = album;
        }
    }

    /// Runs the lookup's (possibly edited) query again.
    pub fn search_again(&mut self) -> Option<SearchRequest> {
        self.search_now()
    }

    fn search_now(&mut self) -> Option<SearchRequest> {
        let request = self.request_id();
        let lookup = self.lookup.as_ref()?;
        let query = LookupQuery {
            artist: lookup.artist.clone(),
            album: lookup.album.clone(),
            tracks: lookup.track_count,
            title: lookup.title.clone(),
            release_id: lookup.release_id.clone(),
            barcode: lookup.barcode.clone(),
            catalog_number: lookup.catalog_number.clone(),
        };
        let files = self.files_of(&lookup.targets);
        let context = lookup::Context {
            cluster: release::cluster_metadata(&files, &query),
            file_count: files.len(),
            settings: self.settings.metadata.clone(),
        };
        let lookup = self.lookup.as_mut()?;
        if query.is_empty() {
            lookup.candidates = Remote::Idle;
            return None;
        }
        // A pasted release link says which catalogue it belongs to.
        if let Some(id) = ReleaseId::parse(&query.release_id) {
            lookup.provider = id.source;
        }
        lookup.search_request = request;
        lookup.candidates = Remote::Loading;
        Some(SearchRequest {
            request,
            provider: lookup.provider,
            query,
            context,
            cancel: renew(&mut lookup.search_cancel),
        })
    }

    /// Searches `provider`'s catalogue instead; the candidates of the other
    /// one are dropped. `None` when it is already the one searched.
    pub fn set_provider(&mut self, provider: Source) -> Option<SearchRequest> {
        let lookup = self.lookup.as_mut()?;
        if lookup.provider == provider {
            return None;
        }
        lookup.provider = provider;
        // The pasted link, if any, was for the other catalogue.
        if ReleaseId::parse(&lookup.release_id).is_some_and(|id| id.source != provider) {
            lookup.release_id.clear();
        }
        renew(&mut lookup.search_cancel);
        lookup.candidates = Remote::Idle;
        self.search_now()
    }

    /// Sets the barcode the search looks for (digits; empty to ignore it).
    pub fn set_query_barcode(&mut self, barcode: String) {
        if let Some(lookup) = &mut self.lookup {
            lookup.barcode = barcode;
        }
    }

    /// Sets the catalogue number the search looks for.
    pub fn set_query_catalog_number(&mut self, catalog_number: String) {
        if let Some(lookup) = &mut self.lookup {
            lookup.catalog_number = catalog_number;
        }
    }

    /// Sets the release the search looks for directly: a MusicBrainz release
    /// id or URL.
    pub fn set_query_release_id(&mut self, release_id: String) {
        if let Some(lookup) = &mut self.lookup {
            lookup.release_id = release_id;
        }
    }

    /// Records the candidates of a finished search.
    pub fn finish_search(&mut self, request: u64, result: Result<Vec<ReleaseCandidate>, String>) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        if lookup.search_request != request {
            tracing::debug!(request, "dropping stale release search");
            return;
        }
        lookup.candidates = match result {
            Ok(candidates) => Remote::Ready(candidates),
            Err(error) => Remote::Failed(error),
        };
    }

    /// The user chose a release from the candidates: returns the fetch to run.
    pub fn choose_release(&mut self, release_id: &str) -> Option<ReleaseRequest> {
        let request = self.request_id();
        let lookup = self.lookup.as_mut()?;
        lookup.chosen = Some(release_id.to_owned());
        lookup.release = Remote::Loading;
        lookup.plan = None;
        lookup.cover = Remote::Idle;
        lookup.release_request = request;
        Some(ReleaseRequest {
            request,
            release_id: release_id.to_owned(),
            settings: Arc::new(self.settings.metadata.clone()),
            cancel: renew(&mut lookup.release_cancel),
        })
    }

    /// "Other versions": lists the releases of the chosen release's group.
    /// `None` when there is no such release, or the list is there already.
    pub fn begin_versions(&mut self) -> Option<VersionsRequest> {
        let request = self.request_id();
        let lookup = self.lookup.as_mut()?;
        if lookup.versions.is_loading() {
            return None;
        }
        let group = lookup.release_group_id()?.to_owned();
        if lookup.versions_group.as_deref() == Some(group.as_str())
            && matches!(lookup.versions, Remote::Ready(_))
        {
            return None;
        }
        lookup.versions = Remote::Loading;
        lookup.versions_group = Some(group.clone());
        lookup.versions_request = request;
        Some(VersionsRequest {
            request,
            release_group_id: group,
            cancel: renew(&mut lookup.versions_cancel),
        })
    }

    /// Records the versions of a finished listing.
    pub fn finish_versions(&mut self, request: u64, result: Result<Vec<ReleaseVersion>, String>) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        if lookup.versions_request != request {
            tracing::debug!(request, "dropping stale version list");
            return;
        }
        lookup.versions = match result {
            Ok(versions) => Remote::Ready(versions),
            Err(error) => Remote::Failed(error),
        };
    }

    /// A fetched release: match the files to it and apply its tags to their
    /// edits (the previous release's, if any, is replaced). Closes the scan
    /// that asked for it, and returns the cover download the release wants
    /// when `use_cover`. A release nobody is waiting for any more (replaced
    /// or cancelled) changes nothing.
    pub fn finish_release(
        &mut self,
        request: u64,
        result: Result<Release, String>,
        use_cover: bool,
    ) -> Option<CoverRequest> {
        let lookup = self.lookup.as_mut()?;
        if lookup.release_request != request {
            tracing::debug!(request, "dropping stale release");
            return None;
        }
        let from_scan = lookup.source == LookupSource::AcoustId;
        self.apply_fetched_release(result);
        if from_scan {
            self.finish_scan_release();
        }
        self.take_cover_request(use_cover)
    }

    fn apply_fetched_release(&mut self, result: Result<Release, String>) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        match result {
            Err(error) => {
                lookup.release = Remote::Failed(error);
                lookup.plan = None;
            }
            Ok(release) => {
                let release = Arc::new(release);
                lookup.release = Remote::Ready(Arc::clone(&release));
                // The listed versions belong to one release group.
                if lookup.release_group_id() != lookup.versions_group.as_deref() {
                    renew(&mut lookup.versions_cancel);
                    lookup.versions = Remote::Idle;
                    lookup.versions_group = None;
                }
                let targets = lookup.targets.clone();
                let hints = lookup.hints.clone();
                let files: Vec<&TagFile> = targets.iter().filter_map(|id| self.file(*id)).collect();
                let plan = release::plan_release(&files, &release, &hints);
                if let Some(lookup) = &mut self.lookup {
                    lookup.plan = Some(plan);
                }
                self.apply_plan();
            }
        }
    }

    /// Writes the plan's tags into the target files' edits. Each file starts
    /// from the edits it had before any release was applied, loses the fields
    /// of the release it was tagged from (except the preserved ones) and gets
    /// the new track's; what the user typed since the lookup last wrote is
    /// put back on top.
    fn apply_plan(&mut self) {
        let preserved = self.settings.preserved_tags.clone();
        let Some(lookup) = self.lookup.as_mut() else {
            return;
        };
        let Some(plan) = lookup.plan.as_ref() else {
            return;
        };
        let release = Arc::clone(&plan.release);
        let before: Vec<(FileId, Metadata)> = plan
            .entries
            .iter()
            .filter_map(|e| self.files.iter().find(|f| f.id == e.file))
            .filter(|f| f.status != FileStatus::Saving)
            .map(|f| (f.id, f.edited.clone()))
            .collect();
        for entry in &plan.entries {
            let Some(file) = self
                .index
                .get(&entry.file)
                .and_then(|&i| self.files.get_mut(i))
            else {
                continue;
            };
            if file.status == FileStatus::Saving {
                continue;
            }
            let manual = lookup
                .applied_tags
                .get(&file.id)
                .map(|applied| release::ManualEdits::between(applied, &file.edited));
            let base = lookup
                .baseline
                .entry(file.id)
                .or_insert_with(|| file.edited.clone())
                .clone();
            let kept = base.clone();
            let mut tags = match &entry.assignment {
                Some(assignment) => release::tags_for(
                    &base,
                    &release,
                    assignment,
                    file.acoustid.as_ref(),
                    &preserved,
                ),
                None => {
                    let mut tags = base;
                    if let Some(hit) = &file.acoustid {
                        tags.set(keys::ACOUSTID_ID, hit.acoustid.as_str());
                        if let [recording] = hit.recording_ids.as_slice() {
                            tags.set(keys::MUSICBRAINZ_RECORDINGID, recording.as_str());
                        }
                    }
                    tags
                }
            };
            // Fields the user chose to keep stay as they were.
            for key in &lookup.keep {
                tags.set_all(key, kept.get_all(key).iter().cloned());
            }
            lookup.applied_tags.insert(file.id, tags.clone());
            if let Some(manual) = manual {
                tags = manual.reapply(tags);
            }
            file.edited = tags;
            file.assignment = entry.assignment.clone();
            file.refresh_status();
        }
        self.record_since(before);
        self.edit_buffer = None;
        self.refresh_rows();
        self.refresh_pictures();
    }

    /// The Cover Art Archive fetch the applied release wants: its front
    /// cover, when the release has one and covers are enabled. Call after a
    /// release was applied; hands the work out once.
    pub fn take_cover_request(&mut self, use_cover: bool) -> Option<CoverRequest> {
        let request = self.request_id();
        let lookup = self.lookup.as_mut()?;
        lookup.use_cover = use_cover;
        if !use_cover || !matches!(lookup.cover, Remote::Idle) {
            return None;
        }
        let release = lookup.release.ready()?;
        let settings = &self.settings.cover;
        let (release_group_id, archive) = match &release.artwork {
            Artwork::CoverArtArchive {
                release_group_id,
                archive,
                ..
            } => (release_group_id, archive),
            Artwork::Discogs(images) => {
                let Some(url) = discogs_cover_url(images) else {
                    lookup.cover = Remote::Ready(None);
                    return None;
                };
                let covers = CoverRequest {
                    request,
                    source: CoverSource::Discogs { url },
                    settings: settings.clone(),
                    cancel: renew(&mut lookup.cover_cancel),
                };
                lookup.cover = Remote::Loading;
                lookup.cover_target = CoverTarget::Matched;
                lookup.cover_request = request;
                return Some(covers);
            }
            Artwork::None => {
                lookup.cover = Remote::Ready(None);
                return None;
            }
        };
        let has_front = archive.is_some_and(|a| a.front);
        let wants_more = !settings.extra_types.is_empty() && archive.is_some_and(|a| a.count > 0);
        let group_front = settings.release_group_fallback && release_group_id.is_some();
        if !has_front && !wants_more && !group_front {
            lookup.cover = Remote::Ready(None);
            return None;
        }
        let covers = CoverRequest {
            request,
            source: CoverSource::Archive {
                release_id: release.id.id.clone(),
                release_group_id: release_group_id.clone(),
            },
            settings: settings.clone(),
            cancel: renew(&mut lookup.cover_cancel),
        };
        lookup.cover = Remote::Loading;
        lookup.cover_target = CoverTarget::Matched;
        lookup.cover_request = request;
        Some(covers)
    }

    /// "Fetch cover" for the selected files: applies the release's front
    /// cover now when it is already downloaded, else returns the download.
    pub fn fetch_cover_for_selection(&mut self) -> Option<CoverRequest> {
        let request = self.request_id();
        let lookup = self.lookup.as_mut()?;
        match &lookup.cover {
            Remote::Ready(Some(picture)) => {
                let picture = picture.clone();
                self.apply_cover(&picture, CoverTarget::Selection);
                return None;
            }
            Remote::Loading => {
                lookup.cover_target = CoverTarget::Selection;
                return None;
            }
            Remote::Ready(None) => return None,
            Remote::Idle | Remote::Failed(_) => {}
        }
        let release = lookup.release.ready()?;
        let source = match &release.artwork {
            Artwork::CoverArtArchive {
                release_group_id, ..
            } => CoverSource::Archive {
                release_id: release.id.id.clone(),
                release_group_id: release_group_id.clone(),
            },
            Artwork::Discogs(images) => CoverSource::Discogs {
                url: discogs_cover_url(images)?,
            },
            Artwork::None => return None,
        };
        lookup.cover = Remote::Loading;
        lookup.cover_target = CoverTarget::Selection;
        lookup.cover_request = request;
        Some(CoverRequest {
            request,
            source,
            settings: self.settings.cover.clone(),
            cancel: renew(&mut lookup.cover_cancel),
        })
    }

    /// A downloaded cover: it replaces the front cover of the files it was
    /// requested for.
    pub fn finish_cover(&mut self, request: u64, result: Result<Covers, String>) {
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        if lookup.cover_request != request {
            tracing::debug!(request, "dropping stale cover");
            return;
        }
        let target = lookup.cover_target;
        match result {
            Ok(covers) => {
                lookup.cover = Remote::Ready(covers.front.clone());
                lookup.extra_covers.clone_from(&covers.extras);
                if let Some(picture) = &covers.front {
                    self.apply_cover(picture, target);
                }
                for picture in &covers.extras {
                    self.apply_cover(picture, target);
                }
            }
            Err(error) => lookup.cover = Remote::Failed(error),
        }
    }

    fn apply_cover(&mut self, picture: &CoverImage, target: CoverTarget) {
        match target {
            CoverTarget::Selection => {
                self.edit_selection(|file| edit::set_cover(&mut file.edited, picture));
            }
            CoverTarget::Matched => {
                let Some(plan) = self.lookup.as_ref().and_then(|l| l.plan.as_ref()) else {
                    return;
                };
                let matched: HashSet<FileId> = plan
                    .entries
                    .iter()
                    .filter(|e| e.assignment.is_some())
                    .map(|e| e.file)
                    .collect();
                let before = self
                    .edited_snapshot(|f| matched.contains(&f.id) && f.status != FileStatus::Saving);
                let mut applied = self.lookup.as_mut().map(|l| &mut l.applied_tags);
                for file in self
                    .files
                    .iter_mut()
                    .filter(|f| matched.contains(&f.id) && f.status != FileStatus::Saving)
                {
                    edit::set_cover(&mut file.edited, picture);
                    if let Some(tags) = applied.as_mut().and_then(|a| a.get_mut(&file.id)) {
                        tags.images.clone_from(&file.edited.images);
                    }
                    file.refresh_status();
                }
                self.record_since(before);
            }
        }
        self.refresh_pictures();
    }

    /// Undoes the applied release: the targets' edits go back to what they
    /// were before it, and the release is dropped (the candidates stay).
    pub fn discard_release(&mut self) {
        let Some(lookup) = self.lookup.as_mut() else {
            return;
        };
        let baseline = std::mem::take(&mut lookup.baseline);
        let applied = std::mem::take(&mut lookup.applied_tags);
        lookup.keep.clear();
        lookup.chosen = None;
        lookup.release = Remote::Idle;
        lookup.plan = None;
        lookup.cover = Remote::Idle;
        lookup.release_request = 0;
        lookup.cover_request = 0;
        renew(&mut lookup.versions_cancel);
        lookup.versions = Remote::Idle;
        lookup.versions_group = None;
        let before = self.edited_snapshot(|f| baseline.contains_key(&f.id));
        for (id, tags) in baseline {
            if let Some(file) = self.file_mut(id).filter(|f| f.status != FileStatus::Saving) {
                file.edited = match applied.get(&id) {
                    Some(applied) => {
                        release::ManualEdits::between(applied, &file.edited).reapply(tags)
                    }
                    None => tags,
                };
                file.assignment = None;
                file.refresh_status();
            }
        }
        self.record_since(before);
        self.edit_buffer = None;
        self.refresh_rows();
        self.refresh_pictures();
    }

    /// Hides the lookup panel; whatever it applied stays in the edits.
    pub fn close_lookup(&mut self) {
        self.lookup = None;
    }

    // --- AcoustID scan ----------------------------------------------------------------

    /// Starts scanning the target files; returns what to fingerprint.
    pub fn begin_scan(&mut self) -> Option<ScanStart> {
        let targets = self.target_files();
        if targets.is_empty() {
            return None;
        }
        let generation = self.request_id();
        let cancel = CancelToken::new();
        let files: Vec<(FileId, PathBuf)> = targets
            .iter()
            .filter_map(|id| self.file(*id).map(|f| (f.id, f.path.clone())))
            .collect();
        self.scan = Some(ScanState {
            files: targets,
            done: 0,
            identified: 0,
            failures: Vec::new(),
            phase: ScanPhase::Running,
            generation,
            hits: Vec::new(),
            cancel: cancel.clone(),
        });
        Some(ScanStart {
            generation,
            files,
            cancel,
        })
    }

    /// Resets every job in flight after a background job was lost (its
    /// result will never arrive) so the controls re-enable, and shows
    /// `error`. Results still on their way are dropped.
    pub fn abort_jobs(&mut self, error: &str) {
        self.cancel_load();
        self.cancel_scan();

        if self.submit.take().is_some() {
            for file in &mut self.files {
                if file.submission == SubmissionState::Pending {
                    file.submission = SubmissionState::Failed(error.to_owned());
                }
            }
        }

        if let Some(batch) = self.save.take() {
            batch.cancel.cancel();
            for file in &mut self.files {
                if file.status == FileStatus::Saving {
                    file.status = FileStatus::Modified;
                }
            }
        }

        let ids = [self.request_id(), self.request_id(), self.request_id()];
        if let Some(lookup) = &mut self.lookup {
            lookup.search_request = ids[0];
            lookup.release_request = ids[1];
            lookup.cover_request = ids[2];
            renew(&mut lookup.search_cancel);
            renew(&mut lookup.release_cancel);
            renew(&mut lookup.cover_cancel);
            if lookup.candidates.is_loading() {
                lookup.candidates = Remote::Failed(error.to_owned());
            }
            if lookup.release.is_loading() {
                lookup.release = Remote::Failed(error.to_owned());
            }
            if lookup.cover.is_loading() {
                lookup.cover = Remote::Failed(error.to_owned());
            }
        }

        self.set_notice(true, error);
    }

    /// Abandons the running scan; results still on their way are dropped.
    pub fn cancel_scan(&mut self) {
        if let Some(scan) = &mut self.scan
            && matches!(scan.phase, ScanPhase::Running | ScanPhase::Resolving)
        {
            scan.phase = ScanPhase::Cancelled;
            scan.generation = 0;
            scan.cancel.cancel();
        }
    }

    /// Stops the lookup's requests that are still running (search, release
    /// and cover): their results are dropped and what was loading becomes
    /// idle, so the panel can be used again.
    pub fn cancel_lookup(&mut self) {
        let ids = [
            self.request_id(),
            self.request_id(),
            self.request_id(),
            self.request_id(),
        ];
        let Some(lookup) = &mut self.lookup else {
            return;
        };
        if lookup.candidates.is_loading() {
            lookup.search_request = ids[0];
            renew(&mut lookup.search_cancel);
            lookup.candidates = Remote::Idle;
        }
        if lookup.release.is_loading() {
            lookup.release_request = ids[1];
            renew(&mut lookup.release_cancel);
            lookup.release = Remote::Idle;
            lookup.chosen = None;
        }
        if lookup.cover.is_loading() {
            lookup.cover_request = ids[2];
            renew(&mut lookup.cover_cancel);
            lookup.cover = Remote::Idle;
        }
        if lookup.versions.is_loading() {
            lookup.versions_request = ids[3];
            renew(&mut lookup.versions_cancel);
            lookup.versions = Remote::Idle;
            lookup.versions_group = None;
        }
        if let Some(scan) = &mut self.scan
            && scan.phase == ScanPhase::Resolving
        {
            scan.phase = ScanPhase::Cancelled;
        }
    }

    /// Records one file's scan result; when it was the last, picks the
    /// release (see [`pick::choose_release`]) and opens a lookup on it.
    pub fn finish_scan_file(
        &mut self,
        generation: u64,
        file: FileId,
        result: ScanFileResult,
    ) -> ScanStep {
        let Some(scan) = &mut self.scan else {
            return ScanStep::Pending;
        };
        if scan.generation != generation
            || scan.phase != ScanPhase::Running
            || !scan.files.contains(&file)
        {
            return ScanStep::Pending;
        }
        scan.done += 1;

        let mut hit: Option<(LookupResult, AcoustIdHit)> = None;
        let mut fingerprint = None;
        match result.fingerprint {
            Ok(fp) => fingerprint = Some(Arc::new(fp)),
            Err(error) => scan.failures.push((file, error)),
        }
        match result.lookup {
            Some(Ok(results)) => {
                if let Some(best) = pick::best_result(&results) {
                    let recording_ids = best.recordings.iter().map(|r| r.id.clone()).collect();
                    hit = Some((
                        best.clone(),
                        AcoustIdHit {
                            acoustid: best.acoustid.clone(),
                            recording_ids,
                        },
                    ));
                }
            }
            Some(Err(error)) => scan.failures.push((file, error)),
            None => {}
        }
        if let Some((best, _)) = &hit {
            scan.identified += 1;
            scan.hits.push((file, best.clone()));
        }
        let finished = scan.done >= scan.files.len();

        if let Some(f) = self.file_mut(file) {
            if let Some(fp) = fingerprint {
                f.fingerprint = Some(fp);
            }
            if let Some((_, hit)) = hit {
                f.acoustid = Some(hit);
            }
        }
        if !finished {
            return ScanStep::Pending;
        }
        self.finish_scan()
    }

    fn finish_scan(&mut self) -> ScanStep {
        let Some(scan) = &self.scan else {
            return ScanStep::NoMatch;
        };
        let choice = {
            let hits: Vec<pick::Hit<'_>> = scan
                .hits
                .iter()
                .filter_map(|(file, result)| {
                    Some(pick::Hit {
                        file: *file,
                        tags: &self.file(*file)?.original,
                        result,
                    })
                })
                .collect();
            pick::choose_release(&hits, scan.files.len(), &self.settings.metadata)
        };
        let Some(scan) = &mut self.scan else {
            return ScanStep::NoMatch;
        };
        let Some(choice) = choice else {
            scan.phase = ScanPhase::NoMatch;
            return ScanStep::NoMatch;
        };
        scan.phase = ScanPhase::Resolving;
        let targets = scan.files.clone();
        let hints: HashMap<FileId, Vec<String>> = scan
            .hits
            .iter()
            .map(|(file, result)| {
                (
                    *file,
                    result.recordings.iter().map(|r| r.id.clone()).collect(),
                )
            })
            .collect();

        let query = release::lookup_query(&self.files_of(&targets));
        let cancel = CancelToken::new();
        let request = self.request_id();
        self.lookup = Some(LookupState {
            source: LookupSource::AcoustId,
            provider: Source::MusicBrainz,
            targets,
            artist: query.artist,
            album: query.album,
            track_count: query.tracks,
            title: query.title,
            release_id: query.release_id,
            barcode: query.barcode,
            catalog_number: query.catalog_number,
            candidates: Remote::Idle,
            chosen: Some(choice.release_id.clone()),
            release: Remote::Loading,
            plan: None,
            cover: Remote::Idle,
            extra_covers: Vec::new(),
            versions: Remote::Idle,
            versions_group: None,
            acoustid_choice: Some(choice.clone()),
            use_cover: true,
            keep: BTreeSet::new(),
            search_request: 0,
            release_request: request,
            cover_request: 0,
            versions_request: 0,
            search_cancel: CancelToken::new(),
            release_cancel: cancel.clone(),
            cover_cancel: CancelToken::new(),
            versions_cancel: CancelToken::new(),
            cover_target: CoverTarget::Matched,
            baseline: HashMap::new(),
            applied_tags: HashMap::new(),
            hints,
        });
        ScanStep::FetchRelease(ReleaseRequest {
            request,
            release_id: choice.release_id,
            settings: Arc::new(self.settings.metadata.clone()),
            cancel,
        })
    }

    /// The scan's release arrived (or failed): closes the scan.
    pub fn finish_scan_release(&mut self) {
        if let Some(scan) = &mut self.scan
            && scan.phase == ScanPhase::Resolving
        {
            scan.phase = ScanPhase::Done;
        }
    }

    // --- Submitting fingerprints -----------------------------------------------------------

    fn recording_id(file: &TagFile) -> Option<String> {
        file.edited
            .get(keys::MUSICBRAINZ_RECORDINGID)
            .filter(|id| tagcore::mb::is_mbid(id))
            .map(str::to_owned)
    }

    /// Files a submission would send: the selected files (every file when
    /// none is selected) that carry a MusicBrainz recording id.
    #[must_use]
    pub fn submittable(&self) -> usize {
        self.submit_targets().len()
    }

    fn submit_targets(&self) -> Vec<FileId> {
        self.display
            .iter()
            .copied()
            .filter(|id| self.selection.is_empty() || self.selection.contains(id))
            .filter(|id| {
                self.file(*id)
                    .is_some_and(|f| Self::recording_id(f).is_some())
            })
            .collect()
    }

    #[must_use]
    pub fn is_submitting(&self) -> bool {
        self.submit.is_some()
    }

    /// Marks the submittable files as being sent and returns the work.
    pub fn begin_submit(&mut self) -> Option<SubmitStart> {
        if self.submit.is_some() {
            return None;
        }
        let ids = self.submit_targets();
        if ids.is_empty() {
            return None;
        }
        let generation = self.request_id();
        let mut jobs = Vec::new();
        for id in ids {
            let Some(file) = self.file_mut(id) else {
                continue;
            };
            let Some(recording_id) = Self::recording_id(file) else {
                continue;
            };
            file.submission = SubmissionState::Pending;
            let mut tags = file.edited.clone();
            tags.images.clear();
            jobs.push(SubmitJob {
                file: id,
                path: file.path.clone(),
                tags,
                recording_id,
                fingerprint: file.fingerprint.clone(),
            });
        }
        let cancel = CancelToken::new();
        self.submit = Some(SubmitBatch {
            generation,
            pending: jobs.len(),
            cancel: cancel.clone(),
        });
        Some(SubmitStart {
            generation,
            jobs,
            cancel,
        })
    }

    /// Records the outcome of a submission batch.
    pub fn finish_submit(&mut self, generation: u64, results: Vec<SubmitResult>) {
        let Some(batch) = &mut self.submit else {
            return;
        };
        if batch.generation != generation {
            return;
        }
        batch.pending = batch.pending.saturating_sub(results.len());
        for result in results {
            let Some(file) = self
                .index
                .get(&result.file)
                .and_then(|&i| self.files.get_mut(i))
            else {
                continue;
            };
            if let Some(fp) = result.fingerprint {
                file.fingerprint = Some(Arc::new(fp));
            }
            file.submission = match result.outcome {
                Ok(()) => SubmissionState::Submitted,
                Err(error) => SubmissionState::Failed(error),
            };
        }
        if self.submit.as_ref().is_some_and(|b| b.pending == 0) {
            self.submit = None;
        }
    }

    /// Stops the running submission: nothing more is fingerprinted or sent,
    /// and the files that were waiting go back to "not submitted".
    pub fn cancel_submit(&mut self) {
        if self.submit.take().is_some() {
            for file in &mut self.files {
                if file.submission == SubmissionState::Pending {
                    file.submission = SubmissionState::NotSubmitted;
                }
            }
        }
    }

    /// Gives up on a submission that could not run at all (no key, no
    /// keyring…): its files go back to "not submitted".
    pub fn abort_submit(&mut self, generation: u64, error: &str) {
        let Some(batch) = &self.submit else { return };
        if batch.generation != generation {
            return;
        }
        for file in self
            .files
            .iter_mut()
            .filter(|f| f.submission == SubmissionState::Pending)
        {
            file.submission = SubmissionState::Failed(error.to_owned());
        }
        self.submit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tagcore::acoustid::{Recording, ReleaseRef};
    use tagcore::release::CaaSummary;
    use tagcore::release::{ReleaseId, Source};
    use tagcore::settings::MetadataSettings;

    fn candidate() -> ReleaseCandidate {
        ReleaseCandidate {
            id: ReleaseId {
                source: Source::MusicBrainz,
                id: "x".into(),
            },
            search_score: 100,
            metadata: Metadata::new(),
        }
    }

    fn fingerprint() -> Fingerprint {
        Fingerprint {
            fingerprint: "AQAA".into(),
            duration: Duration::from_secs(200),
        }
    }

    fn loaded(path: &str, tags: &[(&str, &str)]) -> LoadedFile {
        let mut set = Metadata::new();
        for (k, v) in tags {
            set.add(k, *v);
        }
        LoadedFile {
            path: PathBuf::from(path),
            read: Ok((Container::Flac, set)),
            duration_secs: Some(180.0),
            stamp: None,
            write_block: None,
        }
    }

    /// The result of a successful write of `job`.
    fn written(job: &SaveJob) -> Result<SavedFile, SaveError> {
        Ok(SavedFile {
            tags: job.tags.clone(),
            stamp: None,
            duration_secs: None,
            altered: Vec::new(),
        })
    }

    /// A state with `n` files of one album, none selected.
    fn state_with_album(n: u64) -> TaggerState {
        let mut state = TaggerState::new();
        let request = state
            .begin_load(
                (1..=n)
                    .map(|i| PathBuf::from(format!("/m/{i:02}.flac")))
                    .collect(),
                false,
                None,
            )
            .unwrap();
        state.finish_load(
            request.generation,
            (1..=n)
                .map(|i| {
                    loaded(
                        &format!("/m/{i:02}.flac"),
                        &[
                            (keys::ALBUMARTIST, "Artist"),
                            (keys::ALBUM, "Album"),
                            (keys::TITLE, &format!("Song {i}")),
                            (keys::TRACKNUMBER, &i.to_string()),
                        ],
                    )
                })
                .collect(),
        );
        state
    }

    #[test]
    fn loading_adds_files_groups_them_and_selects_when_asked() {
        let mut state = TaggerState::new();
        let req = state
            .begin_load(
                vec!["/a/1.flac".into(), "/a/2.flac".into()],
                true,
                Some(TagAction::LookUp),
            )
            .unwrap();
        assert_eq!(state.loading(), 2);
        assert!(
            state.take_ready_action().is_none(),
            "not before the files are read"
        );
        state.finish_load(
            req.generation,
            vec![
                loaded("/a/1.flac", &[(keys::ALBUM, "A")]),
                loaded("/a/2.flac", &[(keys::ALBUM, "A")]),
            ],
        );
        assert_eq!(state.files().len(), 2);
        assert_eq!(state.clusters().len(), 1);
        assert_eq!(state.selected_count(), 2);
        assert_eq!(state.take_ready_action(), Some(TagAction::LookUp));
        assert_eq!(state.take_ready_action(), None, "taken once");
    }

    #[test]
    fn already_loaded_paths_are_not_read_twice_but_are_selected() {
        let mut state = state_with_album(2);
        assert_eq!(state.selected_count(), 0);
        let req = state.begin_load(vec!["/m/01.flac".into()], true, Some(TagAction::Edit));
        assert!(req.is_none());
        assert_eq!(state.selected_count(), 1);
        assert_eq!(state.take_ready_action(), Some(TagAction::Edit));
    }

    #[test]
    fn a_load_cleared_in_the_meantime_is_dropped() {
        let mut state = TaggerState::new();
        let req = state
            .begin_load(vec!["/a.flac".into()], false, None)
            .unwrap();
        assert!(state.request_clear());
        state.finish_load(req.generation, vec![loaded("/a.flac", &[])]);
        assert!(state.is_empty());
        assert_eq!(state.loading(), 0);
    }

    #[test]
    fn unreadable_files_are_listed_read_only() {
        let mut state = TaggerState::new();
        let req = state.begin_load(vec!["/a.xyz".into()], true, None).unwrap();
        state.finish_load(
            req.generation,
            vec![LoadedFile {
                path: "/a.xyz".into(),
                read: Err("unsupported file".into()),
                duration_secs: None,
                stamp: None,
                write_block: None,
            }],
        );
        let file = &state.files()[0];
        assert!(!file.is_editable());
        assert!(!state.selection_editable());
        // Edits don't touch it.
        state.set_field_text(keys::TITLE, "x".into());
        assert!(state.files()[0].edited.is_empty());
    }

    #[test]
    fn typing_applies_to_every_selected_file_and_marks_them_modified() {
        let mut state = state_with_album(3);
        state.select_all();
        state.set_field_text(keys::ALBUM, "New Album".into());
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM) == Some("New Album"))
        );
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.status == FileStatus::Modified)
        );
        let row = state.rows().iter().find(|r| r.key == keys::ALBUM).unwrap();
        assert!(row.changed);
        assert_eq!(state.input_text(row), "New Album");
        // Titles still differ: the table says so and editing is not applied to them.
        let title = state.rows().iter().find(|r| r.key == keys::TITLE).unwrap();
        assert!(title.new.is_mixed());
    }

    #[test]
    fn only_the_selected_files_change() {
        let mut state = state_with_album(3);
        let first = state.display_order()[0];
        state.select_only(first);
        state.set_field_text(keys::GENRE, "Rock; Pop".into());
        assert_eq!(
            state.file(first).unwrap().edited.get_all(keys::GENRE),
            ["Rock", "Pop"]
        );
        assert_eq!(state.files().iter().filter(|f| f.is_dirty()).count(), 1);
    }

    #[test]
    fn the_text_box_keeps_what_was_typed_while_the_value_is_normalised() {
        let mut state = state_with_album(1);
        state.select_all();
        state.set_field_text(keys::GENRE, "Rock; ".into());
        let row = state
            .rows()
            .iter()
            .find(|r| r.key == keys::GENRE)
            .unwrap()
            .clone();
        assert_eq!(row.new.display(), "Rock");
        assert_eq!(
            state.input_text(&row),
            "Rock; ",
            "the trailing separator survives the keystroke"
        );
        // Moving the selection drops the buffer.
        state.clear_selection();
        state.select_all();
        let row = state
            .rows()
            .iter()
            .find(|r| r.key == keys::GENRE)
            .unwrap()
            .clone();
        assert_eq!(state.input_text(&row), "Rock");
    }

    #[test]
    fn reverting_and_deleting_fields() {
        let mut state = state_with_album(2);
        state.select_all();
        state.set_field_text(keys::ALBUM, "X".into());
        state.revert_field(keys::ALBUM);
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM) == Some("Album"))
        );
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.status == FileStatus::Unchanged)
        );
        state.delete_field(keys::ALBUM);
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM).is_none())
        );
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.status == FileStatus::Modified)
        );
        state.revert_selected();
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.status == FileStatus::Unchanged)
        );
    }

    #[test]
    fn the_add_field_form_validates_and_adds_known_and_custom_fields() {
        let mut state = state_with_album(2);
        assert_eq!(state.commit_add_field(), Err(AddFieldError::NoSelection));
        state.select_all();
        assert_eq!(state.commit_add_field(), Err(AddFieldError::NoKey));
        let genre = KNOWN_KEYS.iter().position(|k| *k == keys::GENRE);
        state.set_add_known(genre);
        assert_eq!(state.commit_add_field(), Err(AddFieldError::NoValue));
        state.set_add_value("Jazz; Blues".into());
        assert_eq!(state.commit_add_field(), Ok(()));
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get_all(keys::GENRE) == ["Jazz", "Blues"])
        );
        assert_eq!(*state.add_field(), AddFieldDraft::default());
        // A custom name wins over the dropdown and must be a legal name.
        state.set_add_custom("my field".into());
        state.set_add_value("1".into());
        assert_eq!(state.commit_add_field(), Err(AddFieldError::InvalidKey));
        state.set_add_custom("MyField".into());
        assert_eq!(state.commit_add_field(), Ok(()));
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get("myfield") == Some("1"))
        );
    }

    #[test]
    fn saving_walks_files_through_saving_to_saved_or_error() {
        let mut state = state_with_album(3);
        state.select_all();
        state.set_field_text(keys::TITLE, "Same".into());
        assert_eq!(state.savable_count(), 3);
        let jobs = state.begin_save();
        assert_eq!(jobs.len(), 3);
        assert!(state.files().iter().all(|f| f.status == FileStatus::Saving));
        assert!(
            state.begin_save().is_empty(),
            "no second batch while one runs"
        );
        // Locked while saving.
        state.set_field_text(keys::TITLE, "Other".into());
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::TITLE) == Some("Same"))
        );

        assert!(state.finish_save(jobs[0].file, written(&jobs[0])).is_none());
        assert!(
            state
                .finish_save(jobs[1].file, Err(SaveError::Failed("disk full".into())))
                .is_none()
        );
        let summary = state.finish_save(jobs[2].file, written(&jobs[2])).unwrap();
        assert_eq!(summary.written.len(), 2);
        assert_eq!(summary.failed, 1);
        assert!(
            summary
                .album_keys
                .contains(&CoverArt::album_key("Artist", "Album"))
        );

        let by_id = |id| state.file(id).unwrap();
        assert_eq!(by_id(jobs[0].file).status, FileStatus::Saved);
        assert_eq!(by_id(jobs[0].file).original.get(keys::TITLE), Some("Same"));
        assert_eq!(
            by_id(jobs[1].file).status,
            FileStatus::Error("disk full".into())
        );
        assert!(
            by_id(jobs[1].file).is_dirty(),
            "failed edits are kept for a retry"
        );
        assert!(!state.is_saving());
        // Editing a saved file makes it modified again; the failed one retries.
        assert_eq!(state.savable_count(), 1);
    }

    #[test]
    fn a_saved_file_becomes_modified_again_when_edited() {
        let mut state = state_with_album(1);
        state.select_all();
        state.set_field_text(keys::TITLE, "A".into());
        let jobs = state.begin_save();
        state.finish_save(jobs[0].file, written(&jobs[0]));
        assert_eq!(state.files()[0].status, FileStatus::Saved);
        state.set_field_text(keys::TITLE, "B".into());
        assert_eq!(state.files()[0].status, FileStatus::Modified);
        state.set_field_text(keys::TITLE, "A".into());
        assert_eq!(state.files()[0].status, FileStatus::Unchanged);
    }

    #[test]
    fn files_changed_on_disk_are_refused_but_can_be_overwritten_on_purpose() {
        let mut state = state_with_album(2);
        state.select_all();
        state.set_field_text(keys::TITLE, "T".into());
        let stamp = DiskStamp {
            modified: None,
            len: 5,
        };
        for file in &mut state.files {
            file.stamp = Some(stamp);
        }
        let jobs = state.begin_save();
        assert!(jobs.iter().all(|j| j.expected == Some(stamp)));
        state.finish_save(jobs[0].file, Err(SaveError::ChangedOnDisk));
        let summary = state.finish_save(jobs[1].file, written(&jobs[1])).unwrap();
        assert_eq!(
            (summary.written.len(), summary.conflicts, summary.failed),
            (1, 1, 0)
        );
        let stale = state.file(jobs[0].file).unwrap();
        assert!(stale.conflict && stale.is_dirty());
        assert!(matches!(stale.status, FileStatus::Error(_)));

        let retry = state.begin_save_with(SaveMode::Overwrite);
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].expected, None);
        let fresh = DiskStamp {
            modified: None,
            len: 9,
        };
        state.finish_save(
            retry[0].file,
            Ok(SavedFile {
                tags: retry[0].tags.clone(),
                stamp: Some(fresh),
                duration_secs: None,
                altered: Vec::new(),
            }),
        );
        let file = state.file(retry[0].file).unwrap();
        assert!(!file.conflict);
        assert_eq!(
            file.stamp,
            Some(fresh),
            "the next save compares with the new stamp"
        );
    }

    #[test]
    fn cancelling_a_save_leaves_unwritten_files_modified() {
        let mut state = state_with_album(2);
        state.select_all();
        state.set_field_text(keys::TITLE, "T".into());
        let jobs = state.begin_save();
        state.cancel_save();
        assert!(jobs.iter().all(|j| j.cancel.is_cancelled()));
        state.finish_save(jobs[0].file, written(&jobs[0]));
        let summary = state
            .finish_save(jobs[1].file, Err(SaveError::Cancelled))
            .unwrap();
        assert_eq!((summary.written.len(), summary.cancelled), (1, 1));
        assert_eq!(
            state.file(jobs[1].file).unwrap().status,
            FileStatus::Modified
        );
        assert!(!state.is_saving());
    }

    #[test]
    fn a_save_takes_the_files_state_from_the_read_back_and_reports_what_changed() {
        let mut state = state_with_album(1);
        state.select_all();
        state.set_field_text(keys::GENRE, "Rock; Pop".into());
        let jobs = state.begin_save();
        let mut back = jobs[0].tags.clone();
        back.set(keys::GENRE, "Rock/Pop");
        let summary = state
            .finish_save(
                jobs[0].file,
                Ok(SavedFile {
                    tags: back,
                    stamp: None,
                    duration_secs: Some(200.0),
                    altered: vec![keys::GENRE.to_owned()],
                }),
            )
            .unwrap();
        assert_eq!(summary.altered.len(), 1);
        let file = &state.files()[0];
        assert_eq!(file.edited.get(keys::GENRE), Some("Rock/Pop"));
        assert_eq!(
            file.status,
            FileStatus::Saved,
            "what is on disk is not edited"
        );
        assert_eq!(file.duration_secs, Some(200.0));
        assert_eq!(file.altered, [keys::GENRE]);
    }

    #[test]
    fn a_save_can_be_undone_by_writing_the_earlier_tags_back() {
        let mut state = state_with_album(2);
        state.select_all();
        let before: Vec<_> = state.files().iter().map(|f| f.original.clone()).collect();
        state.set_field_text(keys::TITLE, "New".into());
        let jobs = state.begin_save();
        for job in &jobs {
            state.finish_save(job.file, written(job));
        }
        assert_eq!(state.undoable_saves(), 2);
        // A file edited since is left alone.
        state.select_only(jobs[0].file);
        state.set_field_text(keys::TITLE, "Newer".into());
        let undo = state.begin_undo_save();
        assert_eq!(
            undo.len(),
            2,
            "the edited file is saved as it is, the other is undone"
        );
        let undone = undo.iter().find(|j| j.file == jobs[1].file).unwrap();
        assert_eq!(undone.tags, before[1]);
        let kept = undo.iter().find(|j| j.file == jobs[0].file).unwrap();
        assert_eq!(kept.tags.get(keys::TITLE), Some("Newer"));
    }

    #[test]
    fn undoing_a_save_is_one_step_of_the_edit_history() {
        let mut state = state_with_album(1);
        state.select_all();
        state.set_field_text(keys::TITLE, "New".into());
        let jobs = state.begin_save();
        state.finish_save(jobs[0].file, written(&jobs[0]));
        state.seal_edit();
        let undo = state.begin_undo_save();
        assert_eq!(undo.len(), 1);
        assert_ne!(undo[0].tags.get(keys::TITLE), Some("New"));
        // Ctrl+Z while the restoring write is not running takes the restore
        // back as an edit: the saved tags return.
        state.finish_save(undo[0].file, written(&undo[0]));
        assert!(state.undo());
        assert_eq!(state.files()[0].edited.get(keys::TITLE), Some("New"));
    }

    #[test]
    fn reloading_asks_before_dropping_edits_and_reads_the_files_again() {
        let mut state = state_with_album(3);
        state.select_only(state.files()[1].id);
        state.set_field_text(keys::TITLE, "Edited".into());
        assert!(state.request_reload().is_none());
        assert!(matches!(state.confirm(), Some(Confirm::Reload(ids)) if ids.len() == 1));
        assert_eq!(
            state.files().len(),
            3,
            "nothing is dropped before the answer"
        );

        let request = state.accept_confirm().expect("a read of the file");
        assert_eq!(request.paths, [PathBuf::from("/m/02.flac")]);
        assert_eq!(state.files().len(), 2);
        assert!(!state.can_undo(), "the dropped file leaves the history");
        state.finish_load(
            request.generation,
            vec![loaded("/m/02.flac", &[(keys::TITLE, "Song 2")])],
        );
        assert_eq!(state.files().len(), 3);
        assert_eq!(state.unsaved_count(), 0);
        assert_eq!(
            state.selected_ids().len(),
            1,
            "the reloaded file is selected"
        );

        // Clean files reload without asking; nothing selected means all.
        state.clear_selection();
        let request = state.request_reload().expect("every file is read again");
        assert_eq!(request.paths.len(), 3);
        assert!(state.confirm().is_none());
    }

    #[test]
    fn overwriting_writes_only_the_files_reported_as_changed() {
        let mut state = state_with_album(2);
        state.select_all();
        state.set_field_text(keys::TITLE, "T".into());
        let jobs = state.begin_save();
        state.finish_save(jobs[0].file, Err(SaveError::ChangedOnDisk));
        state.finish_save(jobs[1].file, Err(SaveError::Failed("read-only".to_owned())));
        assert_eq!(state.conflict_count(), 1);
        let retry = state.begin_save_with(SaveMode::Overwrite);
        assert_eq!(retry.len(), 1);
        assert_eq!(retry[0].file, jobs[0].file);
    }

    #[test]
    fn settings_reach_the_jobs_they_start() {
        let mut state = state_with_album(1);
        let settings = TaggerSettings {
            preserve_timestamps: true,
            verify_after_save: false,
            write: super::super::settings::WriteSettings {
                rating_email: String::new(),
                ..Default::default()
            },
            ..Default::default()
        };
        state.sync_settings(&settings);
        state.select_all();
        state.set_field_text(keys::TITLE, "T".into());
        let jobs = state.begin_save();
        assert!(jobs[0].spec.preserve_timestamps);
        assert!(!jobs[0].spec.verify);
        assert_eq!(jobs[0].spec.options.rating_email, None);
    }

    #[test]
    fn saved_files_regroup_by_their_new_tags() {
        let mut state = state_with_album(2);
        state.select_all();
        let first = state.display_order()[0];
        state.select_only(first);
        state.set_field_text(keys::ALBUM, "Elsewhere".into());
        assert_eq!(state.clusters().len(), 1, "unsaved edits don't regroup");
        let jobs = state.begin_save();
        state.finish_save(jobs[0].file, written(&jobs[0]));
        assert_eq!(state.clusters().len(), 2);
    }

    #[test]
    fn clearing_or_removing_files_with_unsaved_edits_asks_first() {
        let mut state = state_with_album(2);
        state.select_all();
        state.set_field_text(keys::TITLE, "x".into());
        assert!(!state.request_clear());
        assert_eq!(state.confirm(), Some(&Confirm::ClearAll));
        state.cancel_confirm();
        assert_eq!(state.files().len(), 2);
        assert!(!state.request_remove_selected());
        assert!(matches!(state.confirm(), Some(Confirm::Remove(ids)) if ids.len() == 2));
        state.accept_confirm();
        assert!(state.is_empty());
        assert!(state.request_clear(), "nothing left to lose");
    }

    #[test]
    fn removing_clean_files_needs_no_confirmation() {
        let mut state = state_with_album(3);
        let first = state.display_order()[0];
        state.select_only(first);
        assert!(state.request_remove_selected());
        assert_eq!(state.files().len(), 2);
        assert_eq!(state.selected_count(), 0);
    }

    #[test]
    fn files_being_saved_are_not_cleared() {
        let mut state = state_with_album(1);
        state.select_all();
        state.set_field_text(keys::TITLE, "x".into());
        let _ = state.begin_save();
        assert!(!state.request_clear());
        assert!(state.confirm().is_none());
        assert_eq!(state.files().len(), 1);
    }

    fn fixture_release() -> Release {
        let json: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/musicbrainz/release_lookup.json"
        ))
        .unwrap();
        tagcore::mb::map_release(&json, &MetadataSettings::default()).unwrap()
    }

    fn moderat_state() -> TaggerState {
        let mut state = TaggerState::new();
        let names = ["The Mark (interlude)", "Bad Kingdom", "Versions"];
        let req = state
            .begin_load(
                (1..=3)
                    .map(|i| PathBuf::from(format!("/m/{i}.flac")))
                    .collect(),
                true,
                None,
            )
            .unwrap();
        state.finish_load(
            req.generation,
            names
                .iter()
                .enumerate()
                .map(|(i, title)| {
                    loaded(
                        &format!("/m/{}.flac", i + 1),
                        &[
                            (keys::ALBUMARTIST, "moderat"),
                            (keys::ALBUM, "ii"),
                            (keys::TITLE, title),
                            (keys::TRACKNUMBER, &(i + 1).to_string()),
                            (keys::COMMENT, "mine"),
                        ],
                    )
                })
                .collect(),
        );
        state
    }

    #[test]
    fn a_lookup_searches_for_the_clusters_artist_and_album() {
        let mut state = moderat_state();
        let search = state.begin_lookup().unwrap();
        assert_eq!(search.query.artist, "moderat");
        assert_eq!(search.query.album, "ii");
        let lookup = state.lookup().unwrap();
        assert!(lookup.candidates.is_loading());
        assert_eq!(lookup.targets.len(), 3);
    }

    #[test]
    fn stale_search_results_are_dropped() {
        let mut state = moderat_state();
        let first = state.begin_lookup().unwrap();
        let second = state.search_again().unwrap();
        state.finish_search(first.request, Ok(vec![candidate()]));
        assert!(state.lookup().unwrap().candidates.is_loading());
        state.finish_search(second.request, Ok(Vec::new()));
        assert!(state.lookup().unwrap().candidates.ready().is_some());
    }

    #[test]
    fn choosing_a_release_matches_and_applies_it_keeping_unrelated_fields() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state
            .choose_release("00398749-1816-4c98-8a39-377627740365")
            .unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);

        let lookup = state.lookup().unwrap();
        let plan = lookup.plan.as_ref().unwrap();
        assert_eq!(plan.matched(), 3);
        assert!(lookup.applied());
        for file in state.files() {
            assert_eq!(file.edited.get(keys::ALBUM), Some("II"));
            assert_eq!(file.edited.get(keys::ALBUMARTIST), Some("Moderat"));
            assert_eq!(
                file.edited.get(keys::COMMENT),
                Some("mine"),
                "unrelated fields are kept"
            );
            assert_eq!(file.status, FileStatus::Modified);
            assert!(file.assignment.is_some());
            // The disk values are untouched until saved.
            assert_eq!(file.original.get(keys::ALBUM), Some("ii"));
        }
        let versions = state
            .files()
            .iter()
            .find(|f| f.edited.get(keys::TITLE) == Some("Versions"))
            .unwrap();
        assert_eq!(versions.edited.get(keys::TRACKNUMBER), Some("3"));
    }

    #[test]
    fn an_undone_release_can_be_applied_again() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);
        assert!(state.undo());
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM) == Some("ii"))
        );
        state.reapply_release();
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM) == Some("II"))
        );
    }

    #[test]
    fn switching_releases_restarts_from_the_edits_before_the_first_one() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);
        // A second "release" that provides no label.
        let mut other = fixture_release();
        for track in &mut other.tracks {
            track.metadata.remove(keys::LABEL);
            track.metadata.set(keys::ALBUM, "Other");
        }
        let req = state.choose_release("b").unwrap();
        state.finish_release(req.request, Ok(other), false);
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::ALBUM) == Some("Other"))
        );
        assert!(
            state
                .files()
                .iter()
                .all(|f| f.edited.get(keys::LABEL).is_none()),
            "the first release's label must not leak into the second"
        );
    }

    #[test]
    fn manual_edits_survive_switching_and_discarding_a_release() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);
        // Typed after the release was applied.
        let first = state.display_order()[0];
        state.select_only(first);
        state.set_field_text(keys::COMMENT, "typed".into());
        state.set_field_text(keys::BARCODE, "0123".into());
        state.select_all();

        let mut other = fixture_release();
        for track in &mut other.tracks {
            track.metadata.set(keys::ALBUM, "Other");
            track.metadata.remove(keys::BARCODE);
        }
        let req = state.choose_release("b").unwrap();
        state.finish_release(req.request, Ok(other), false);
        let edited = &state.file(first).unwrap().edited;
        assert_eq!(edited.get(keys::ALBUM), Some("Other"));
        assert_eq!(edited.get(keys::COMMENT), Some("typed"));
        assert_eq!(edited.get(keys::BARCODE), Some("0123"));
        let untouched = state.display_order()[1];
        assert_eq!(
            state.file(untouched).unwrap().edited.get(keys::COMMENT),
            Some("mine")
        );

        state.discard_release();
        let edited = &state.file(first).unwrap().edited;
        assert_eq!(edited.get(keys::ALBUM), Some("ii"));
        assert_eq!(edited.get(keys::COMMENT), Some("typed"));
    }

    #[test]
    fn a_new_release_drops_the_old_releases_credits_and_ids() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);
        let first = state.display_order()[0];
        assert!(
            state
                .file(first)
                .unwrap()
                .edited
                .get(keys::MUSICBRAINZ_ALBUMID)
                .is_some()
        );
        // A release with nothing but a title: no ids, no label.
        let mut bare = fixture_release();
        bare.metadata = Metadata::new();
        for track in &mut bare.tracks {
            let title = track.metadata.get(keys::TITLE).map(str::to_owned);
            track.metadata = Metadata::new();
            if let Some(title) = title {
                track.metadata.set(keys::TITLE, title);
            }
        }
        let req = state.choose_release("b").unwrap();
        state.finish_release(req.request, Ok(bare), false);
        let edited = &state.file(first).unwrap().edited;
        assert_eq!(edited.get(keys::MUSICBRAINZ_ALBUMID), None);
        assert_eq!(edited.get(keys::LABEL), None);
        assert_eq!(edited.get(keys::COMMENT), Some("mine"));
    }

    #[test]
    fn the_search_carries_the_identifiers_found_in_the_tags() {
        let mut state = TaggerState::new();
        let req = state
            .begin_load(vec![PathBuf::from("/m/1.flac")], true, None)
            .unwrap();
        state.finish_load(
            req.generation,
            vec![loaded(
                "/m/1.flac",
                &[
                    (keys::TITLE, "Bad Kingdom"),
                    (keys::BARCODE, "5414939623127"),
                    (keys::CATALOGNUMBER, "BPC-246"),
                    (
                        keys::MUSICBRAINZ_ALBUMID,
                        "00398749-1816-4c98-8a39-377627740365",
                    ),
                ],
            )],
        );
        let search = state.begin_lookup().unwrap();
        assert_eq!(search.query.barcode, "5414939623127");
        assert_eq!(search.query.catalog_number, "BPC-246");
        assert_eq!(
            search.query.release_id,
            "00398749-1816-4c98-8a39-377627740365"
        );
        assert_eq!(
            search.query.title, "Bad Kingdom",
            "no album: search the recording"
        );
    }

    #[test]
    fn a_stale_release_is_dropped() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let first = state.choose_release("a").unwrap();
        let second = state.choose_release("b").unwrap();
        state.finish_release(first.request, Ok(fixture_release()), false);
        assert!(state.lookup().unwrap().plan.is_none());
        assert!(state.files().iter().all(|f| !f.is_dirty()));
        state.finish_release(second.request, Ok(fixture_release()), false);
        assert!(state.lookup().unwrap().plan.is_some());
    }

    #[test]
    fn discarding_the_release_restores_the_earlier_edits() {
        let mut state = moderat_state();
        let first = state.display_order()[0];
        state.select_only(first);
        state.set_field_text(keys::GENRE, "Mine".into());
        state.select_all();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(req.request, Ok(fixture_release()), false);
        state.discard_release();
        assert!(state.lookup().unwrap().plan.is_none());
        assert_eq!(
            state.file(first).unwrap().edited.get(keys::GENRE),
            Some("Mine")
        );
        assert_eq!(
            state.file(first).unwrap().edited.get(keys::ALBUM),
            Some("ii")
        );
        assert!(state.files().iter().all(|f| f.assignment.is_none()));
    }

    #[test]
    fn the_release_cover_replaces_the_front_cover_of_matched_files_only() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        let mut release = fixture_release();
        release.artwork = Artwork::CoverArtArchive {
            release_group_id: None,
            archive: Some(CaaSummary {
                artwork: true,
                front: true,
                back: false,
                count: 1,
            }),
            links: Vec::new(),
        };
        state.finish_release(req.request, Ok(release), false);
        assert!(
            state.take_cover_request(false).is_none(),
            "setting off: no fetch"
        );
        let cover_req = state.take_cover_request(true).unwrap();
        assert!(state.take_cover_request(true).is_none(), "handed out once");
        let picture = CoverImage::new(vec![1u8, 2, 3], "image/png", ImageType::Front, "");
        state.finish_cover(
            cover_req.request,
            Ok(Covers {
                front: Some(picture.clone()),
                extras: Vec::new(),
            }),
        );
        for file in state.files() {
            assert_eq!(file.edited.images, vec![picture.clone()]);
        }
    }

    fn release_with_artwork(archive: Option<CaaSummary>, group: Option<&str>) -> Release {
        let mut release = fixture_release();
        release.artwork = Artwork::CoverArtArchive {
            release_group_id: group.map(str::to_owned),
            archive,
            links: Vec::new(),
        };
        release
    }

    #[test]
    fn extra_image_types_are_fetched_and_added_next_to_the_front_cover() {
        let mut state = moderat_state();
        let mut settings = TaggerSettings::default();
        settings.cover.extra_types = vec!["back".into(), "booklet".into()];
        state.sync_settings(&settings);
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        let archive = CaaSummary {
            artwork: true,
            front: true,
            back: true,
            count: 3,
        };
        state.finish_release(
            req.request,
            Ok(release_with_artwork(Some(archive), None)),
            false,
        );
        let cover_req = state.take_cover_request(true).unwrap();
        assert_eq!(cover_req.settings.extra_types, ["back", "booklet"]);
        let png = |kind, byte| CoverImage::new(vec![byte], "image/png", kind, "");
        state.finish_cover(
            cover_req.request,
            Ok(Covers {
                front: Some(png(ImageType::Front, 1)),
                extras: vec![png(ImageType::Back, 2), png(ImageType::Booklet, 3)],
            }),
        );
        for file in state.files() {
            let kinds: Vec<ImageType> = file.edited.images.iter().map(|p| p.kind).collect();
            assert_eq!(
                kinds,
                [ImageType::Front, ImageType::Back, ImageType::Booklet]
            );
        }
        assert_eq!(state.lookup().unwrap().extra_covers.len(), 2);
    }

    /// Three loose files of a compilation, each tagged with its own artist.
    fn compilation_state() -> TaggerState {
        let mut state = TaggerState::new();
        let tracks = [
            ("Open Windows", "Ana Lima"),
            ("Slow Tide", "Bo Chen"),
            ("Night Bus", "Cy Dalton"),
        ];
        let req = state
            .begin_load(
                (1..=3)
                    .map(|i| PathBuf::from(format!("/va/{i}.flac")))
                    .collect(),
                true,
                None,
            )
            .unwrap();
        state.finish_load(
            req.generation,
            tracks
                .iter()
                .enumerate()
                .map(|(i, (title, artist))| {
                    loaded(
                        &format!("/va/{}.flac", i + 1),
                        &[
                            (keys::ALBUM, "Summer Mix"),
                            (keys::TITLE, title),
                            (keys::ARTIST, artist),
                            (keys::TRACKNUMBER, &(i + 1).to_string()),
                        ],
                    )
                })
                .collect(),
        );
        state
    }

    #[test]
    fn a_various_artists_release_keeps_each_tracks_artists() {
        let json: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/musicbrainz/release_various_artists.json"
        ))
        .unwrap();
        let release = tagcore::mb::map_release(&json, &MetadataSettings::default()).unwrap();

        let mut state = compilation_state();
        state.select_all();
        let lookup = state.begin_lookup().unwrap();
        // The files disagree on the artist, so the search is by album alone.
        assert_eq!(lookup.query.album, "Summer Mix");
        assert!(lookup.query.artist.is_empty());
        let req = state.choose_release(&release.id.id).unwrap();
        state.finish_release(req.request, Ok(release), false);

        let plan = state.lookup().unwrap().plan.as_ref().unwrap();
        assert_eq!(plan.matched(), 3);
        let files: Vec<_> = state.display_order().to_vec();
        let artist =
            |ix: usize, key: &str| state.file(files[ix]).unwrap().edited.get_all(key).to_vec();
        for ix in 0..3 {
            assert_eq!(artist(ix, keys::ALBUMARTIST), ["Various Artists"]);
            assert_eq!(artist(ix, keys::COMPILATION), ["1"]);
        }
        // The credit's join phrases make the track artist; every credited
        // artist is also listed on its own.
        assert_eq!(artist(0, keys::ARTIST), ["Ana Lima"]);
        assert_eq!(artist(1, keys::ARTIST), ["Bo Chen feat. Cy Dalton"]);
        assert_eq!(artist(2, keys::ARTIST), ["Ana Lima & Bo Chen"]);
        assert_eq!(artist(1, keys::ARTISTS), ["Bo Chen", "Cy Dalton"]);
        assert_eq!(artist(2, keys::ARTISTS), ["Ana Lima", "Bo Chen"]);
    }

    #[test]
    fn switching_catalogue_drops_the_candidates_and_searches_the_other_one() {
        let mut state = moderat_state();
        let first = state.begin_lookup().unwrap();
        assert_eq!(first.provider, Source::MusicBrainz);
        state.finish_search(first.request, Ok(vec![candidate()]));

        assert!(state.set_provider(Source::MusicBrainz).is_none());
        let discogs = state.set_provider(Source::Discogs).unwrap();
        assert_eq!(discogs.provider, Source::Discogs);
        assert!(state.lookup().unwrap().candidates.is_loading());
        // The MusicBrainz search that was in flight is stopped and ignored.
        assert!(first.cancel.is_cancelled());
        state.finish_search(first.request, Ok(vec![candidate()]));
        assert!(state.lookup().unwrap().candidates.is_loading());
    }

    #[test]
    fn a_pasted_release_link_picks_its_catalogue() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        state.set_query_release_id("https://www.discogs.com/release/1234-Moderat-II".into());
        let request = state.search_again().unwrap();
        assert_eq!(request.provider, Source::Discogs);
        assert_eq!(state.lookup().unwrap().provider, Source::Discogs);

        // Going back to MusicBrainz leaves the Discogs link behind.
        let request = state.set_provider(Source::MusicBrainz).unwrap();
        assert!(request.query.release_id.is_empty());

        state.set_query_release_id("00398749-1816-4c98-8a39-377627740365".into());
        assert_eq!(state.search_again().unwrap().provider, Source::MusicBrainz);
    }

    #[test]
    fn a_discogs_release_takes_its_primary_image_as_the_cover() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("1234").unwrap();
        let mut release = fixture_release();
        release.artwork = Artwork::Discogs(vec![
            ("https://i.discogs.com/second".into(), false),
            ("https://i.discogs.com/primary".into(), true),
        ]);
        state.finish_release(req.request, Ok(release), false);
        let cover = state.take_cover_request(true).unwrap();
        assert_eq!(
            cover.source,
            CoverSource::Discogs {
                url: "https://i.discogs.com/primary".into()
            }
        );

        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("1234").unwrap();
        let mut bare = fixture_release();
        bare.artwork = Artwork::Discogs(Vec::new());
        state.finish_release(req.request, Ok(bare), false);
        assert!(state.take_cover_request(true).is_none());
        assert!(matches!(state.lookup().unwrap().cover, Remote::Ready(None)));
    }

    fn version(id: &str) -> ReleaseVersion {
        ReleaseVersion {
            id: id.into(),
            name: id.into(),
            extra: String::new(),
            totaltracks: 10,
            countries: Vec::new(),
            formats: Vec::new(),
            date: String::new(),
            tracks: "10".into(),
            country: "??".into(),
            format: "CD".into(),
            label: String::new(),
            catalog_number: String::new(),
            barcode: String::new(),
            packaging: String::new(),
            disambiguation: String::new(),
        }
    }

    #[test]
    fn versions_are_listed_once_per_release_group_and_follow_the_group() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        assert!(state.begin_versions().is_none(), "no release yet");

        let req = state.choose_release("a").unwrap();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(None, Some("group-1"))),
            false,
        );
        let list = state.begin_versions().unwrap();
        assert_eq!(list.release_group_id, "group-1");
        assert!(state.lookup().unwrap().versions.is_loading());
        assert!(state.begin_versions().is_none(), "already loading");
        state.finish_versions(list.request, Ok(vec![version("a"), version("b")]));
        assert_eq!(state.lookup().unwrap().versions.ready().unwrap().len(), 2);
        assert!(state.begin_versions().is_none(), "already listed");

        // Another version of the same group keeps the list…
        let req = state.choose_release("b").unwrap();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(None, Some("group-1"))),
            false,
        );
        assert!(state.lookup().unwrap().versions.ready().is_some());
        // …a release of another group drops it.
        let req = state.choose_release("c").unwrap();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(None, Some("group-2"))),
            false,
        );
        assert!(matches!(state.lookup().unwrap().versions, Remote::Idle));
    }

    #[test]
    fn a_stale_or_cancelled_version_list_changes_nothing() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(None, Some("group-1"))),
            false,
        );
        let list = state.begin_versions().unwrap();
        state.cancel_lookup();
        assert!(list.cancel.is_cancelled());
        assert!(matches!(state.lookup().unwrap().versions, Remote::Idle));
        state.finish_versions(list.request, Ok(vec![version("a")]));
        assert!(matches!(state.lookup().unwrap().versions, Remote::Idle));
    }

    #[test]
    fn a_release_without_a_front_cover_asks_for_its_release_groups() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        let none = CaaSummary::default();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(Some(none), Some("group-1"))),
            false,
        );
        let cover_req = state.take_cover_request(true).unwrap();
        assert_eq!(
            cover_req.source,
            CoverSource::Archive {
                release_id: "00398749-1816-4c98-8a39-377627740365".into(),
                release_group_id: Some("group-1".into()),
            }
        );

        let mut off = TaggerSettings::default();
        off.cover.release_group_fallback = false;
        let mut state = moderat_state();
        state.sync_settings(&off);
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        state.finish_release(
            req.request,
            Ok(release_with_artwork(Some(none), Some("group-1"))),
            false,
        );
        assert!(state.take_cover_request(true).is_none());
    }

    #[test]
    fn releases_without_a_front_cover_fetch_nothing() {
        let mut state = moderat_state();
        state.begin_lookup().unwrap();
        let req = state.choose_release("a").unwrap();
        let mut release = fixture_release();
        release.artwork = Artwork::None;
        state.finish_release(req.request, Ok(release), false);
        assert!(state.take_cover_request(true).is_none());
        assert!(matches!(state.lookup().unwrap().cover, Remote::Ready(None)));
    }

    fn acoustid_result(score: f32, release: &str, recording: &str) -> LookupResult {
        let mut metadata = Metadata::new();
        metadata.set(keys::ALBUM, "II");
        metadata.set(keys::TOTALTRACKS, "11");
        LookupResult {
            acoustid: format!("acoustid-{recording}"),
            score,
            recordings: vec![Recording {
                id: recording.into(),
                metadata: Metadata::new(),
                sources: 1,
                releases: vec![ReleaseRef {
                    id: release.into(),
                    metadata,
                }],
            }],
        }
    }

    fn scan_result(results: Vec<LookupResult>) -> ScanFileResult {
        ScanFileResult {
            fingerprint: Ok(fingerprint()),
            lookup: Some(Ok(results)),
        }
    }

    #[test]
    fn an_acoustid_scan_picks_the_release_and_applies_it_with_the_acoustid() {
        let mut state = moderat_state();
        let start = state.begin_scan().unwrap();
        assert_eq!(start.files.len(), 3);
        let release = "00398749-1816-4c98-8a39-377627740365";
        let recordings = [
            "c35eb744-c525-44d0-ad21-b6af3e6caad2",
            "56ac9e2f-8b30-4b67-b5ec-c24251a5cb44",
            "ff1e4cc1-9049-4e48-bbdf-d5f3ade6d110",
        ];
        let mut step = ScanStep::Pending;
        for ((file, _), recording) in start.files.iter().zip(recordings) {
            assert!(matches!(step, ScanStep::Pending));
            step = state.finish_scan_file(
                start.generation,
                *file,
                scan_result(vec![acoustid_result(0.97, release, recording)]),
            );
        }
        let ScanStep::FetchRelease(req) = step else {
            panic!("expected a release to fetch, got {step:?}");
        };
        assert_eq!(req.release_id, release);
        assert_eq!(state.scan().unwrap().phase, ScanPhase::Resolving);
        assert_eq!(state.scan().unwrap().identified, 3);
        assert_eq!(state.lookup().unwrap().source, LookupSource::AcoustId);

        state.finish_release(req.request, Ok(fixture_release()), false);
        state.finish_scan_release();
        assert_eq!(state.scan().unwrap().phase, ScanPhase::Done);
        for file in state.files() {
            assert!(
                file.edited
                    .get(keys::ACOUSTID_ID)
                    .unwrap()
                    .starts_with("acoustid-")
            );
            assert!(file.fingerprint.is_some());
            assert!(file.assignment.is_some());
            assert_eq!(file.edited.get(keys::MUSICBRAINZ_ALBUMID), Some(release));
        }
    }

    #[test]
    fn a_scan_with_no_usable_hit_ends_without_a_match() {
        let mut state = moderat_state();
        let start = state.begin_scan().unwrap();
        let mut last = ScanStep::Pending;
        for (file, _) in &start.files {
            last = state.finish_scan_file(start.generation, *file, scan_result(vec![]));
        }
        assert!(matches!(last, ScanStep::NoMatch));
        assert_eq!(state.scan().unwrap().phase, ScanPhase::NoMatch);
        assert!(state.lookup().is_none());
        // The fingerprints are kept for a later submission.
        assert!(state.files().iter().all(|f| f.fingerprint.is_some()));
    }

    #[test]
    fn failed_files_are_reported_and_do_not_stop_the_scan() {
        let mut state = moderat_state();
        let start = state.begin_scan().unwrap();
        let (bad, _) = start.files[0];
        state.finish_scan_file(
            start.generation,
            bad,
            ScanFileResult {
                fingerprint: Err("cannot decode".into()),
                lookup: None,
            },
        );
        assert_eq!(state.scan().unwrap().failures.len(), 1);
        assert_eq!(state.scan().unwrap().done, 1);
    }

    #[test]
    fn a_cancelled_scan_ignores_late_results() {
        let mut state = moderat_state();
        let start = state.begin_scan().unwrap();
        state.cancel_scan();
        let step = state.finish_scan_file(start.generation, start.files[0].0, scan_result(vec![]));
        assert!(matches!(step, ScanStep::Pending));
        assert_eq!(state.scan().unwrap().done, 0);
        assert_eq!(state.scan().unwrap().phase, ScanPhase::Cancelled);
    }

    #[test]
    fn submission_needs_a_recording_id_and_tracks_per_file_results() {
        let mut state = moderat_state();
        assert_eq!(state.submittable(), 0);
        state.select_all();
        let ids = state.display_order().to_vec();
        // Give two of the three files a recording id.
        state.select_only(ids[0]);
        state.add_field.custom = keys::MUSICBRAINZ_RECORDINGID.into();
        state.add_field.value = "c35eb744-c525-44d0-ad21-b6af3e6caad2".into();
        state.commit_add_field().unwrap();
        state.select_only(ids[1]);
        state.add_field.custom = keys::MUSICBRAINZ_RECORDINGID.into();
        state.add_field.value = "not-an-mbid".into();
        state.commit_add_field().unwrap();
        state.select_all();
        assert_eq!(state.submittable(), 1, "only a well-formed MBID counts");

        let start = state.begin_submit().unwrap();
        assert_eq!(start.jobs.len(), 1);
        assert!(start.jobs[0].fingerprint.is_none());
        assert!(state.is_submitting());
        assert_eq!(
            state.file(ids[0]).unwrap().submission,
            SubmissionState::Pending
        );
        assert!(state.begin_submit().is_none());

        state.finish_submit(
            start.generation,
            vec![SubmitResult {
                file: ids[0],
                fingerprint: Some(fingerprint()),
                outcome: Ok(()),
            }],
        );
        let file = state.file(ids[0]).unwrap();
        assert_eq!(file.submission, SubmissionState::Submitted);
        assert!(
            file.fingerprint.is_some(),
            "a fingerprint computed for the submission is kept"
        );
        assert!(!state.is_submitting());
    }

    #[test]
    fn an_aborted_submission_marks_its_files_failed() {
        let mut state = moderat_state();
        let first = state.display_order()[0];
        state.select_only(first);
        state.add_field.custom = keys::MUSICBRAINZ_RECORDINGID.into();
        state.add_field.value = "c35eb744-c525-44d0-ad21-b6af3e6caad2".into();
        state.commit_add_field().unwrap();
        let start = state.begin_submit().unwrap();
        state.abort_submit(start.generation, "no key");
        assert_eq!(
            state.file(first).unwrap().submission,
            SubmissionState::Failed("no key".into())
        );
        assert!(!state.is_submitting());
    }

    #[test]
    fn library_album_keys_follow_the_scanners_artist_fallback() {
        let mut tags = Metadata::new();
        tags.set(keys::ALBUM, "Mix");
        tags.set(keys::ARTIST, "Solo");
        assert_eq!(library_album_key(&tags), CoverArt::album_key("Solo", "Mix"));
        tags.set(keys::ALBUMARTIST, "Band");
        assert_eq!(library_album_key(&tags), CoverArt::album_key("Band", "Mix"));
        tags.remove(keys::ALBUMARTIST);
        tags.set(keys::COMPILATION, "1");
        assert_eq!(
            library_album_key(&tags),
            CoverArt::album_key("Various Artists", "Mix")
        );
    }

    #[test]
    fn target_files_are_the_selected_editable_files_or_all_of_them() {
        let mut state = state_with_album(3);
        assert_eq!(
            state.target_files().len(),
            3,
            "nothing selected: every file"
        );
        let first = state.display_order()[0];
        state.select_only(first);
        assert_eq!(state.target_files(), vec![first]);
    }

    #[test]
    fn selecting_clusters() {
        let mut state = TaggerState::new();
        let req = state
            .begin_load(
                vec!["/1.flac".into(), "/2.flac".into(), "/3.flac".into()],
                false,
                None,
            )
            .unwrap();
        state.finish_load(
            req.generation,
            vec![
                loaded("/1.flac", &[(keys::ALBUM, "A")]),
                loaded("/2.flac", &[(keys::ALBUM, "A")]),
                loaded("/3.flac", &[(keys::ALBUM, "B")]),
            ],
        );
        let a = state.clusters()[0].key.clone();
        state.select_cluster(&a);
        assert_eq!(state.selected_count(), 2);
        state.toggle_cluster(&a);
        assert_eq!(state.selected_count(), 0);
        state.toggle_cluster(&a);
        state.toggle(state.clusters()[1].files[0]);
        assert_eq!(state.selected_count(), 3);
        state.select_only(state.clusters()[1].files[0]);
        assert_eq!(state.selected_count(), 1);
    }

    fn disagreeing_state() -> (TaggerState, Vec<FileId>) {
        let mut state = TaggerState::new();
        let request = state
            .begin_load(vec!["/m/1.flac".into(), "/m/2.flac".into()], false, None)
            .unwrap();
        state.finish_load(
            request.generation,
            vec![
                loaded("/m/1.flac", &[(keys::ALBUM, "A"), (keys::GENRE, "Rock")]),
                loaded("/m/2.flac", &[(keys::ALBUM, "A"), (keys::GENRE, "Jazz")]),
            ],
        );
        let ids = state.display_order().to_vec();
        state.select_all();
        (state, ids)
    }

    #[test]
    fn emptying_the_box_of_a_mixed_field_keeps_the_files_values() {
        let (mut state, ids) = disagreeing_state();
        assert!(
            state
                .rows()
                .iter()
                .any(|r| r.key == keys::GENRE && r.new.is_mixed())
        );
        state.set_field_text(keys::GENRE, String::new());
        for id in &ids {
            assert_eq!(state.file(*id).unwrap().status, FileStatus::Unchanged);
        }
        assert_eq!(
            state.file(ids[0]).unwrap().edited.get(keys::GENRE),
            Some("Rock")
        );
        // Only an explicit delete wipes it.
        state.delete_field(keys::GENRE);
        assert!(
            state
                .file(ids[0])
                .unwrap()
                .edited
                .get(keys::GENRE)
                .is_none()
        );
        assert_eq!(state.file(ids[1]).unwrap().status, FileStatus::Modified);
        // Typing a value still sets it everywhere.
        state.set_field_text(keys::GENRE, "Pop".into());
        assert_eq!(
            state.file(ids[1]).unwrap().edited.get(keys::GENRE),
            Some("Pop")
        );
    }

    #[test]
    fn typing_updates_only_its_own_row() {
        let (mut state, _) = disagreeing_state();
        let before: Vec<FieldRow> = state.rows().to_vec();
        state.set_field_text(keys::ALBUM, "B".into());
        let after = state.rows();
        assert_eq!(after.len(), before.len());
        for (b, a) in before.iter().zip(after) {
            if b.key == keys::ALBUM {
                assert!(a.changed);
                assert_eq!(a.new.display(), "B");
            } else {
                assert_eq!(b, a);
            }
        }
        // A new field gets its row in the right place; deleting it removes it.
        state.add_field.custom = "mood".into();
        state.add_field.value = "calm".into();
        state.commit_add_field().unwrap();
        assert!(state.rows().iter().any(|r| r.key == "mood"));
        let keys_in_order: Vec<&str> = state.rows().iter().map(|r| r.key.as_str()).collect();
        let mut sorted = keys_in_order.clone();
        sorted.sort_by_key(|k| edit::row_position(state.rows(), k).unwrap());
        assert_eq!(keys_in_order, sorted);
        state.delete_field("mood");
        assert!(!state.rows().iter().any(|r| r.key == "mood"));
    }

    #[test]
    fn the_rating_is_edited_through_the_table() {
        let (mut state, ids) = disagreeing_state();
        state.set_field_text(edit::RATING, "4".into());
        assert_eq!(
            state.file(ids[0]).unwrap().edited.get(edit::RATING),
            Some("4")
        );
        assert_eq!(state.file(ids[0]).unwrap().status, FileStatus::Modified);
        state.set_field_text(edit::RATING, "11".into());
        assert_eq!(
            state.file(ids[0]).unwrap().edited.get(edit::RATING),
            Some("4")
        );
    }

    #[test]
    fn a_picture_goes_to_the_files_it_was_asked_for() {
        let (mut state, ids) = disagreeing_state();
        let asked = [ids[0]];
        state.select_all();
        let png = vec![0x89, b'P', b'N', b'G', 1];
        let picture = CoverImage::new(png, "image/png", ImageType::Front, "");
        state.add_picture(&asked, &picture);
        assert!(!state.file(ids[0]).unwrap().edited.pictures.is_empty());
        assert!(state.file(ids[1]).unwrap().edited.pictures.is_empty());
    }

    #[test]
    fn retyping_a_picture_to_front_leaves_one_front_cover() {
        let (mut state, ids) = disagreeing_state();
        let png = |b: u8| {
            CoverImage::new(
                vec![0x89, b'P', b'N', b'G', b],
                "image/png",
                ImageType::Front,
                "",
            )
        };
        state.add_picture(&state.selection_ids(), &png(1));
        state.set_new_picture_kind(ImageType::Back);
        let mut back = png(2);
        back.kind = ImageType::Back;
        state.add_picture(&state.selection_ids(), &back);
        let hash = state
            .pictures()
            .iter()
            .find(|p| p.kind == ImageType::Back)
            .unwrap()
            .hash;
        state.set_picture_kind(hash, ImageType::Back, ImageType::Front);
        for id in ids {
            let images = &state.file(id).unwrap().edited.images;
            assert_eq!(images.len(), 1);
            assert_eq!(images[0].kind, ImageType::Front);
            assert_eq!(images[0].data.last(), Some(&2));
        }
        assert_eq!(state.pictures().len(), 1);
    }

    #[test]
    fn select_range_and_select_many_replace_or_extend_the_selection_in_one_step() {
        let mut state = state_with_album(6);
        let order = state.display_order().to_vec();
        state.select_only(order[1]);
        state.select_range(order[3], &order, false);
        assert_eq!(state.selected_ids(), &order[1..=3]);
        // Backwards, and additive on top of the existing selection.
        state.select_only(order[5]);
        state.select_range(order[4], &order, true);
        assert_eq!(state.selected_ids(), &order[4..=5]);
        state.select_many(&[order[0], 9999], true);
        assert_eq!(state.selected_ids(), [order[0], order[4], order[5]]);
        state.select_many(&order, false);
        assert_eq!(state.selected_count(), 6);
        // Without an anchor in view only the target is selected.
        state.clear_selection();
        state.select_range(order[2], &order, false);
        assert_eq!(state.selected_ids(), [order[2]]);
    }

    #[test]
    fn files_are_found_by_id_and_path_and_stay_so_after_removals() {
        let mut state = state_with_album(5);
        let order = state.display_order().to_vec();
        for id in &order {
            let path = state.file(*id).unwrap().path.clone();
            assert_eq!(state.file_at(&path).unwrap().id, *id);
        }
        state.select_only(order[1]);
        assert!(state.request_remove_selected());
        assert!(state.file(order[1]).is_none());
        assert_eq!(state.files().len(), 4);
        for id in order.iter().filter(|id| **id != order[1]) {
            assert_eq!(state.file(*id).unwrap().id, *id);
        }
        assert_eq!(state.display_order().len(), 4);
        // The removed path can be loaded again.
        assert!(
            state
                .begin_load(vec!["/m/02.flac".into()], false, None)
                .is_some()
        );
    }

    #[test]
    fn loading_in_chunks_groups_like_loading_at_once() {
        let paths: Vec<PathBuf> = (1..=40)
            .map(|i| PathBuf::from(format!("/m/{i:02}.flac")))
            .collect();
        let items = |range: std::ops::Range<usize>| -> Vec<LoadedFile> {
            range
                .map(|i| {
                    loaded(
                        &format!("/m/{:02}.flac", i + 1),
                        &[
                            (keys::ALBUM, ["Alpha", "Bravo", "Cobalt", "Delta"][i % 4]),
                            (keys::TRACKNUMBER, &(i / 4 + 1).to_string()),
                        ],
                    )
                })
                .collect()
        };
        let mut chunked = TaggerState::new();
        let request = chunked.begin_load(paths.clone(), true, None).unwrap();
        for start in (0..40).step_by(7) {
            chunked.finish_load(request.generation, items(start..(start + 7).min(40)));
        }
        let mut whole = TaggerState::new();
        let request = whole.begin_load(paths, true, None).unwrap();
        whole.finish_load(request.generation, items(0..40));
        assert_eq!(chunked.clusters(), whole.clusters());
        assert_eq!(chunked.clusters().len(), 4);
        assert_eq!(chunked.selected_count(), 40);
        assert_eq!(chunked.selected_ids(), whole.selected_ids());
        assert_eq!(chunked.rows(), whole.rows());
    }
}
