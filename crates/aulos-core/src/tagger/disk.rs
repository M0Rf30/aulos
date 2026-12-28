// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reading and writing one file's tags, with the guard rails around a write:
//! the file must not have changed since it was read, the result is read back
//! and compared with what was meant to be written, and links, permissions and
//! ownership survive the rewrite.
//!
//! All of it is blocking; [`super::work`] runs it on the blocking pool.

use super::cancel::CancelToken;
use super::edit::RATING;
use super::state::LoadedFile;
use crate::fl;
use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tagcore::file::WriteOptions;
use tagcore::{CoverImage, Metadata};

/// What identifies the version of a file on disk: when it was modified and
/// how big it is. A save checks it against the stamp taken when the file was
/// read, so edits are not written over a file another program has changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl DiskStamp {
    /// The stamp of `path` (symbolic links followed).
    ///
    /// # Errors
    /// The file's metadata could not be read.
    pub fn of(path: &Path) -> std::io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        Ok(Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        })
    }
}

/// Why a file was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// The job was cancelled before this file was reached.
    Cancelled,
    /// The file changed on disk after it was read; nothing was written.
    ChangedOnDisk,
    /// The write (or the read-back) failed.
    Failed(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str(&fl!("tagger-save-cancelled")),
            Self::ChangedOnDisk => f.write_str(&fl!("tagger-save-changed-on-disk")),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

/// How a file is written.
#[derive(Debug, Clone)]
pub struct SaveSpec {
    pub options: WriteOptions,
    pub preserve_timestamps: bool,
    pub verify: bool,
}

/// A file that was written.
#[derive(Debug, Clone)]
pub struct SavedFile {
    /// The tags the file has now: read back from it when verifying, else
    /// the tags that were written.
    pub tags: Metadata,
    pub stamp: Option<DiskStamp>,
    pub duration_secs: Option<f64>,
    /// Fields that did not come back as written (the format cannot store
    /// them, or stores them differently); empty when everything survived or
    /// the file was not read back.
    pub altered: Vec<String>,
}

/// Reads one file's tags, container and duration. The hidden `~length` that
/// `tagcore::file::load` adds is dropped: the editor only works on what is
/// stored in the file.
#[must_use]
pub fn read_file(path: PathBuf) -> LoadedFile {
    // Before reading: a change made while the file is read must show up as
    // "changed on disk" when saving, not be taken for what was read.
    let stamp = DiskStamp::of(&path).ok();
    let loaded = tagcore::file::sniff(&path)
        .and_then(|container| tagcore::file::load(&path).map(|file| (container, file)));
    match loaded {
        Ok((container, file)) => {
            let duration_secs = file
                .properties
                .duration
                .map(|d| d.as_secs_f64())
                .filter(|d| *d > 0.0);
            let mut tags = file.metadata;
            tags.remove(tagcore::metadata::LENGTH);
            let write_block = if container.is_writable() {
                crate::edit_staging::check_editable(&path).err()
            } else {
                None
            };
            LoadedFile {
                stamp,
                path,
                read: Ok((container, tags)),
                duration_secs,
                write_block,
            }
        }
        Err(e) => LoadedFile {
            path,
            read: Err(e.to_string()),
            duration_secs: None,
            stamp: None,
            write_block: None,
        },
    }
}

/// Writes `tags` to `path`.
///
/// With `expected`, the file must still look like that stamp, else nothing is
/// written ([`SaveError::ChangedOnDisk`]). A symbolic link is followed: the
/// file it points to is rewritten and the link stays. Permissions survive the
/// rewrite in tagcore; on Unix the owner and group are put back afterwards
/// (when the process may). Hard links and extended attributes cannot be
/// carried over a rewrite by rename: the other names keep the old content.
///
/// # Errors
/// See [`SaveError`].
pub fn write_file(
    path: &Path,
    tags: &Metadata,
    spec: &SaveSpec,
    expected: Option<DiskStamp>,
    cancel: &CancelToken,
) -> Result<SavedFile, SaveError> {
    if cancel.is_cancelled() {
        return Err(SaveError::Cancelled);
    }
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(expected) = expected {
        match DiskStamp::of(&target) {
            Ok(now) if now == expected => {}
            Ok(_) => return Err(SaveError::ChangedOnDisk),
            Err(e) => return Err(SaveError::Failed(format!("{}: {e}", target.display()))),
        }
    }
    #[cfg(unix)]
    let owner = std::fs::metadata(&target).ok();

    crate::edit_staging::edit_file(&target, |file| {
        tagcore::file::save(file, tags, &spec.options, spec.preserve_timestamps)
            .map_err(|e| e.to_string())
    })
    .map_err(SaveError::Failed)?;

    #[cfg(unix)]
    if let Some(before) = owner {
        restore_owner(&target, &before);
    }

    let stamp = DiskStamp::of(&target).ok();
    if !spec.verify {
        return Ok(SavedFile {
            tags: tags.clone(),
            stamp,
            duration_secs: None,
            altered: Vec::new(),
        });
    }
    let back = read_file(target);
    match back.read {
        Ok((_, read)) => Ok(SavedFile {
            altered: altered_keys(tags, &read),
            tags: read,
            stamp,
            duration_secs: back.duration_secs,
        }),
        Err(e) => Err(SaveError::Failed(fl!(
            "tagger-save-readback-failed",
            error = e
        ))),
    }
}

/// Gives `path` back its owner and group when the rewrite changed them.
#[cfg(unix)]
fn restore_owner(path: &Path, before: &std::fs::Metadata) {
    use std::os::unix::fs::MetadataExt;
    let Ok(after) = std::fs::metadata(path) else {
        return;
    };
    if (after.uid(), after.gid()) != (before.uid(), before.gid()) {
        // Only root (or the owner, for the group) may; otherwise the file
        // simply keeps the user's own ownership.
        let _ = std::os::unix::fs::chown(path, Some(before.uid()), Some(before.gid()));
    }
}

/// The fields of `written` that `read` does not hold as they were written,
/// and the fields only `read` has, sorted. Pictures are one pseudo field,
/// `"pictures"`.
#[must_use]
pub fn altered_keys(written: &Metadata, read: &Metadata) -> Vec<String> {
    let listed = |key: &str| !key.starts_with('~') || key == RATING;
    let mut altered: BTreeSet<String> = BTreeSet::new();
    for (key, values) in written.iter().filter(|(key, _)| listed(key)) {
        if read.get_all(key) != values {
            altered.insert(key.to_owned());
        }
    }
    for (key, _) in read.iter().filter(|(key, _)| listed(key)) {
        if written.get_all(key).is_empty() {
            altered.insert(key.to_owned());
        }
    }
    if !same_pictures(&written.images, &read.images) {
        altered.insert("pictures".to_owned());
    }
    altered.into_iter().collect()
}

fn same_pictures(a: &[CoverImage], b: &[CoverImage]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p == q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tagger::settings::WriteSettings;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tagcore::{ImageType, keys};

    /// A scratch directory removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "aulos-tagger-disk-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A copy of a tag I/O fixture.
        fn fixture(&self, name: &str) -> PathBuf {
            let from = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/tagio")
                .join(name);
            let to = self.0.join(name);
            std::fs::copy(from, &to).unwrap();
            to
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn spec() -> SaveSpec {
        SaveSpec {
            options: WriteSettings::default().to_options(),
            preserve_timestamps: false,
            verify: true,
        }
    }

    fn read(path: &Path) -> Metadata {
        read_file(path.to_owned()).read.expect("readable").1
    }

    fn png() -> CoverImage {
        let bytes = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R',
            0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89,
        ];
        CoverImage::new(bytes.to_vec(), "image/png", ImageType::Front, "")
    }

    fn edited(base: &Metadata) -> Metadata {
        let mut tags = base.clone();
        tags.set(keys::TITLE, "Tïtle ✓");
        tags.set(keys::ARTIST, "Artist");
        tags.set(keys::ALBUM, "Albüm");
        tags.set(keys::ALBUMARTIST, "Album Artist");
        tags.set(keys::DATE, "2001-05-03");
        tags.set(keys::TRACKNUMBER, "3");
        tags.set(keys::TOTALTRACKS, "12");
        tags.set(keys::GENRE, "Ambient");
        tags
    }

    #[test]
    fn altered_keys_lists_what_differs_either_way_ignoring_hidden_variables() {
        let written = tags(&[(keys::TITLE, "T"), (keys::GENRE, "A"), ("~length", "1")]);
        let mut read = tags(&[(keys::TITLE, "T"), (keys::GENRE, "B"), (keys::COMMENT, "c")]);
        assert_eq!(altered_keys(&written, &read), [keys::COMMENT, keys::GENRE]);
        read.set(keys::GENRE, "A");
        read.remove(keys::COMMENT);
        assert!(altered_keys(&written, &read).is_empty());
        // The rating is a hidden variable that counts.
        let mut with_rating = written.clone();
        with_rating.set(RATING, "4");
        assert_eq!(altered_keys(&with_rating, &read), [RATING]);
    }

    fn tags(pairs: &[(&str, &str)]) -> Metadata {
        let mut m = Metadata::new();
        for (k, v) in pairs {
            m.add(k, *v);
        }
        m
    }

    #[test]
    fn pictures_are_compared_by_content_not_order() {
        let a = CoverImage::new(vec![1, 2, 3], "image/png", ImageType::Front, "");
        let b = CoverImage::new(vec![4, 5, 6], "image/png", ImageType::Back, "");
        let mut written = Metadata::new();
        written.images = vec![a.clone(), b.clone()];
        let mut read = Metadata::new();
        read.images = vec![b, a.clone()];
        assert!(altered_keys(&written, &read).is_empty());
        read.images = vec![a];
        assert_eq!(altered_keys(&written, &read), ["pictures"]);
    }

    /// Every writable format keeps what the editor writes, and the file the
    /// state takes over is what a fresh read of the file gives.
    #[test]
    fn every_writable_fixture_round_trips_through_write_file() {
        let scratch = Scratch::new();
        let mut written = Vec::new();
        for name in [
            "plain.mp3",
            "v23.mp3",
            "tagged.flac",
            "tagged.m4a",
            "tagged.opus",
            "plain.ogg",
            "plain.wav",
            "plain.aiff",
        ] {
            let path = scratch.fixture(name);
            let loaded = read_file(path.clone());
            let (container, base) = loaded.read.expect("fixture reads");
            assert!(container.is_writable(), "{name}");
            let mut tags = edited(&base);
            tags.images = vec![png()];
            let saved = write_file(&path, &tags, &spec(), loaded.stamp, &CancelToken::new())
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                saved.altered.is_empty() || name.ends_with(".wav") || name.ends_with(".aiff"),
                "{name}: {:?}",
                saved.altered
            );
            assert_eq!(saved.tags.get(keys::TITLE), Some("Tïtle ✓"), "{name}");
            assert_eq!(saved.tags.get(keys::ALBUM), Some("Albüm"), "{name}");
            assert_eq!(saved.stamp, DiskStamp::of(&path).ok(), "{name}");
            assert_eq!(saved.tags, read(&path), "{name}: the read-back is the file");
            written.push(name);
        }
        assert_eq!(written.len(), 8);
    }

    #[test]
    fn a_file_changed_since_it_was_read_is_left_alone() {
        let scratch = Scratch::new();
        let path = scratch.fixture("tagged.flac");
        let loaded = read_file(path.clone());
        let base = loaded.read.unwrap().1;
        // Another program appends to the file.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(&[0; 16]);
        std::fs::write(&path, &bytes).unwrap();
        let tags = edited(&base);
        let result = write_file(&path, &tags, &spec(), loaded.stamp, &CancelToken::new());
        assert_eq!(result.unwrap_err(), SaveError::ChangedOnDisk);
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing was written");
        // On purpose, without the stamp, it is written.
        let saved = write_file(&path, &tags, &spec(), None, &CancelToken::new()).unwrap();
        assert_eq!(saved.tags.get(keys::TITLE), Some("Tïtle ✓"));
    }

    #[test]
    fn a_cancelled_job_writes_nothing() {
        let scratch = Scratch::new();
        let path = scratch.fixture("tagged.flac");
        let before = std::fs::read(&path).unwrap();
        let cancel = CancelToken::new();
        cancel.cancel();
        let tags = edited(&read(&path));
        let result = write_file(&path, &tags, &spec(), None, &cancel);
        assert_eq!(result.unwrap_err(), SaveError::Cancelled);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn without_verification_the_written_tags_are_taken_as_they_are() {
        let scratch = Scratch::new();
        let path = scratch.fixture("tagged.flac");
        let tags = edited(&read(&path));
        let spec = SaveSpec {
            verify: false,
            ..spec()
        };
        let saved = write_file(&path, &tags, &spec, None, &CancelToken::new()).unwrap();
        assert_eq!(saved.tags, tags);
        assert!(saved.altered.is_empty());
        assert_eq!(read(&path).get(keys::TITLE), Some("Tïtle ✓"));
    }

    #[test]
    fn timestamps_are_kept_only_when_asked() {
        let scratch = Scratch::new();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400 * 30);
        for (preserve, expect_old) in [(true, true), (false, false)] {
            let path = scratch.fixture("tagged.flac");
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(old)
                .unwrap();
            let tags = edited(&read(&path));
            let spec = SaveSpec {
                preserve_timestamps: preserve,
                ..spec()
            };
            let saved = write_file(&path, &tags, &spec, None, &CancelToken::new()).unwrap();
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            assert_eq!(modified == old, expect_old, "preserve = {preserve}");
            assert_eq!(saved.stamp.unwrap().modified, Some(modified));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_stays_a_link_and_its_target_is_rewritten() {
        let scratch = Scratch::new();
        let target = scratch.fixture("tagged.flac");
        let link = scratch.0.join("link.flac");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let tags = edited(&read(&link));
        write_file(&link, &tags, &spec(), None, &CancelToken::new()).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&target).get(keys::TITLE), Some("Tïtle ✓"));
    }

    #[cfg(unix)]
    #[test]
    fn permissions_survive_a_rewrite() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new();
        let path = scratch.fixture("tagged.flac");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let tags = edited(&read(&path));
        write_file(&path, &tags, &spec(), None, &CancelToken::new()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    #[test]
    fn a_missing_file_is_a_failure_with_its_reason() {
        let path = std::env::temp_dir().join("aulos-tagger-missing/none.flac");
        let result = write_file(&path, &Metadata::new(), &spec(), None, &CancelToken::new());
        assert!(matches!(result, Err(SaveError::Failed(_))));
    }
}
