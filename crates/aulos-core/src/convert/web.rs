// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The converter in the browser.
//!
//! A page has no paths to hand the pipeline, so the files the user picks are
//! read whole into the converter's in-memory files (`super::fs`), each pick
//! under a folder of its own (`/picked/<n>/<name>`, so a CUE sheet finds the
//! audio file picked with it). Jobs write into [`OUT_DIR`] there, and once a
//! job ends its outputs are taken out and saved through
//! [`crate::web_fs::save_output`]: into the folder the user chose, or as
//! downloads.

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// Takes every file out of `out_dir` and saves it (see
/// [`web_fs::save_output`]), keeping its folders below `out_dir`. The files
/// are taken before the first wait, so they are exactly those present when
/// this is first polled.
///
/// # Errors
/// The first save that failed; the files after it are still saved.
pub(super) async fn save_outputs(out_dir: &Path) -> Result<(), String> {
    let mut first_error = None;
    for (path, bytes) in fs::take_under(out_dir) {
        let relative = path.strip_prefix(out_dir).unwrap_or(&path).to_path_buf();
        if let Err(error) = web_fs::save_output(relative, bytes).await {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}
