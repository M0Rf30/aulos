// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The converter in the browser.
//!
//! A page has no paths to hand the pipeline, so the files the user picks are
//! read whole into the converter's in-memory files (`super::fs`), each pick
//! under a folder of its own (`/picked/<n>/<name>`, so a CUE sheet finds the
//! audio file picked with it). Jobs write into [`OUT_DIR`] there, and once a
//! job ends its outputs are taken out and saved through
//! [`crate::web_fs::save_outputs`]: into the folder the user chose, or, when
//! there is none, queued until the converter has gone idle and then downloaded
//! as one file or one zip (see [`InFlight`]).

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use super::{ConvertJob, fs};
use crate::web_fs;

/// The in-memory folder jobs write into.
pub const OUT_DIR: &str = "/converted";

/// The in-memory folder picked sources live under.
const PICKED_DIR: &str = "/picked";

/// Largest file read into memory (the page holds the source and its output
/// at once).
const PICK_LIMIT: u64 = 1 << 30;

/// The `accept` list of the file picker: what the desktop picker offers.
static ACCEPT: LazyLock<String> = LazyLock::new(|| {
    playcore::format::SUPPORTED_EXTENSIONS
        .iter()
        .chain(["cue", "mkv", "mov", "avi"].iter())
        .map(|ext| format!(".{ext}"))
        .collect::<Vec<_>>()
        .join(",")
});

/// Numbers the picks, naming their folders.
static NEXT_PICK: AtomicU64 = AtomicU64::new(0);

/// Files the user picked for converting.
pub struct PickedSources {
    /// Their paths, ready for [`crate::session::convert::ConvertState::enqueue`].
    pub paths: Vec<PathBuf>,
    /// How many were skipped for being too large to read into memory.
    pub too_large: usize,
}

/// Lets the user pick files to convert and reads them in; nothing is picked
/// on cancel. Must be called from a user gesture.
///
/// # Errors
/// A message when the dialog cannot be opened or a file cannot be read.
pub async fn pick_sources() -> Result<PickedSources, String> {
    let picked = web_fs::pick_files(ACCEPT.as_str(), PICK_LIMIT).await?;
    let dir = Path::new(PICKED_DIR).join(NEXT_PICK.fetch_add(1, Ordering::Relaxed).to_string());
    let paths = picked
        .files
        .into_iter()
        .map(|(name, bytes)| {
            let path = dir.join(name);
            fs::insert(path.clone(), bytes);
            path
        })
        .collect();
    Ok(PickedSources {
        paths,
        too_large: picked.too_large,
    })
}

/// Drops the picks none of `jobs` reads from any more.
pub(super) fn release_unused_sources(jobs: &[ConvertJob]) {
    fs::retain(|path| {
        !path.starts_with(PICKED_DIR) || jobs.iter().any(|job| job.source.parent() == path.parent())
    });
}

/// Takes every file out of `out_dir` and saves them (see
/// [`web_fs::save_outputs`]), keeping their folders below `out_dir`. The files
/// are taken before the first wait, so they are exactly those present when
/// this is first polled.
///
/// # Errors
/// The first save that failed; the files after it are still saved.
pub(super) async fn save_outputs(out_dir: &Path) -> Result<(), String> {
    let files = fs::take_under(out_dir)
        .into_iter()
        .map(|(path, bytes)| {
            (
                path.strip_prefix(out_dir).unwrap_or(&path).to_path_buf(),
                bytes,
            )
        })
        .collect();
    web_fs::save_outputs(files).await
}

/// Jobs between their start and their outputs being saved.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
/// Counts job starts, so a pending download can tell a new job began while it waited.
static STARTS: AtomicU64 = AtomicU64::new(0);

/// How long the converter must stay idle before the queued downloads are offered. A finished job's
/// event reaches the session, which starts the next one, within one pass of the browser's event
/// loop; this is far longer than that and short enough to feel immediate.
const SETTLE: Duration = Duration::from_millis(1500);

/// A job in progress. When the last one ends and no other starts within [`SETTLE`], the outputs
/// queued for download are offered together: a batch of files becomes one zip rather than a
/// download (and a browser prompt) per file.
pub(super) struct InFlight;

impl InFlight {
    pub(super) fn enter() -> Self {
        IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
        STARTS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if IN_FLIGHT.fetch_sub(1, Ordering::Relaxed) != 1 {
            return;
        }
        let starts = STARTS.load(Ordering::Relaxed);
        wasm_bindgen_futures::spawn_local(async move {
            crate::task::sleep(SETTLE).await;
            if IN_FLIGHT.load(Ordering::Relaxed) == 0
                && STARTS.load(Ordering::Relaxed) == starts
                && let Err(error) = web_fs::download_outputs()
            {
                tracing::warn!("Converted files could not be downloaded: {error}");
            }
        });
    }
}
