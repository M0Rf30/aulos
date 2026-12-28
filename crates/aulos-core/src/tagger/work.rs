// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The tag editor's background I/O: reading and writing tags, fingerprinting,
//! MusicBrainz, Discogs and AcoustID, and refreshing the library afterwards.
//!
//! Every job is a plain future that resolves to the [`TaggerEvent`] the UI
//! feeds back to [`super::TaggerState`]; the UI only decides how to run it.
//! All blocking work runs inside `spawn_blocking`. Every job carries the
//! generation / request id the state handed out, so a result that arrives
//! after its files were removed or its lookup replaced is dropped by the
//! state instead of landing on the wrong files.

use super::cancel::CancelToken;
use super::cover::{self, Covers};
use super::disk::{self, SaveError};
use super::jobs::{self, LOAD_CHUNK};
use super::lookup;
use super::naming::{self, MoveOutcome, RenameOptions};
use super::state::{
    CoverRequest, CoverSource, ReleaseRequest, RenameJob, SearchRequest, SeedFile, VersionsRequest,
};
use super::{
    FileId, LoadRequest, LoadedFile, SaveJob, ScanFileResult, ScanStart, SubmitJob, SubmitResult,
    SubmitStart, TaggerEvent, edit, thumbs,
};
use crate::fl;
use crate::library::{LibraryDb, LibraryScanner};
use crate::online::musicbrainz::{self, SeedInput};
use std::path::PathBuf;
use tagcore::ImageType;
use tagcore::acoustid::submit::{Submission, SubmissionTags};
use tagcore::fingerprint::{self, Fingerprint};
use tagcore::release::Source;
use tokio::sync::Semaphore;

/// Files being read at once (in chunks of [`LOAD_CHUNK`]).
static LOAD_PERMITS: Semaphore = Semaphore::const_new(4);
/// Files being written at once.
static SAVE_PERMITS: Semaphore = Semaphore::const_new(4);
/// Files being fingerprinted at once.
static FINGERPRINT_PERMITS: Semaphore = Semaphore::const_new(3);
/// AcoustID lookups in flight at once. tagcore spaces their starts (three
/// per second); this keeps the waiting ones from each holding a blocking
/// thread.
static LOOKUP_PERMITS: Semaphore = Semaphore::const_new(2);

/// Runs blocking work off the UI thread.
async fn blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    crate::task::spawn_blocking(work)
        .await
        .map_err(|e| fl!("tagger-task-failed", error = e.to_string()))?
}

/// [`blocking`], unless `cancel` fires first (then the error says so; a
/// blocking call already running finishes, its result is dropped).
async fn blocking_unless<T, F>(cancel: &CancelToken, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    cancel
        .run(blocking(work))
        .await
        .unwrap_or_else(|| Err(fl!("tagger-cancelled")))
}

// --- Pickers' follow-ups --------------------------------------------------------

/// Every audio file under a picked folder, as the files to add; an error
/// when there are none.
pub async fn folder_files(dir: PathBuf) -> TaggerEvent {
    let files = blocking(move || Ok(jobs::audio_files_under(&dir))).await;
    TaggerEvent::FilesPicked(match files {
        Ok(files) if files.is_empty() => Err(fl!("tagger-notice-no-audio")),
        other => other,
    })
}

/// Largest image file the picture picker reads into memory (30 MiB).
const MAX_IMAGE_BYTES: u64 = 30 * 1024 * 1024;

fn unreadable(path: &std::path::Path, error: &std::io::Error) -> String {
    fl!(
        "tagger-image-unreadable",
        path = path.display().to_string(),
        error = error.to_string()
    )
}

/// Reads a picked image file as a picture of type `kind` for `files`.
pub async fn read_image(path: PathBuf, kind: ImageType, files: Vec<FileId>) -> TaggerEvent {
    let result = blocking(move || {
        let len = std::fs::metadata(&path)
            .map_err(|e| unreadable(&path, &e))?
            .len();
        if len > MAX_IMAGE_BYTES {
            let mib: u64 = MAX_IMAGE_BYTES / (1024 * 1024);
            return Err(fl!(
                "tagger-image-too-large",
                path = path.display().to_string(),
                mib = mib
            ));
        }
        let data = std::fs::read(&path).map_err(|e| unreadable(&path, &e))?;
        edit::picture_from_bytes(data, kind)
    })
    .await;
    TaggerEvent::ImagePicked { files, result }
}

/// Decodes the thumbnail of the picture with `hash`.
pub async fn decode_thumb(hash: u64, bytes: Vec<u8>) -> TaggerEvent {
    let pixels = crate::task::spawn_blocking(move || thumbs::decode(&bytes))
        .await
        .ok()
        .flatten();
    TaggerEvent::ThumbDecoded { hash, pixels }
}

// --- Loading --------------------------------------------------------------------

/// The jobs reading the files of one load request, in chunks of
/// [`LOAD_CHUNK`], a few chunks at a time.
pub fn load(request: LoadRequest) -> impl Iterator<Item = impl Future<Output = TaggerEvent>> {
    let LoadRequest {
        generation,
        paths,
        cancel,
    } = request;
    jobs::split_batches(paths, LOAD_CHUNK)
        .into_iter()
        .map(move |chunk| load_chunk(generation, chunk, cancel.clone()))
}

/// Reads one chunk. A cancelled load answers with nothing: the state has
/// dropped the generation, so nobody waits for these files.
async fn load_chunk(generation: u64, chunk: Vec<PathBuf>, cancel: CancelToken) -> TaggerEvent {
    let Some(permit) = cancel.run(LOAD_PERMITS.acquire()).await else {
        return TaggerEvent::FilesLoaded {
            generation,
            files: Vec::new(),
        };
    };
    let paths = chunk.clone();
    let files = match crate::task::spawn_blocking(move || {
        chunk
            .into_iter()
            .take_while(|_| !cancel.is_cancelled())
            .map(disk::read_file)
            .collect::<Vec<_>>()
    })
    .await
    {
        Ok(files) => files,
        // Every requested file must be answered, or the editor would wait
        // for it forever.
        Err(e) => paths
            .into_iter()
            .map(|path| LoadedFile {
                path,
                read: Err(fl!("tagger-task-failed", error = e.to_string())),
                duration_secs: None,
                stamp: None,
                write_block: None,
            })
            .collect(),
    };
    drop(permit);
    TaggerEvent::FilesLoaded { generation, files }
}

// --- MusicBrainz ----------------------------------------------------------------

/// The user's Discogs token from the keyring; `None` when there is none.
fn discogs_token() -> Result<Option<String>, String> {
    crate::credentials::retrieve_password(super::DISCOGS_TOKEN_ENTRY)
        .map(|token| token.filter(|t| !t.trim().is_empty()))
        .map_err(|e| fl!("tagger-notice-keyring-failed", error = e))
}

/// Searches releases for a lookup.
pub async fn search(request: SearchRequest) -> TaggerEvent {
    let SearchRequest {
        request,
        provider,
        query,
        context,
        cancel,
    } = request;
    let token = cancel.clone();
    let result = blocking_unless(&cancel, move || match provider {
        Source::Discogs => {
            let discogs = discogs_token()?;
            lookup::search_discogs(&query, &context, discogs.as_deref(), &token)
        }
        Source::MusicBrainz => lookup::search(&query, &context, &token),
    })
    .await;
    TaggerEvent::SearchFinished { request, result }
}

/// Fetches the release the user chose.
pub async fn release(request: ReleaseRequest) -> TaggerEvent {
    let ReleaseRequest {
        request,
        release_id,
        settings,
        cancel,
    } = request;
    let result = blocking_unless(&cancel, move || {
        let discogs = if tagcore::mb::is_mbid(&release_id) {
            None
        } else {
            discogs_token()?
        };
        lookup::fetch_release(&release_id, &settings, discogs.as_deref())
    })
    .await;
    TaggerEvent::ReleaseFetched {
        request,
        result: result.map(Box::new),
    }
}

/// Lists the releases of a release group.
pub async fn versions(request: VersionsRequest) -> TaggerEvent {
    let VersionsRequest {
        request,
        release_group_id,
        cancel,
    } = request;
    let result = blocking_unless(&cancel, move || {
        tagcore::mb::release_group_versions(&release_group_id, None).map_err(|e| e.to_string())
    })
    .await;
    TaggerEvent::VersionsFetched { request, result }
}

/// Fetches a release's Cover Art Archive cover art.
pub async fn cover(request: CoverRequest) -> TaggerEvent {
    let CoverRequest {
        request,
        source,
        settings,
        cancel,
    } = request;
    let token = cancel.clone();
    let result: Result<Covers, String> = blocking_unless(&cancel, move || match source {
        CoverSource::Archive {
            release_id,
            release_group_id,
        } => cover::fetch(&release_id, release_group_id.as_deref(), &settings, &token),
        CoverSource::Discogs { url } => {
            cover::fetch_discogs(&url, discogs_token()?.as_deref(), &token)
        }
    })
    .await;
    TaggerEvent::CoverFetched { request, result }
}

/// Opens MusicBrainz's "add release" page, seeded with `files`.
pub async fn open_seed(files: Vec<SeedFile>) -> TaggerEvent {
    let result = blocking(move || {
        let inputs: Vec<SeedInput<'_>> = files
            .iter()
            .map(|file| SeedInput {
                tags: &file.tags,
                duration_secs: file.duration_secs,
                file_stem: file.file_stem.as_deref(),
            })
            .collect();
        let page = musicbrainz::seed_release_add(&inputs)?;
        crate::desktop::browser::open_path(&page)
    })
    .await;
    TaggerEvent::SeedOpened(result)
}

/// Downloads the image at `url` as a picture of type `kind` for `files`.
pub async fn fetch_image_url(url: String, kind: ImageType, files: Vec<FileId>) -> TaggerEvent {
    let result = blocking(move || {
        let url = url.trim().to_owned();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(fl!("tagger-ui-image-url-invalid"));
        }
        let (data, _) = tagcore::http::get_bytes(&url, &[]).map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX_IMAGE_BYTES {
            let mib: u64 = MAX_IMAGE_BYTES / (1024 * 1024);
            return Err(fl!("tagger-image-too-large", path = url, mib = mib));
        }
        let mut picture = edit::picture_from_bytes(data, kind)?;
        picture.source = format!("URL: {url}");
        Ok(picture)
    })
    .await;
    TaggerEvent::ImagePicked { files, result }
}

// --- Saving ---------------------------------------------------------------------

/// Writes one file's tags.
pub async fn save(job: SaveJob) -> TaggerEvent {
    let SaveJob {
        file,
        path,
        tags,
        spec,
        expected,
        cancel,
    } = job;
    let result = match cancel.run(SAVE_PERMITS.acquire()).await {
        None => Err(SaveError::Cancelled),
        Some(permit) => {
            let result = match crate::task::spawn_blocking(move || {
                disk::write_file(&path, &tags, &spec, expected, &cancel)
            })
            .await
            {
                Ok(result) => result,
                Err(e) => Err(SaveError::Failed(fl!(
                    "tagger-task-failed",
                    error = e.to_string()
                ))),
            };
            drop(permit);
            result
        }
    };
    TaggerEvent::FileSaved { file, result }
}

/// Re-reads the written files into the library database, after forgetting
/// the cached covers of the albums they belonged to. Returns the number of
/// tracks updated.
pub async fn refresh_library(written: Vec<PathBuf>, album_keys: Vec<String>) -> usize {
    crate::task::spawn_blocking(move || refresh_library_blocking(&written, &album_keys))
        .await
        .unwrap_or(0)
}

fn refresh_library_blocking(written: &[PathBuf], album_keys: &[String]) -> usize {
    let db_path = crate::paths::library_db_path();
    let db = match LibraryDb::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            tracing::error!("Failed to open DB after saving tags: {e}");
            return 0;
        }
    };
    for key in album_keys {
        if let Err(e) = db.remove_cached_cover(key) {
            tracing::warn!("could not drop cached cover {key}: {e}");
        }
    }
    // Only files the library already has: a file opened from elsewhere
    // (Downloads, a USB stick) must not become a permanent library entry. A
    // new file inside a music folder is picked up by the library rescan.
    let known: Vec<PathBuf> = written
        .iter()
        .filter(|p| db.get_track_mtime(&p.to_string_lossy()).is_some())
        .cloned()
        .collect();
    LibraryScanner::scan_paths(&db, &known).unwrap_or_else(|e| {
        tracing::error!("scan_paths after saving tags failed: {e}");
        0
    })
}

// --- Renaming -------------------------------------------------------------------

/// Renames the files of `job` (see [`naming::execute`]).
pub async fn rename_files(job: RenameJob, options: RenameOptions) -> TaggerEvent {
    let moves = job.moves.clone();
    let outcomes = crate::task::spawn_blocking(move || naming::execute(&job.moves, &options)).await;
    TaggerEvent::FilesRenamed(outcomes.unwrap_or_else(|e| {
        moves
            .into_iter()
            .map(|m| MoveOutcome {
                file: m.file,
                from: m.from,
                to: m.to,
                result: Err(format!("background task failed: {e}")),
                extras: 0,
            })
            .collect()
    }))
}

/// Points the library's tracks at the files they were renamed to and
/// re-reads them. Returns the number of tracks updated.
pub async fn relocate_library(moves: Vec<(PathBuf, PathBuf)>) -> usize {
    crate::task::spawn_blocking(move || relocate_library_blocking(&moves))
        .await
        .unwrap_or(0)
}

fn relocate_library_blocking(moves: &[(PathBuf, PathBuf)]) -> usize {
    let db_path = crate::paths::library_db_path();
    let db = match LibraryDb::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            tracing::error!("Failed to open DB after renaming files: {e}");
            return 0;
        }
    };
    let moved = db.move_track_paths(moves).unwrap_or_else(|e| {
        tracing::error!("could not move library tracks after renaming files: {e}");
        0
    });
    let renamed: Vec<PathBuf> = moves.iter().map(|(_, new)| new.clone()).collect();
    if let Err(e) = LibraryScanner::scan_paths(&db, &renamed) {
        tracing::error!("scan_paths after renaming files failed: {e}");
    }
    moved
}

// --- AcoustID -------------------------------------------------------------------

/// One job per file of `start`: fingerprint it and look it up with the
/// application key `key`. Cancelling the scan's token stops the queued files
/// at their next checkpoint.
pub fn scan(
    start: ScanStart,
    key: String,
) -> impl Iterator<Item = impl Future<Output = TaggerEvent>> {
    let ScanStart {
        generation,
        files,
        cancel,
    } = start;
    files.into_iter().map(move |(file, path)| {
        let key = key.clone();
        let cancel = cancel.clone();
        async move {
            let result = scan_file(path, key, &cancel).await;
            TaggerEvent::FileScanned {
                generation,
                file,
                result,
            }
        }
    })
}

/// Fingerprints one file and looks it up. A scan that was cancelled while
/// the file waited stops without doing the work. A missing key is reported
/// before any audio is decoded.
async fn scan_file(path: PathBuf, key: String, cancel: &CancelToken) -> ScanFileResult {
    let cancelled = || ScanFileResult {
        fingerprint: Err(fl!("tagger-cancelled")),
        lookup: None,
    };
    if key.trim().is_empty() {
        return ScanFileResult {
            fingerprint: Err(fl!("tagger-scan-no-key")),
            lookup: None,
        };
    }
    let Some(permit) = cancel.run(FINGERPRINT_PERMITS.acquire()).await else {
        return cancelled();
    };
    if cancel.is_cancelled() {
        return cancelled();
    }
    let fingerprint =
        blocking(move || fingerprint::compute(&path).map_err(|e| e.to_string())).await;
    drop(permit);
    let fingerprint = match fingerprint {
        Ok(fp) => fp,
        Err(error) => {
            return ScanFileResult {
                fingerprint: Err(error),
                lookup: None,
            };
        }
    };
    let Some(permit) = cancel.run(LOOKUP_PERMITS.acquire()).await else {
        return cancelled();
    };
    if cancel.is_cancelled() {
        return cancelled();
    }
    let sent = fingerprint.clone();
    let lookup =
        blocking(move || tagcore::acoustid::lookup(&key, &sent).map_err(|e| e.to_string())).await;
    drop(permit);
    ScanFileResult {
        fingerprint: Ok(fingerprint),
        lookup: Some(lookup),
    }
}

/// A file ready to submit, or why it can't be.
struct Prepared {
    /// Computed here (to keep for later), as opposed to taken from the file.
    computed: Option<Fingerprint>,
    submission: Result<Submission, String>,
}

async fn prepare_submission(job: SubmitJob, cancel: CancelToken) -> Prepared {
    let (fingerprint, computed) = match &job.fingerprint {
        Some(fp) => (Ok(Fingerprint::clone(fp)), None),
        None => {
            let Some(permit) = cancel.run(FINGERPRINT_PERMITS.acquire()).await else {
                return Prepared {
                    computed: None,
                    submission: Err(fl!("tagger-cancelled")),
                };
            };
            let path = job.path.clone();
            let result =
                blocking(move || fingerprint::compute(&path).map_err(|e| e.to_string())).await;
            drop(permit);
            match result {
                Ok(fp) => (Ok(fp.clone()), Some(fp)),
                Err(e) => (Err(e), None),
            }
        }
    };
    let submission = fingerprint.map(|fp| {
        // AcoustID only takes the MBID when the file is about as long as the
        // recording; the file's own length is what the tags describe.
        let mut tags = job.tags.clone();
        tags.set_length(fp.duration);
        Submission::new(
            fp.fingerprint,
            u32::try_from(fp.duration.as_secs()).unwrap_or(u32::MAX),
            Some(job.recording_id.clone()),
            Some(SubmissionTags::from_metadata(&tags)),
        )
    });
    Prepared {
        computed,
        submission,
    }
}

/// Fingerprints what needs it, then sends everything to AcoustID in batches.
pub async fn submit(start: SubmitStart, app_key: String) -> TaggerEvent {
    let SubmitStart {
        generation,
        jobs,
        cancel,
    } = start;
    let aborted = |error: String| TaggerEvent::SubmitAborted { generation, error };

    let user_key =
        match blocking(|| crate::credentials::retrieve_password(super::ACOUSTID_USER_KEY_ENTRY))
            .await
        {
            Ok(Some(key)) if !key.trim().is_empty() => key,
            Ok(_) => return aborted(fl!("tagger-notice-no-user-key")),
            Err(e) => return aborted(fl!("tagger-notice-keyring-failed", error = e)),
        };

    let files: Vec<FileId> = jobs.iter().map(|j| j.file).collect();
    let prepared: Vec<Option<Prepared>> = futures::future::join_all(
        jobs.into_iter()
            .map(|job| prepare_submission(job, cancel.clone())),
    )
    .await
    .into_iter()
    .map(Some)
    .collect();

    let mut results: Vec<SubmitResult> = Vec::with_capacity(files.len());
    let mut ready: Vec<(FileId, Option<Fingerprint>, Submission)> = Vec::new();
    for (file, item) in files.into_iter().zip(prepared) {
        match item {
            Some(Prepared {
                computed,
                submission: Ok(submission),
            }) => ready.push((file, computed, submission)),
            Some(Prepared {
                submission: Err(error),
                ..
            }) => results.push(SubmitResult {
                file,
                fingerprint: None,
                outcome: Err(error),
            }),
            None => results.push(SubmitResult {
                file,
                fingerprint: None,
                outcome: Err(fl!("tagger-fingerprint-failed")),
            }),
        }
    }

    if cancel.is_cancelled() {
        return aborted(fl!("tagger-cancelled"));
    }
    let (meta, items): (Vec<_>, Vec<_>) = ready
        .into_iter()
        .map(|(file, computed, submission)| ((file, computed), (file, submission)))
        .unzip();
    if !items.is_empty() {
        let sent = blocking_unless(&cancel, move || {
            Ok(tagcore::acoustid::submit::submit(
                &app_key, &user_key, items,
            ))
        })
        .await;
        match sent {
            Ok(report) => results.extend(jobs::map_submit_report(meta, &report)),
            Err(error) => {
                results.extend(meta.into_iter().map(|(file, fingerprint)| SubmitResult {
                    file,
                    fingerprint,
                    outcome: Err(error.clone()),
                }))
            }
        }
    }
    TaggerEvent::Submitted {
        generation,
        results,
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A scratch directory removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("aulos-work-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn a_missing_acoustid_key_is_reported_before_any_audio_is_read() {
        for key in ["", "   "] {
            let result = scan_file(
                PathBuf::from("/nonexistent/song.flac"),
                key.to_owned(),
                &CancelToken::new(),
            )
            .await;
            assert_eq!(result.fingerprint.unwrap_err(), fl!("tagger-scan-no-key"));
            assert!(result.lookup.is_none());
        }
    }

    #[tokio::test]
    async fn a_cancelled_scan_skips_the_file() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let result = scan_file(
            PathBuf::from("/nonexistent/song.flac"),
            "key".into(),
            &cancel,
        )
        .await;
        assert_eq!(result.fingerprint.unwrap_err(), fl!("tagger-cancelled"));
        assert!(result.lookup.is_none());
    }

    #[tokio::test]
    async fn cancelled_work_never_starts() {
        let ran = std::sync::Arc::new(AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&ran);
        let cancel = CancelToken::new();
        cancel.cancel();
        let result = blocking_unless(&cancel, move || {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await;
        assert_eq!(result.unwrap_err(), fl!("tagger-cancelled"));
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_folder_without_audio_is_an_error_not_an_empty_pick() {
        let dir = Scratch::new("folder");
        std::fs::write(dir.0.join("notes.txt"), "not audio").unwrap();
        match folder_files(dir.0.clone()).await {
            TaggerEvent::FilesPicked(Err(error)) => {
                assert_eq!(error, fl!("tagger-notice-no-audio"));
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_picture_that_cannot_be_read_names_its_file() {
        let dir = Scratch::new("image");
        let missing = dir.0.join("missing.png");
        match read_image(missing.clone(), ImageType::Front, Vec::new()).await {
            TaggerEvent::ImagePicked {
                result: Err(error), ..
            } => {
                assert!(error.contains("missing.png"), "{error}");
            }
            other => panic!("expected an error, got {other:?}"),
        }

        // Too large is refused from the file's size, without reading it.
        let huge = dir.0.join("huge.png");
        let file = std::fs::File::create(&huge).unwrap();
        file.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        match read_image(huge, ImageType::Front, Vec::new()).await {
            TaggerEvent::ImagePicked {
                result: Err(error), ..
            } => {
                assert!(error.contains("huge.png"), "{error}");
            }
            other => panic!("expected an error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn only_web_addresses_are_downloaded_as_pictures() {
        for url in ["", "ftp://host/a.png", "/home/me/a.png", "file:///a.png"] {
            match fetch_image_url(url.to_owned(), ImageType::Front, Vec::new()).await {
                TaggerEvent::ImagePicked {
                    result: Err(error), ..
                } => {
                    assert_eq!(error, fl!("tagger-ui-image-url-invalid"), "{url:?}");
                }
                other => panic!("expected an error for {url:?}, got {other:?}"),
            }
        }
    }
}
