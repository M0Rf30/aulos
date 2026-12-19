// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Pure helpers of the tag editor's background work: what the pickers
//! return, how work is split up, and how a
//! submission report maps back onto files.

use super::{FileId, SubmitResult};
use crate::fl;
use std::path::{Path, PathBuf};
use tagcore::acoustid::submit::{Failure, Outcome, Report};
use tagcore::fingerprint::Fingerprint;

/// Files read per background task.
pub const LOAD_CHUNK: usize = 16;
/// Splits `items` into consecutive groups of at most `size` (at least 1).
pub fn split_batches<T>(items: Vec<T>, size: usize) -> Vec<Vec<T>> {
    let size = size.max(1);
    let mut batches = Vec::with_capacity(items.len().div_ceil(size));
    let mut iter = items.into_iter().peekable();
    while iter.peek().is_some() {
        batches.push(iter.by_ref().take(size).collect());
    }
    batches
}

/// Whether `path` has an extension Aulos can decode.
pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(playcore::format::is_audio_only_extension)
}

/// Every audio file under `root` (recursively), sorted by path.
pub fn audio_files_under(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|path| is_audio_path(path))
        .collect();
    files.sort();
    files
}

/// The words for why AcoustID did not take every fingerprint: the first
/// request error when there is one, else what the overall outcome says.
pub fn submit_failure_text<K>(report: &Report<K>) -> String {
    if let Some(error) = report.errors.first() {
        return error.clone();
    }
    match report.outcome() {
        Outcome::Failed(Failure::BatchSizeZero) => fl!("tagger-submission-batch-size-zero"),
        Outcome::Failed(Failure::TooManyRetries) => fl!("tagger-submission-too-many-retries"),
        Outcome::Incomplete | Outcome::Success => fl!("tagger-submission-incomplete"),
    }
}

/// Maps the report of one `submit` call onto the files it carried, in
/// order. `batch` is each file with the fingerprint computed for it (kept
/// for later). Files the report lists as submitted succeed; the others fail
/// with [`submit_failure_text`].
pub fn map_submit_report(
    batch: Vec<(FileId, Option<Fingerprint>)>,
    report: &Report<FileId>,
) -> Vec<SubmitResult> {
    batch
        .into_iter()
        .map(|(file, fingerprint)| SubmitResult {
            file,
            fingerprint,
            outcome: if report.submitted.contains(&file) {
                Ok(())
            } else {
                Err(submit_failure_text(report))
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn batches_keep_order_and_bound_their_size() {
        let batches = split_batches((1..=7).collect::<Vec<_>>(), 3);
        assert_eq!(batches, vec![vec![1, 2, 3], vec![4, 5, 6], vec![7]]);
        assert!(split_batches(Vec::<u8>::new(), 3).is_empty());
        // A zero size still makes progress.
        assert_eq!(split_batches(vec![1, 2], 0), vec![vec![1], vec![2]]);
    }

    #[test]
    fn audio_paths_are_recognised_by_extension_ignoring_case() {
        assert!(is_audio_path(Path::new("/m/a.flac")));
        assert!(is_audio_path(Path::new("/m/a.MP3")));
        assert!(!is_audio_path(Path::new("/m/cover.jpg")));
        assert!(!is_audio_path(Path::new("/m/noext")));
    }

    #[test]
    fn folder_walk_keeps_audio_files_sorted_and_recurses() {
        let root = std::env::temp_dir().join(format!("aulos-tagger-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b/deep")).unwrap();
        std::fs::create_dir_all(root.join("a")).unwrap();
        for name in [
            "b/deep/3.ogg",
            "b/2.mp3",
            "a/1.flac",
            "a/cover.jpg",
            "z.txt",
            "0.opus",
        ] {
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let found = audio_files_under(&root);
        let names: Vec<_> = found
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect();
        assert_eq!(names, ["0.opus", "a/1.flac", "b/2.mp3", "b/deep/3.ogg"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn report(
        submitted: Vec<FileId>,
        errors: Vec<String>,
        failure: Option<Failure>,
    ) -> Report<FileId> {
        Report {
            submitted,
            errors,
            failure,
        }
    }

    #[test]
    fn submitted_files_succeed_and_the_rest_fail_with_the_first_error() {
        let results = map_submit_report(
            vec![(1, None), (2, None), (3, None)],
            &report(vec![1, 3], vec!["HTTP 503".into(), "other".into()], None),
        );
        assert_eq!(results[0].outcome, Ok(()));
        assert_eq!(results[1].outcome, Err("HTTP 503".to_owned()));
        assert_eq!(results[2].outcome, Ok(()));
        assert_eq!(
            results.iter().map(|r| r.file).collect::<Vec<_>>(),
            [1, 2, 3]
        );
    }

    #[test]
    fn a_report_without_errors_fails_unsubmitted_files_with_the_outcome() {
        let results = map_submit_report(
            vec![(1, None)],
            &report(vec![], vec![], Some(Failure::TooManyRetries)),
        );
        assert_eq!(
            results[0].outcome,
            Err(fl!("tagger-submission-too-many-retries"))
        );
    }

    #[test]
    fn computed_fingerprints_are_kept_even_when_the_submission_fails() {
        let fp = Fingerprint {
            fingerprint: "AQAA".into(),
            duration: Duration::from_secs(10),
        };
        let results = map_submit_report(
            vec![(1, Some(fp.clone())), (2, None)],
            &report(vec![], vec!["HTTP 503".into()], None),
        );
        assert!(results.iter().all(|r| r.outcome.is_err()));
        assert_eq!(results[0].fingerprint, Some(fp));
        assert!(results[1].fingerprint.is_none());
    }
}
