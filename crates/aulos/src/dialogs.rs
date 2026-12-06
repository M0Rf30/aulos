//! Native file and folder pickers on `rfd` (the XDG desktop portal on Linux, the common dialogs
//! on Windows, `NSOpenPanel` on macOS). All are async and never block the UI thread; a
//! cancelled dialog is `None` / an empty list.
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

#[cfg(not(target_os = "android"))]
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

#[cfg(not(target_os = "android"))]
pub use native::*;

// Android has no portal and no path-based picker: its pickers always report a cancelled dialog,
// and the library reads the shared Music folder (`aulos_core::paths`).

/// One or more files; always empty on Android.
#[cfg(target_os = "android")]
pub async fn pick_files(_title: &str, _filter: Option<&Filter>) -> Vec<PathBuf> {
    Vec::new()
}

/// A single file; always `None` on Android.
#[cfg(target_os = "android")]
pub async fn pick_file(_title: &str, _filter: Option<&Filter>) -> Option<PathBuf> {
    None
}

/// A folder; always `None` on Android.
#[cfg(target_os = "android")]
pub async fn pick_folder(_title: &str) -> Option<PathBuf> {
    None
}

/// A file to write; always `None` on Android.
#[cfg(target_os = "android")]
pub async fn save_file(
    _title: &str,
    _file_name: &str,
    _filter: Option<&Filter>,
) -> Option<PathBuf> {
    None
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
