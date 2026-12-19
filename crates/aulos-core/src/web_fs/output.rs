// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Where the converter's finished files go in the browser.
//!
//! Where the browser has `showDirectoryPicker` (Chromium), the user can pick
//! a folder the page may write into; files land there under the folders the
//! name pattern made, never replacing a file already there. The choice lasts
//! for this page session. Without a chosen folder the files wait in a queue
//! until [`download_queued`]: one is offered as a download, several as one
//! zip (a download per file makes the browser ask for permission to download
//! multiple files, and loses the folders the name pattern made).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use js_sys::{Array, Object, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions,
    FileSystemGetFileOptions, FileSystemWritableFileStream, HtmlAnchorElement, Url,
};

use super::idb::{describe, error_name};
use super::roots::picker_function;

thread_local! {
    static FOLDER: RefCell<Option<FileSystemDirectoryHandle>> = const { RefCell::new(None) };
    /// Outputs waiting for [`download_queued`].
    static QUEUED: RefCell<Vec<(PathBuf, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

/// Whether this browser can write into a folder the user picks.
#[must_use]
pub fn can_pick_folder() -> bool {
    picker_function().is_some()
}

/// The name of the folder outputs are written into; `None` while they are
/// downloaded.
#[must_use]
pub fn folder_name() -> Option<String> {
    FOLDER.with(|folder| folder.borrow().as_ref().map(|handle| handle.name()))
}

/// Lets the user pick the folder to write outputs into and returns its name;
/// `None` when cancelled. Must run inside a user gesture.
///
/// # Errors
/// A message when the browser has no folder picker or refused the folder.
pub async fn pick_folder() -> Result<Option<String>, String> {
    let picker = picker_function().ok_or("this browser cannot pick a folder")?;
    let window = web_sys::window().ok_or("no window")?;
    let options = Object::new();
    Reflect::set(&options, &"mode".into(), &"readwrite".into()).map_err(|e| describe(&e))?;
    Reflect::set(&options, &"id".into(), &"aulos-converter".into()).map_err(|e| describe(&e))?;
    let promise: js_sys::Promise = picker
        .call1(&window, &options)
        .map_err(|e| describe(&e))?
        .dyn_into()
        .map_err(|_| "the folder picker did not answer".to_owned())?;
    let handle: FileSystemDirectoryHandle = match JsFuture::from(promise).await {
        Ok(handle) => handle
            .dyn_into()
            .map_err(|_| "the folder picker returned no folder".to_owned())?,
        Err(error) if error_name(&error) == "AbortError" => return Ok(None),
        Err(error) => return Err(describe(&error)),
    };
    let name = handle.name();
    FOLDER.with(|folder| *folder.borrow_mut() = Some(handle));
    Ok(Some(name))
}

/// Saves every `(relative path, contents)` of `files` (folders included) in the
/// chosen folder. Without one they are queued for [`download_queued`].
///
/// # Errors
/// The first message when the folder cannot be written; the files after the
/// failed one are still saved.
pub async fn save_all(files: Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
    let Some(root) = FOLDER.with(|folder| folder.borrow().clone()) else {
        QUEUED.with(|queued| queued.borrow_mut().extend(files));
        return Ok(());
    };
    let mut first_error = None;
    for (relative, bytes) in &files {
        let name = relative
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("output without a file name")?;
        if let Err(error) = write_into(root.clone(), relative, name, bytes).await {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Downloads what [`save_all`] queued: a single file under its file name,
/// several as one zip that keeps their folders. Nothing happens when the
/// queue is empty.
///
/// # Errors
/// A message when the zip cannot be made or the download not started.
pub fn download_queued() -> Result<(), String> {
    let files = QUEUED.with(|queued| std::mem::take(&mut *queued.borrow_mut()));
    match files.as_slice() {
        [] => Ok(()),
        [(relative, bytes)] => {
            let name = relative
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("output without a file name")?;
            download(name, bytes)
        }
        many => {
            let entries: Vec<(&Path, &[u8])> = many
                .iter()
                .map(|(relative, bytes)| (relative.as_path(), bytes.as_slice()))
                .collect();
            let zip = crate::zip_store::store(&entries)?;
            download(&format!("{}.zip", archive_name(&entries)), &zip)
        }
    }
}

/// The archive's name: the one folder every file is in (an album's folder), else a generic name.
fn archive_name(entries: &[(&Path, &[u8])]) -> String {
    let top = |path: &Path| {
        let mut parts = path.iter();
        let first = parts.next()?;
        parts.next()?;
        first.to_str().map(str::to_owned)
    };
    let mut tops = entries.iter().map(|(path, _)| top(path));
    match tops.next().flatten() {
        Some(name) if tops.all(|other| other.as_deref() == Some(name.as_str())) => name,
        _ => "aulos-converted".to_owned(),
    }
}

async fn write_into(
    root: FileSystemDirectoryHandle,
    relative: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let what = relative.display().to_string();
    let fail = |error: JsValue| format!("{what}: {}", describe(&error));

    let create_dir = FileSystemGetDirectoryOptions::new();
    create_dir.set_create(true);
    let mut dir = root;
    for folder in relative.parent().into_iter().flat_map(Path::iter) {
        let folder = folder.to_str().ok_or("output folder name is not UTF-8")?;
        dir = JsFuture::from(dir.get_directory_handle_with_options(folder, &create_dir))
            .await
            .map_err(fail)?
            .unchecked_into();
    }

    let name = free_name(&dir, name).await?;
    let create_file = FileSystemGetFileOptions::new();
    create_file.set_create(true);
    let file: FileSystemFileHandle =
        JsFuture::from(dir.get_file_handle_with_options(&name, &create_file))
            .await
            .map_err(fail)?
            .unchecked_into();
    let stream: FileSystemWritableFileStream = JsFuture::from(file.create_writable())
        .await
        .map_err(fail)?
        .unchecked_into();
    JsFuture::from(stream.write_with_u8_array(bytes).map_err(fail)?)
        .await
        .map_err(fail)?;
    JsFuture::from(stream.close()).await.map_err(fail)?;
    Ok(())
}

/// `name`, or `stem (N).ext` with the first `N` that `dir` has no file of,
/// matching how desktop output never replaces an existing file.
async fn free_name(dir: &FileSystemDirectoryHandle, name: &str) -> Result<String, String> {
    const MAX_ATTEMPTS: u32 = 1000;

    let (stem, ext) = name
        .rsplit_once('.')
        .map_or((name, None), |(stem, ext)| (stem, Some(ext)));
    for n in 0..MAX_ATTEMPTS {
        let candidate = match (n, ext) {
            (0, _) => name.to_owned(),
            (n, Some(ext)) => format!("{stem} ({n}).{ext}"),
            (n, None) => format!("{stem} ({n})"),
        };
        match JsFuture::from(dir.get_file_handle(&candidate)).await {
            Ok(_) => {}
            Err(error) if error_name(&error) == "NotFoundError" => return Ok(candidate),
            Err(error) => return Err(format!("{candidate}: {}", describe(&error))),
        }
    }
    Err(format!("no free output name for {name}"))
}

/// Offers `bytes` as a download named `name`.
fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    let parts = Array::of1(&Uint8Array::from(bytes));
    let blob = Blob::new_with_u8_array_sequence(&parts).map_err(|e| describe(&e))?;
    let url = Url::create_object_url_with_blob(&blob).map_err(|e| describe(&e))?;
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("no document")?;
    let anchor: HtmlAnchorElement = document
        .create_element("a")
        .map_err(|e| describe(&e))?
        .unchecked_into();
    anchor.set_href(&url);
    anchor.set_download(name);
    anchor.click();
    // Revoked later: revoking right after the click can cancel the download.
    gloo_timers::callback::Timeout::new(60_000, move || {
        let _ = Url::revoke_object_url(&url);
    })
    .forget();
    Ok(())
}
