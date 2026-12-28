// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The converter's job list as it is kept between runs: what is queued, and
//! how the finished jobs ended (outputs, warnings, the error detail).
//!
//! Jobs that were running or waiting for a slot when the app closed come back
//! queued, to be started again; their settings are taken afresh at Start.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{ConvertJob, JobId, JobKind, JobSettings, JobState, JobWarning};

/// Bumped when the stored shape changes incompatibly; other versions are
/// ignored rather than guessed at.
const VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    version: u32,
    next_id: u64,
    jobs: Vec<StoredJob>,
}

#[derive(Debug, Serialize, Deserialize)]
enum StoredState {
    Queued,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredJob {
    id: JobId,
    source: PathBuf,
    kind: JobKind,
    state: StoredState,
    /// What a finished job ran with (queued jobs have none yet).
    settings: Option<JobSettings>,
    output_bytes: Option<u64>,
    outputs: Vec<PathBuf>,
    skipped: u32,
    warnings: Vec<JobWarning>,
    detail: Option<String>,
}

/// The JSON of `jobs`.
pub(crate) fn snapshot(next_id: u64, jobs: &[ConvertJob]) -> String {
    let jobs = jobs
        .iter()
        .map(|job| {
            let state = match &job.state {
                JobState::Queued | JobState::Running => StoredState::Queued,
                JobState::Done => StoredState::Done,
                JobState::Failed(reason) => StoredState::Failed(reason.clone()),
                JobState::Cancelled => StoredState::Cancelled,
            };
            let finished = !matches!(state, StoredState::Queued);
            StoredJob {
                id: job.id,
                source: job.source.clone(),
                kind: job.kind,
                settings: job.settings.clone().filter(|_| finished),
                state,
                output_bytes: job.output_bytes,
                outputs: job.outputs.clone(),
                skipped: job.skipped,
                warnings: job.warnings.clone(),
                detail: job.error_detail.clone(),
            }
        })
        // JSON holds only UTF-8 paths: a job with another is left out, rather
        // than the whole queue failing to serialize.
        .filter(|job| serde_json::to_value(job).is_ok())
        .collect();
    let stored = Stored {
        version: VERSION,
        next_id,
        jobs,
    };
    serde_json::to_string(&stored).unwrap_or_default()
}

/// The jobs and the next free id stored in `json`; `None` for anything that
/// is not a current-version snapshot. (The browser keeps no queue.)
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn restore(json: &str) -> Option<(u64, Vec<ConvertJob>)> {
    let stored: Stored = serde_json::from_str(json).ok()?;
    if stored.version != VERSION {
        return None;
    }
    let jobs = stored
        .jobs
        .into_iter()
        .map(|stored| {
            let mut job = ConvertJob::new(stored.id, stored.source, stored.kind);
            job.state = match stored.state {
                StoredState::Queued => JobState::Queued,
                StoredState::Done => JobState::Done,
                StoredState::Failed(reason) => JobState::Failed(reason),
                StoredState::Cancelled => JobState::Cancelled,
            };
            job.settings = stored.settings;
            job.output_bytes = stored.output_bytes;
            job.outputs = stored.outputs;
            job.skipped = stored.skipped;
            job.warnings = stored.warnings;
            job.error_detail = stored.detail;
            job
        })
        .collect();
    Some((stored.next_id, jobs))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::convert::{OutputFormat, WarningKind};

    #[test]
    fn finished_jobs_keep_their_results_and_unfinished_ones_come_back_queued() {
        let mut done = ConvertJob::new(3, "/m/a.flac".into(), JobKind::Convert);
        done.start(JobSettings::for_test(
            OutputFormat::Opus,
            Some(48_000),
            "/out".into(),
        ));
        done.state = JobState::Done;
        done.output_bytes = Some(1234);
        done.outputs = vec!["/out/a.opus".into()];
        done.skipped = 1;
        done.warnings = vec![JobWarning {
            track: Some(2),
            kind: WarningKind::Clipped { samples: 9 },
        }];
        let mut failed = ConvertJob::new(4, "/m/b.cue".into(), JobKind::CueSplit);
        failed.state = JobState::Failed("boom".into());
        failed.error_detail = Some("long story".into());
        let mut running = ConvertJob::new(5, "/m/c.wav".into(), JobKind::Convert);
        running.start(JobSettings::for_test(
            OutputFormat::Flac,
            None,
            "/out".into(),
        ));

        let json = snapshot(6, &[done, failed, running]);
        let (next_id, jobs) = restore(&json).expect("round trip");

        assert_eq!(next_id, 6);
        assert_eq!(jobs[0].state, JobState::Done);
        assert_eq!(jobs[0].outputs, [PathBuf::from("/out/a.opus")]);
        assert_eq!(jobs[0].output_bytes, Some(1234));
        assert_eq!(jobs[0].skipped, 1);
        assert_eq!(jobs[0].warnings.len(), 1);
        assert_eq!(
            jobs[0].settings.as_ref().map(|s| s.format),
            Some(OutputFormat::Opus)
        );
        assert_eq!(jobs[1].state, JobState::Failed("boom".into()));
        assert_eq!(jobs[1].error_detail.as_deref(), Some("long story"));
        assert_eq!(jobs[1].kind, JobKind::CueSplit);
        assert_eq!(
            jobs[2].state,
            JobState::Queued,
            "a run cut short starts over"
        );
        assert!(jobs[2].settings.is_none() && !jobs[2].scheduled);
    }

    #[cfg(unix)]
    #[test]
    fn a_path_json_cannot_hold_does_not_empty_the_queue() {
        use std::os::unix::ffi::OsStrExt;
        let latin1 = PathBuf::from(std::ffi::OsStr::from_bytes(b"/m/caf\xe9.flac"));
        let jobs = [
            ConvertJob::new(1, latin1, JobKind::Convert),
            ConvertJob::new(2, "/m/b.flac".into(), JobKind::Convert),
        ];
        let (next_id, restored) = restore(&snapshot(3, &jobs)).expect("round trip");
        assert_eq!(next_id, 3);
        assert_eq!(restored.iter().map(|j| j.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn other_versions_and_garbage_are_ignored() {
        assert!(restore("not json").is_none());
        assert!(restore(r#"{"version":99,"next_id":0,"jobs":[]}"#).is_none());
    }
}
