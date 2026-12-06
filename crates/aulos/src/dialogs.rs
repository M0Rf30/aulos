//! Native file and folder pickers on `rfd` (the XDG desktop portal on Linux, the common dialogs
//! on Windows, `NSOpenPanel` on macOS). All are async and never block the UI thread; a
//! cancelled dialog is `None` / an empty list.
//!
//! A browser cannot hand out filesystem paths, so there every picker reports a cancelled dialog,
//! except [`pick_music_folder`]: a music folder is granted through the browser and named by a
//! virtual path (see `aulos_core::web_fs`).
//!
//! Pages call the `AulosApp::pick_*` methods, which hand the result back on the UI thread:
//! ```ignore
//! app.pick_folder(fl!("settings-pick-folder-title"), cx, |app, folder, cx| { ... });
//! ```

use std::path::PathBuf;

use gpui::Context;

use crate::app::AulosApp;

/// A named set of file extensions (no leading dot) the dialog offers.
#[derive(Clone)]
pub struct Filter {
    pub name: String,
    pub extensions: Vec<String>,
}

impl Filter {
    pub fn new<S: Into<String>>(
        name: impl Into<String>,
        extensions: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            name: name.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
mod native {
    use super::*;

    fn dialog(title: &str, filter: Option<&Filter>) -> rfd::AsyncFileDialog {
        let dialog = rfd::AsyncFileDialog::new().set_title(title);
        match filter {
            Some(filter) => dialog.add_filter(&filter.name, &filter.extensions),
            None => dialog,
        }
    }

    /// One or more files; empty when cancelled.
    pub async fn pick_files(title: &str, filter: Option<&Filter>) -> Vec<PathBuf> {
        dialog(title, filter)
            .pick_files()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|file| file.path().to_path_buf())
            .collect()
    }

    /// A single file; `None` when cancelled.
    pub async fn pick_file(title: &str, filter: Option<&Filter>) -> Option<PathBuf> {
        dialog(title, filter)
            .pick_file()
            .await
            .map(|file| file.path().to_path_buf())
    }

    /// A folder; `None` when cancelled.
    pub async fn pick_folder(title: &str) -> Option<PathBuf> {
        dialog(title, None)
            .pick_folder()
            .await
            .map(|file| file.path().to_path_buf())
    }

    /// A file to write, pre-named `file_name`; `None` when cancelled.
    pub async fn save_file(
        title: &str,
        file_name: &str,
        filter: Option<&Filter>,
    ) -> Option<PathBuf> {
        dialog(title, filter)
            .set_file_name(file_name)
            .save_file()
            .await
            .map(|file| file.path().to_path_buf())
    }
}

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub use native::*;

// Android has no portal and no path-based picker, and a browser hands out no paths: their pickers
// always report a cancelled dialog (the Android library reads the shared Music folder, see
// `aulos_core::paths`; the browser's music folders go through [`pick_music_folder`]).

/// One or more files; always empty on Android and in the browser.
#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub async fn pick_files(_title: &str, _filter: Option<&Filter>) -> Vec<PathBuf> {
    Vec::new()
}

/// A single file; always `None` on Android and in the browser.
#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub async fn pick_file(_title: &str, _filter: Option<&Filter>) -> Option<PathBuf> {
    None
}

/// A folder; always `None` on Android and in the browser.
#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub async fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}

/// A file to write; always `None` on Android and in the browser.
#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub async fn save_file(
    _title: &str,
    _file_name: &str,
    _filter: Option<&Filter>,
) -> Option<PathBuf> {
    None
}

/// A music folder to add to the library: `Ok(None)` when cancelled, a message when the browser
/// refused to share the folder.
#[cfg(not(target_arch = "wasm32"))]
pub async fn pick_music_folder(title: &str) -> Result<Option<PathBuf>, String> {
    Ok(pick_folder(title).await)
}

/// A music folder to add to the library: `Ok(None)` when cancelled, a message when the browser
/// refused to share the folder. The folder is named by a virtual path (`/<folder name>`).
#[cfg(target_arch = "wasm32")]
pub async fn pick_music_folder(_title: &str) -> Result<Option<PathBuf>, String> {
    aulos_core::web_fs::pick_folder().await
}

/// Asks the browser to let the page read the music folder `path` again (it forgets permissions
/// between visits). Must run from a click.
#[cfg(target_arch = "wasm32")]
pub async fn allow_music_folder(path: PathBuf) -> Result<(), String> {
    use aulos_core::web_fs::{RootStatus, request_access};
    match request_access(path).await? {
        RootStatus::Ready => Ok(()),
        _ => Err("Folder access was not granted".to_owned()),
    }
}

/// Nothing to ask for: a desktop build reads every folder.
#[cfg(not(target_arch = "wasm32"))]
pub async fn allow_music_folder(_path: PathBuf) -> Result<(), String> {
    Ok(())
}

impl AulosApp {
    /// Opens a multi-file picker; `done` gets the chosen files (not called when cancelled).
    pub fn pick_files(
        &self,
        title: String,
        filter: Option<Filter>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let files = pick_files(&title, filter.as_ref()).await;
            if !files.is_empty() {
                this.update(cx, |app, cx| done(app, files, cx)).ok();
            }
        })
        .detach();
    }

    /// Opens a single-file picker; `done` gets the file (not called when cancelled).
    pub fn pick_file(
        &self,
        title: String,
        filter: Option<Filter>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            if let Some(file) = pick_file(&title, filter.as_ref()).await {
                this.update(cx, |app, cx| done(app, file, cx)).ok();
            }
        })
        .detach();
    }

    /// Opens a folder picker; `done` gets the folder (not called when cancelled).
    pub fn pick_folder(
        &self,
        title: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            if let Some(folder) = pick_folder(&title).await {
                this.update(cx, |app, cx| done(app, folder, cx)).ok();
            }
        })
        .detach();
    }

    /// Opens a save dialog pre-named `file_name`; `done` gets the target path.
    pub fn save_file(
        &self,
        title: String,
        file_name: String,
        filter: Option<Filter>,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            if let Some(path) = save_file(&title, &file_name, filter.as_ref()).await {
                this.update(cx, |app, cx| done(app, path, cx)).ok();
            }
        })
        .detach();
    }
}
