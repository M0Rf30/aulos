// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The file operations the converter needs, by path.
//!
//! Native builds use the real file system. A browser page has none, so there
//! the same calls work on in-memory files: the sources the user picked are
//! put here before a job runs (see `super::web`), the pipeline reads and
//! writes them exactly as on disk, and the finished outputs are taken out
//! again and handed to the browser. Folders are implicit in memory: a file's
//! path names them.

#[cfg(not(target_arch = "wasm32"))]
pub use std::fs::{File, create_dir_all, read, remove_file, rename};

#[cfg(target_arch = "wasm32")]
pub use memory::*;

#[cfg(not(target_arch = "wasm32"))]
use std::{io, path::Path};

/// Opens `path` for reading.
#[cfg(not(target_arch = "wasm32"))]
pub fn open(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// Creates (or truncates) `path` for writing.
#[cfg(not(target_arch = "wasm32"))]
pub fn create(path: &Path) -> io::Result<File> {
    File::create(path)
}

/// Whether `a` and `b` are the same existing file, however each is spelled
/// (links, or another case on a file system that ignores it).
#[cfg(unix)]
pub fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Whether `a` and `b` are the same existing file, however each is spelled
/// (links, or another case on a file system that ignores it).
#[cfg(not(any(unix, target_arch = "wasm32")))]
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Size of `path` in bytes.
#[cfg(not(target_arch = "wasm32"))]
pub fn len(path: &Path) -> io::Result<u64> {
    std::fs::metadata(path).map(|m| m.len())
}

/// Whether `path` exists.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn exists(path: &Path) -> bool {
    path.exists()
}

/// The files directly in `dir` (empty when it cannot be read).
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn list_files(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    })
    .map(|entries| {
        entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
            .map(|e| e.path())
            .collect()
    })
    .unwrap_or_default()
}

/// Moves the finished `from` to `to`, failing with
/// [`io::ErrorKind::AlreadyExists`] instead of replacing a file that is
/// already there. Atomic where the file system has hard links; elsewhere
/// (FAT, some network shares) a check followed by a rename, which only a
/// writer that is not this converter could race.
#[cfg(not(target_arch = "wasm32"))]
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if to.exists() => Err(io::ErrorKind::AlreadyExists.into()),
        Err(_) => std::fs::rename(from, to),
    }
}

/// Removes `dir` if it is empty; anything else is left alone.
#[cfg(not(target_arch = "wasm32"))]
pub fn remove_dir_if_empty(dir: &Path) -> bool {
    std::fs::remove_dir(dir).is_ok()
}

#[cfg(target_arch = "wasm32")]
mod memory {
    use std::collections::HashMap;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, LazyLock};

    use parking_lot::Mutex;
    use symphonia::core::io::MediaSource;

    use crate::library::sparse::PositionalRead;

    type Data = Arc<Mutex<Vec<u8>>>;

    static FILES: LazyLock<Mutex<HashMap<PathBuf, Data>>> = LazyLock::new(Default::default);

    fn not_found(path: &Path) -> io::Error {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} not found", path.display()),
        )
    }

    /// An open in-memory file: shared contents and this handle's position.
    pub struct File {
        data: Data,
        pos: u64,
    }

    impl File {
        fn new(data: Data) -> Self {
            Self { data, pos: 0 }
        }
    }

    impl Read for File {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let data = self.data.lock();
            let start = usize::try_from(self.pos)
                .unwrap_or(usize::MAX)
                .min(data.len());
            let n = buf.len().min(data.len() - start);
            buf[..n].copy_from_slice(&data[start..start + n]);
            self.pos += n as u64;
            Ok(n)
        }
    }

    impl Write for File {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut data = self.data.lock();
            let start = usize::try_from(self.pos)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            let end = start + buf.len();
            if data.len() < end {
                data.resize(end, 0);
            }
            data[start..end].copy_from_slice(buf);
            self.pos = end as u64;
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for File {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            let len = self.data.lock().len() as u64;
            let target = match pos {
                SeekFrom::Start(n) => Some(n),
                SeekFrom::End(d) => len.checked_add_signed(d),
                SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            };
            self.pos = target.ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek before the start")
            })?;
            Ok(self.pos)
        }
    }

    impl MediaSource for File {
        fn is_seekable(&self) -> bool {
            true
        }

        fn byte_len(&self) -> Option<u64> {
            Some(self.data.lock().len() as u64)
        }
    }

    impl PositionalRead for File {
        fn read_up_to(&self, offset: u64, len: usize) -> Vec<u8> {
            let data = self.data.lock();
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(data.len());
            data[start..(start.saturating_add(len)).min(data.len())].to_vec()
        }
    }

    /// Opens `path` for reading.
    pub fn open(path: &Path) -> io::Result<File> {
        FILES
            .lock()
            .get(path)
            .map(|data| File::new(Arc::clone(data)))
            .ok_or_else(|| not_found(path))
    }

    /// Creates (or truncates) `path` for writing.
    pub fn create(path: &Path) -> io::Result<File> {
        let data = Data::default();
        FILES.lock().insert(path.to_path_buf(), Arc::clone(&data));
        Ok(File::new(data))
    }

    /// Size of `path` in bytes.
    pub fn len(path: &Path) -> io::Result<u64> {
        FILES
            .lock()
            .get(path)
            .map(|data| data.lock().len() as u64)
            .ok_or_else(|| not_found(path))
    }

    /// Folders are implicit in memory: nothing to create.
    #[allow(clippy::unnecessary_wraps)]
    pub fn create_dir_all(_path: &Path) -> io::Result<()> {
        Ok(())
    }

    /// The whole of `path`.
    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        open(path)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub fn remove_file(path: &Path) -> io::Result<()> {
        FILES
            .lock()
            .remove(path)
            .map(drop)
            .ok_or_else(|| not_found(path))
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        let mut files = FILES.lock();
        let data = files.remove(from).ok_or_else(|| not_found(from))?;
        files.insert(to.to_path_buf(), data);
        Ok(())
    }

    /// [`rename`] that fails with [`io::ErrorKind::AlreadyExists`] rather
    /// than replace a file.
    pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
        let mut files = FILES.lock();
        if files.contains_key(to) {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let data = files.remove(from).ok_or_else(|| not_found(from))?;
        files.insert(to.to_path_buf(), data);
        Ok(())
    }

    #[must_use]
    /// Whether `a` and `b` name the same existing file.
    pub fn same_file(a: &Path, b: &Path) -> bool {
        a == b && exists(a)
    }

    pub fn exists(path: &Path) -> bool {
        FILES.lock().contains_key(path)
    }

    /// The files directly in `dir`.
    #[must_use]
    pub fn list_files(dir: &Path) -> Vec<PathBuf> {
        FILES
            .lock()
            .keys()
            .filter(|path| path.parent() == Some(dir))
            .cloned()
            .collect()
    }

    /// Folders are implicit in memory: nothing to remove.
    #[allow(clippy::must_use_candidate)]
    pub fn remove_dir_if_empty(_dir: &Path) -> bool {
        true
    }

    /// Puts `bytes` at `path`, replacing what was there.
    pub fn insert(path: PathBuf, bytes: Vec<u8>) {
        FILES.lock().insert(path, Arc::new(Mutex::new(bytes)));
    }

    /// Removes and returns every file below `dir`.
    pub fn take_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = FILES.lock();
        let paths: Vec<PathBuf> = files
            .keys()
            .filter(|path| path.starts_with(dir))
            .cloned()
            .collect();
        paths
            .into_iter()
            .filter_map(|path| {
                let data = files.remove(&path)?;
                let bytes = std::mem::take(&mut *data.lock());
                Some((path, bytes))
            })
            .collect()
    }

    /// Keeps only the files for which `keep` is true.
    pub fn retain(mut keep: impl FnMut(&Path) -> bool) {
        FILES.lock().retain(|path, _| keep(path));
    }
}
