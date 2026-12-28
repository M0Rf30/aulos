// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Where a job's output goes, and how it gets there without ever being seen
//! half-written, tagged late, or in the way of another job.
//!
//! An output is encoded into a hidden `.part` file in its final folder (a
//! name no other job can pick, since it carries the job id), tagged there, and
//! only then moved to its real name — atomically claimed, so two jobs
//! converting same-named files side by side never overwrite each other. No
//! empty placeholder is left at the real name while the encode runs.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::naming::{self, NameFields};
use super::settings::ExistingPolicy;
use super::{ConvertError, JobId, JobSettings, fs};

/// How many ` (N)` suffixes to try before giving up.
const MAX_RENAMES: u32 = 1000;

/// The folders a job created, so a job that produced nothing can take them
/// away again (a pattern like `{album_artist}/{album}` makes new ones).
#[derive(Default)]
pub struct CreatedDirs(Mutex<Vec<PathBuf>>);

impl CreatedDirs {
    /// Creates `dir` and its missing parents, remembering which were missing.
    fn ensure(&self, dir: &Path) -> io::Result<()> {
        let mut missing: Vec<&Path> = dir
            .ancestors()
            .take_while(|p| !p.as_os_str().is_empty() && !fs::exists(p))
            .collect();
        missing.reverse();
        fs::create_dir_all(dir)?;
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(missing.into_iter().map(Path::to_path_buf));
        Ok(())
    }

    /// Removes the remembered folders that are empty, innermost first.
    pub fn remove_empty(&self) {
        let mut dirs = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while let Some(dir) = dirs.pop() {
            fs::remove_dir_if_empty(&dir);
        }
    }
}

/// An output about to be written.
pub enum Planned {
    /// The file exists and the policy says to leave it.
    Skip(PathBuf),
    Write(Pending),
}

/// An output being written: encode into [`Self::part`], then
/// [`Self::commit`]. Dropping it uncommitted deletes the partial file.
pub struct Pending {
    part: PathBuf,
    dir: PathBuf,
    stem: String,
    ext: &'static str,
    policy: ExistingPolicy,
    committed: bool,
}

/// What [`Pending::commit`] did.
pub enum Committed {
    Written(PathBuf),
    /// Written in place of a file that was there.
    Replaced(PathBuf),
    /// Another file appeared under the name since planning, and the policy
    /// is to skip.
    Skipped,
}

/// Plans the output for a file with `fields`: the job's pattern expanded
/// under the output folder (its folders created), with the format's
/// extension. `seq` tells the job's outputs apart; `sources` are the files
/// the job reads, which it must never replace, and `written` the outputs it
/// has already made.
///
/// # Errors
/// The output folder cannot be created, or overwriting would replace one of
/// `sources`.
pub fn plan(
    settings: &JobSettings,
    fields: &NameFields,
    sources: &[PathBuf],
    job: JobId,
    seq: u32,
    dirs: &CreatedDirs,
    written: &[PathBuf],
) -> Result<Planned, ConvertError> {
    let mut segments = naming::expand(&settings.name_pattern, fields);
    let stem = segments
        .pop()
        .expect("naming::expand always returns at least one segment");
    let dir = segments
        .iter()
        .fold(settings.out_dir.clone(), |dir, segment| dir.join(segment));
    let ext = settings.format.extension();
    let policy = settings.options.existing;

    let wanted = dir.join(format!("{stem}.{ext}"));
    if policy == ExistingPolicy::Skip
        && fs::exists(&wanted)
        && !written.iter().any(|w| fs::same_file(w, &wanted))
    {
        return Ok(Planned::Skip(wanted));
    }
    if policy == ExistingPolicy::Overwrite && sources.iter().any(|s| fs::same_file(s, &wanted)) {
        return Err(ConvertError::ReplacesSource);
    }
    dirs.ensure(&dir)?;
    Ok(Planned::Write(Pending {
        part: dir.join(format!(".aulos-{job}-{seq}.part")),
        dir,
        stem,
        ext,
        policy,
        committed: false,
    }))
}

impl Pending {
    /// The file to encode into.
    #[must_use]
    pub fn part(&self) -> &Path {
        &self.part
    }

    /// Size of the encoded file so far.
    #[must_use]
    pub fn len(&self) -> u64 {
        fs::len(&self.part).unwrap_or(0)
    }

    /// Moves the finished, tagged file to its name. The job's own outputs
    /// (`written`) are neither replaced nor a reason to skip: a second one of
    /// the same name is numbered, whatever the policy.
    ///
    /// # Errors
    /// The move failed, or no free name was found.
    pub fn commit(mut self, written: &[PathBuf]) -> Result<Committed, ConvertError> {
        let name = |n: u32| {
            if n == 0 {
                self.dir.join(format!("{}.{}", self.stem, self.ext))
            } else {
                self.dir.join(format!("{} ({n}).{}", self.stem, self.ext))
            }
        };
        let first = name(0);
        let policy = if written.iter().any(|w| fs::same_file(w, &first)) {
            ExistingPolicy::Rename
        } else {
            self.policy
        };
        let result = match policy {
            ExistingPolicy::Overwrite => {
                let replaced = fs::exists(&first);
                fs::rename(&self.part, &first).map(|()| {
                    if replaced {
                        Committed::Replaced(first)
                    } else {
                        Committed::Written(first)
                    }
                })
            }
            ExistingPolicy::Skip => match fs::move_no_replace(&self.part, &first) {
                Ok(()) => Ok(Committed::Written(first)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Committed::Skipped),
                Err(e) => Err(e),
            },
            ExistingPolicy::Rename => {
                let mut outcome = None;
                for n in 0..MAX_RENAMES {
                    let target = name(n);
                    match fs::move_no_replace(&self.part, &target) {
                        Ok(()) => {
                            outcome = Some(Ok(Committed::Written(target)));
                            break;
                        }
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(e) => {
                            outcome = Some(Err(e));
                            break;
                        }
                    }
                }
                outcome.unwrap_or_else(|| {
                    Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("no free output name for {}.{}", self.stem, self.ext),
                    ))
                })
            }
        };
        match result {
            Ok(committed) => {
                self.committed = !matches!(committed, Committed::Skipped);
                Ok(committed)
            }
            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::OutputFormat;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aulos-output-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn settings(dir: &Path, policy: ExistingPolicy) -> JobSettings {
        let mut s = JobSettings::for_test(OutputFormat::Flac, None, dir.to_path_buf());
        s.options.existing = policy;
        s
    }

    fn fields() -> NameFields {
        NameFields {
            stem: "song".into(),
            ..NameFields::default()
        }
    }

    fn write_part(pending: &Pending, bytes: &[u8]) {
        std::fs::write(pending.part(), bytes).unwrap();
    }

    fn plan_write(settings: &JobSettings, job: JobId, dirs: &CreatedDirs) -> Pending {
        match plan(settings, &fields(), &[], job, 0, dirs, &[]).unwrap() {
            Planned::Write(p) => p,
            Planned::Skip(_) => panic!("unexpected skip"),
        }
    }

    #[test]
    fn nothing_sits_at_the_real_name_until_the_encode_is_done() {
        let dir = scratch("placeholder");
        let s = settings(&dir, ExistingPolicy::Rename);
        let dirs = CreatedDirs::default();
        let pending = plan_write(&s, 1, &dirs);
        write_part(&pending, b"half");
        assert!(!dir.join("song.flac").exists());
        let Committed::Written(path) = pending.commit(&[]).unwrap() else {
            panic!("expected a written file");
        };
        assert_eq!(path, dir.join("song.flac"));
        assert_eq!(std::fs::read(&path).unwrap(), b"half");
        assert!(!dir.join(".aulos-1-0.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn same_named_outputs_of_parallel_jobs_get_distinct_names() {
        let dir = scratch("parallel");
        let s = settings(&dir, ExistingPolicy::Rename);
        let dirs = CreatedDirs::default();
        let a = plan_write(&s, 1, &dirs);
        let b = plan_write(&s, 2, &dirs);
        let c = plan_write(&s, 3, &dirs);
        for (p, bytes) in [(&a, b"a"), (&b, b"b"), (&c, b"c")] {
            write_part(p, bytes);
        }
        let paths: Vec<PathBuf> = [b, a, c]
            .into_iter()
            .map(|p| match p.commit(&[]).unwrap() {
                Committed::Written(path) => path,
                Committed::Replaced(_) | Committed::Skipped => panic!(),
            })
            .collect();
        assert_eq!(
            paths,
            [
                dir.join("song.flac"),
                dir.join("song (1).flac"),
                dir.join("song (2).flac")
            ]
        );
        assert_eq!(std::fs::read(&paths[0]).unwrap(), b"b");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skip_leaves_an_existing_file_and_plans_no_work() {
        let dir = scratch("skip");
        std::fs::write(dir.join("song.flac"), b"mine").unwrap();
        let s = settings(&dir, ExistingPolicy::Skip);
        let planned = plan(&s, &fields(), &[], 1, 0, &CreatedDirs::default(), &[]).unwrap();
        assert!(matches!(planned, Planned::Skip(p) if p == dir.join("song.flac")));
        assert_eq!(std::fs::read(dir.join("song.flac")).unwrap(), b"mine");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn skip_notices_a_file_that_appeared_while_encoding() {
        let dir = scratch("skip-race");
        let s = settings(&dir, ExistingPolicy::Skip);
        let pending = plan_write(&s, 1, &CreatedDirs::default());
        write_part(&pending, b"new");
        std::fs::write(dir.join("song.flac"), b"theirs").unwrap();
        assert!(matches!(pending.commit(&[]).unwrap(), Committed::Skipped));
        assert_eq!(std::fs::read(dir.join("song.flac")).unwrap(), b"theirs");
        assert!(!dir.join(".aulos-1-0.part").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn overwrite_replaces_only_when_the_new_file_is_complete() {
        let dir = scratch("overwrite");
        std::fs::write(dir.join("song.flac"), b"old").unwrap();
        let s = settings(&dir, ExistingPolicy::Overwrite);
        let dirs = CreatedDirs::default();
        let failed = plan_write(&s, 1, &dirs);
        write_part(&failed, b"partial");
        drop(failed);
        assert_eq!(std::fs::read(dir.join("song.flac")).unwrap(), b"old");
        assert!(!dir.join(".aulos-1-0.part").exists());

        let ok = plan_write(&s, 2, &dirs);
        write_part(&ok, b"new");
        assert!(matches!(ok.commit(&[]).unwrap(), Committed::Replaced(_)));
        assert_eq!(std::fs::read(dir.join("song.flac")).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_job_never_replaces_its_own_output() {
        let dir = scratch("own");
        std::fs::write(dir.join("song.flac"), b"old").unwrap();
        let s = settings(&dir, ExistingPolicy::Overwrite);
        let dirs = CreatedDirs::default();
        let a = plan_write(&s, 1, &dirs);
        write_part(&a, b"a");
        let Committed::Replaced(first) = a.commit(&[]).unwrap() else {
            panic!("expected a replaced file");
        };
        let b = plan_write(&s, 1, &dirs);
        write_part(&b, b"b");
        let Committed::Written(second) = b.commit(std::slice::from_ref(&first)).unwrap() else {
            panic!("expected a new file");
        };
        assert_eq!(second, dir.join("song (1).flac"));
        assert_eq!(std::fs::read(&first).unwrap(), b"a");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn overwrite_onto_the_source_is_refused() {
        let dir = scratch("overwrite-source");
        let source = dir.join("song.flac");
        std::fs::write(&source, b"original").unwrap();
        let s = settings(&dir, ExistingPolicy::Overwrite);
        let planned = plan(
            &s,
            &fields(),
            std::slice::from_ref(&source),
            1,
            0,
            &CreatedDirs::default(),
            &[],
        );
        assert!(matches!(planned, Err(ConvertError::ReplacesSource)));
        assert_eq!(std::fs::read(&source).unwrap(), b"original");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_made_for_an_abandoned_output_are_removed_again() {
        let dir = scratch("dirs");
        let mut s = settings(&dir, ExistingPolicy::Rename);
        s.name_pattern = "{album_artist}/{album}/{title}".into();
        let mut f = fields();
        f.album_artist = "Artist".into();
        f.album = "Album".into();
        f.title = "Song".into();
        let dirs = CreatedDirs::default();
        let Planned::Write(pending) = plan(&s, &f, &[], 1, 0, &dirs, &[]).unwrap() else {
            panic!()
        };
        assert!(dir.join("Artist/Album").is_dir());
        drop(pending);
        dirs.remove_empty();
        assert!(!dir.join("Artist").exists());
        assert!(dir.is_dir(), "the output folder itself was there before");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_with_output_in_them_stay() {
        let dir = scratch("dirs-keep");
        let mut s = settings(&dir, ExistingPolicy::Rename);
        s.name_pattern = "{album}/{title}".into();
        let mut f = fields();
        f.album = "Album".into();
        f.title = "Song".into();
        let dirs = CreatedDirs::default();
        let Planned::Write(pending) = plan(&s, &f, &[], 1, 0, &dirs, &[]).unwrap() else {
            panic!()
        };
        write_part(&pending, b"x");
        pending.commit(&[]).unwrap();
        dirs.remove_empty();
        assert!(dir.join("Album/Song.flac").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
