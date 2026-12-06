//! Native file and folder pickers on `rfd` (the XDG desktop portal on Linux, the common dialogs
//! on Windows, `NSOpenPanel` on macOS). All are async and never block the UI thread; a
//! cancelled dialog is `None` / an empty list.
//!
//! Android uses the Storage Access Framework (see `crate::android::storage`): folders and files
//! come back as paths (a file with none is copied to the cache), and a file to write is staged and
//! must be finished with [`commit_save`] once written.
//!
//! A browser cannot hand out filesystem paths, so there every picker reports a cancelled dialog,
//! except [`pick_music_folder`]: a music folder is granted through the browser and named by a
//! virtual path (see `aulos_core::web_fs`).
//!
//! A picker that cannot open its dialog says why in the `Err`; a cancelled one is `Ok` with
//! nothing in it.
//!
//! Pages call the `AulosApp::pick_*` methods, which hand the result back on the UI thread:
//! ```ignore
//! app.pick_folder(fl!("settings-pick-folder-title"), cx, |app, folder, cx| { ... });
//! ```

use std::path::{Path, PathBuf};

use gpui::Context;

use crate::app::AulosApp;

/// A named set of file extensions (no leading dot) the dialog offers.
#[derive(Clone)]
// The browser picker takes no filters; Android's only the extensions.
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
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
    pub async fn pick_files(title: &str, filter: Option<&Filter>) -> Result<Vec<PathBuf>, String> {
        Ok(dialog(title, filter)
            .pick_files()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|file| file.path().to_path_buf())
            .collect())
    }

    /// A single file; `None` when cancelled.
    pub async fn pick_file(
        title: &str,
        filter: Option<&Filter>,
    ) -> Result<Option<PathBuf>, String> {
        Ok(dialog(title, filter)
            .pick_file()
            .await
            .map(|file| file.path().to_path_buf()))
    }

    /// A folder; `None` when cancelled.
    pub async fn pick_folder(title: &str) -> Result<Option<PathBuf>, String> {
        Ok(dialog(title, None)
            .pick_folder()
            .await
            .map(|file| file.path().to_path_buf()))
    }

    /// A file to write, pre-named `file_name`; `None` when cancelled.
    pub async fn save_file(
        title: &str,
        file_name: &str,
        filter: Option<&Filter>,
    ) -> Result<Option<PathBuf>, String> {
        Ok(dialog(title, filter)
            .set_file_name(file_name)
            .save_file()
            .await
            .map(|file| file.path().to_path_buf()))
    }

    /// Nothing to finish: the dialog's path is the file itself.
    pub async fn commit_save(_path: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Whether a file chosen by [`save_file`] is written to a staging path first.
    pub const SAVES_ARE_STAGED: bool = false;
}

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub use native::*;

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use crate::android::storage;

    /// One or more files; empty when cancelled.
    pub async fn pick_files(_title: &str, filter: Option<&Filter>) -> Result<Vec<PathBuf>, String> {
        Ok(storage::pick_files(filter, true).await?.unwrap_or_default())
    }

    /// A single file; `None` when cancelled.
    pub async fn pick_file(
        _title: &str,
        filter: Option<&Filter>,
    ) -> Result<Option<PathBuf>, String> {
        Ok(storage::pick_files(filter, false)
            .await?
            .and_then(|files| files.into_iter().next()))
    }

    /// A folder; `None` when cancelled.
    pub async fn pick_folder(_title: &str) -> Result<Option<PathBuf>, String> {
        storage::pick_folder().await
    }

    /// A file to write, named `file_name`; `None` when cancelled. The path is a staging one:
    /// write the file there, then [`commit_save`] it.
    pub async fn save_file(
        _title: &str,
        file_name: &str,
        _filter: Option<&Filter>,
    ) -> Result<Option<PathBuf>, String> {
        storage::save_file(file_name).await
    }

    /// Copies the file written at `path` (what [`save_file`] returned) into the document the
    /// user chose.
    pub async fn commit_save(path: &Path) -> Result<(), String> {
        let path = path.to_path_buf();
        aulos_core::task::spawn_blocking(move || storage::commit_save(&path))
            .await
            .map_err(|error| error.to_string())?
    }

    /// Whether a file chosen by [`save_file`] is written to a staging path first.
    pub const SAVES_ARE_STAGED: bool = true;
}

#[cfg(target_os = "android")]
pub use android::*;

// A browser hands out no paths: its pickers always report a cancelled dialog (its music folders
// go through [`pick_music_folder`]).

/// One or more files; always empty in the browser.
#[cfg(target_arch = "wasm32")]
pub async fn pick_files(_title: &str, _filter: Option<&Filter>) -> Result<Vec<PathBuf>, String> {
    Ok(Vec::new())
}

/// A single file; always `None` in the browser.
#[cfg(target_arch = "wasm32")]
pub async fn pick_file(_title: &str, _filter: Option<&Filter>) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

/// A folder; always `None` in the browser.
#[cfg(target_arch = "wasm32")]
pub async fn pick_folder(_title: &str) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

/// A file to write; always `None` in the browser.
#[cfg(target_arch = "wasm32")]
pub async fn save_file(
    _title: &str,
    _file_name: &str,
    _filter: Option<&Filter>,
) -> Result<Option<PathBuf>, String> {
    Ok(None)
}

/// Nothing to finish: there is no save dialog.
#[cfg(target_arch = "wasm32")]
pub async fn commit_save(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Whether a file chosen by [`save_file`] is written to a staging path first.
#[cfg(target_arch = "wasm32")]
pub const SAVES_ARE_STAGED: bool = false;

/// A music folder to add to the library: `Ok(None)` when cancelled, a message when the browser
/// refused to share the folder.
#[cfg(not(target_arch = "wasm32"))]
pub async fn pick_music_folder(title: &str) -> Result<Option<PathBuf>, String> {
    pick_folder(title).await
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
        _ => Err(aulos_core::fl!("settings-folder-access-denied")),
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
        cx.spawn(
            async move |this, cx| match pick_files(&title, filter.as_ref()).await {
                Ok(files) if files.is_empty() => {}
                Ok(files) => {
                    this.update(cx, |app, cx| done(app, files, cx)).ok();
                }
                Err(reason) => {
                    this.update(cx, |app, cx| app.toast_error(reason, cx)).ok();
                }
            },
        )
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
        cx.spawn(
            async move |this, cx| match pick_file(&title, filter.as_ref()).await {
                Ok(Some(file)) => {
                    this.update(cx, |app, cx| done(app, file, cx)).ok();
                }
                Ok(None) => {}
                Err(reason) => {
                    this.update(cx, |app, cx| app.toast_error(reason, cx)).ok();
                }
            },
        )
        .detach();
    }

    /// Opens a folder picker; `done` gets the folder (not called when cancelled).
    pub fn pick_folder(
        &self,
        title: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this, cx| match pick_folder(&title).await {
            Ok(Some(folder)) => {
                this.update(cx, |app, cx| done(app, folder, cx)).ok();
            }
            Ok(None) => {}
            Err(reason) => {
                this.update(cx, |app, cx| app.toast_error(reason, cx)).ok();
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
            match save_file(&title, &file_name, filter.as_ref()).await {
                Ok(Some(path)) => {
                    this.update(cx, |app, cx| done(app, path, cx)).ok();
                }
                Ok(None) => {}
                Err(reason) => {
                    this.update(cx, |app, cx| app.toast_error(reason, cx)).ok();
                }
            }
        })
        .detach();
    }
}
