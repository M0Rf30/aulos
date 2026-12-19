// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Rewriting an existing file where the platform does not let the app do it by path.
//!
//! The tag editor saves in place: tagcore writes a sibling temp file and renames it over the
//! original. Android's scoped storage allows that only in some places; elsewhere the app holds a
//! grant on a folder (or on a document it was handed) that only the platform's file API honours,
//! and a document picked through the system dialog is only a *copy* in the app's private
//! directory, whose original must be written back. The platform installs an [`EditStaging`]
//! ([`set_edit_staging`]); every edit of an existing file goes through [`edit_file`], which
//! writes to a scratch copy and hands the finished file to the platform. A desktop build
//! installs none and writes where it is told to.
//!
//! Nothing here reports success for a write that only reached a copy: when the platform cannot
//! deliver the result to the original, the edit fails with its reason.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// How an existing file can be rewritten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditPlan {
    /// Write the file itself (and its sibling temp file) by path.
    InPlace,
    /// Write a copy inside `dir`, a scratch directory, and hand the result to
    /// [`EditStaging::deliver`].
    Staged { dir: PathBuf },
    /// The file cannot be changed at all; the reason is meant for the user.
    Unavailable(String),
}

/// The platform's way of writing files the app cannot rewrite by path.
pub trait EditStaging: Send + Sync + 'static {
    /// How `file` (an existing file) can be rewritten. Blocking.
    fn plan(&self, file: &Path) -> EditPlan;

    /// Replaces `original` with `staged`, a finished file inside a directory [`plan`](Self::plan)
    /// returned for it. Blocking.
    ///
    /// # Errors
    /// The platform's reason the original could not be replaced.
    fn deliver(&self, original: &Path, staged: &Path) -> Result<(), String>;
}

static STAGING: OnceLock<Box<dyn EditStaging>> = OnceLock::new();

/// Installs the platform's [`EditStaging`]; `false` when one is installed already.
pub fn set_edit_staging(staging: impl EditStaging) -> bool {
    STAGING.set(Box::new(staging)).is_ok()
}

/// How `file` can be rewritten on this platform.
#[must_use]
pub fn plan(file: &Path) -> EditPlan {
    plan_with(STAGING.get().map(Box::as_ref), file)
}

/// Whether `file` can be edited, as the reason it cannot when not. Blocking: a platform may
/// have to ask the system.
///
/// # Errors
/// The reason `file` is read-only here.
pub fn check_editable(file: &Path) -> Result<(), String> {
    match plan(file) {
        EditPlan::Unavailable(reason) => Err(reason),
        EditPlan::InPlace | EditPlan::Staged { .. } => Ok(()),
    }
}

/// Runs `write` on the file to change: `file` itself, or, where the platform requires it, a
/// scratch copy that is delivered over `file` once `write` succeeded. `write` must replace the
/// file's content (it may create siblings, which are not delivered). Blocking.
///
/// # Errors
/// `write`'s error, or why the copy could not be made or delivered.
pub fn edit_file<T>(
    file: &Path,
    write: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    edit_with(STAGING.get().map(Box::as_ref), file, write)
}

fn plan_with(staging: Option<&dyn EditStaging>, file: &Path) -> EditPlan {
    staging.map_or(EditPlan::InPlace, |staging| staging.plan(file))
}

fn edit_with<T>(
    staging: Option<&dyn EditStaging>,
    file: &Path,
    write: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let (staging, dir) = match (staging, plan_with(staging, file)) {
        (Some(staging), EditPlan::Staged { dir }) => (staging, dir),
        (_, EditPlan::Unavailable(reason)) => return Err(reason),
        _ => return write(file),
    };
    let name = file
        .file_name()
        .ok_or_else(|| format!("{} has no file name", file.display()))?;
    let staged = dir.join(name);
    let outcome = std::fs::copy(file, &staged)
        .map_err(|error| format!("{}: {error}", file.display()))
        .and_then(|_| write(&staged))
        .and_then(|value| staging.deliver(file, &staged).map(|()| value));
    let _ = std::fs::remove_file(&staged);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A fresh directory removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(label: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "aulos-edit-{label}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fake {
        plan: EditPlan,
        deliver_error: Option<String>,
        delivered: Mutex<Vec<(PathBuf, Vec<u8>)>>,
    }

    // The fake is used from one thread; `EditStaging`'s bounds are for the global.
    impl EditStaging for Fake {
        fn plan(&self, _: &Path) -> EditPlan {
            self.plan.clone()
        }

        fn deliver(&self, original: &Path, staged: &Path) -> Result<(), String> {
            if let Some(error) = &self.deliver_error {
                return Err(error.clone());
            }
            self.delivered
                .lock()
                .unwrap()
                .push((original.to_owned(), std::fs::read(staged).unwrap()));
            Ok(())
        }
    }

    fn fake(plan: EditPlan, deliver_error: Option<&str>) -> Fake {
        Fake {
            plan,
            deliver_error: deliver_error.map(str::to_owned),
            delivered: Mutex::default(),
        }
    }

    fn write_marker(path: &Path) -> Result<u8, String> {
        std::fs::write(path, b"edited").map_err(|e| e.to_string())?;
        Ok(7)
    }

    #[test]
    fn without_staging_the_file_itself_is_written() {
        let dir = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        assert_eq!(edit_with(None, &file, write_marker), Ok(7));
        assert_eq!(std::fs::read(&file).unwrap(), b"edited");
    }

    #[test]
    fn in_place_plan_writes_the_file_itself() {
        let dir = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        let staging = fake(EditPlan::InPlace, None);
        assert_eq!(edit_with(Some(&staging), &file, write_marker), Ok(7));
        assert_eq!(std::fs::read(&file).unwrap(), b"edited");
        assert!(staging.delivered.lock().unwrap().is_empty());
    }

    #[test]
    fn staged_plan_edits_a_copy_and_delivers_it_leaving_nothing_behind() {
        let dir = Dir::new("t");
        let scratch = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        let staging = fake(
            EditPlan::Staged {
                dir: scratch.path().to_owned(),
            },
            None,
        );
        assert_eq!(edit_with(Some(&staging), &file, write_marker), Ok(7));
        // The original is the platform's to replace; the write only touched the copy.
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
        assert_eq!(
            staging.delivered.lock().unwrap().as_slice(),
            [(file, b"edited".to_vec())]
        );
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_delivery_fails_the_edit() {
        let dir = Dir::new("t");
        let scratch = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        let staging = fake(
            EditPlan::Staged {
                dir: scratch.path().to_owned(),
            },
            Some("no grant"),
        );
        assert_eq!(
            edit_with(Some(&staging), &file, write_marker),
            Err("no grant".to_owned())
        );
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_write_is_not_delivered() {
        let dir = Dir::new("t");
        let scratch = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        let staging = fake(
            EditPlan::Staged {
                dir: scratch.path().to_owned(),
            },
            None,
        );
        let result = edit_with(Some(&staging), &file, |_| -> Result<(), String> {
            Err("bad tags".to_owned())
        });
        assert_eq!(result, Err("bad tags".to_owned()));
        assert!(staging.delivered.lock().unwrap().is_empty());
    }

    #[test]
    fn an_unavailable_file_is_refused_without_writing() {
        let dir = Dir::new("t");
        let file = dir.path().join("a.flac");
        std::fs::write(&file, b"original").unwrap();
        let staging = fake(EditPlan::Unavailable("copy of a document".to_owned()), None);
        let result = edit_with(Some(&staging), &file, write_marker);
        assert_eq!(result, Err("copy of a document".to_owned()));
        assert_eq!(std::fs::read(&file).unwrap(), b"original");
    }
}
