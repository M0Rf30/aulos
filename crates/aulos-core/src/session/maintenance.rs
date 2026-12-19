// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Library housekeeping the settings page offers: tracks whose file is
//! missing, a backup of the database, and export/import of favourites,
//! ratings, plays and playlists.
//!
//! Every operation opens a connection of its own off the UI thread (like the
//! watcher's incremental scan). Reading and forgetting the missing tracks go
//! through the session ([`MaintenanceEvent`]); the file operations are plain
//! futures, like `export_playlist`, so a UI can finish a staged save (Android)
//! once they are done.

use super::Session;
use super::events::{SessionEvent, SessionNotice, SessionUpdate};
#[cfg(not(target_arch = "wasm32"))]
use crate::library::{ExportSummary, UserDataSummary};
use crate::library::{LibraryDb, MissingTrack};
use crate::task::Effect;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// How many missing tracks are listed; the rest are only counted.
pub const MISSING_SAMPLE: usize = 8;

/// The library's tracks whose file cannot be found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MissingFiles {
    pub count: usize,
    /// The first [`MISSING_SAMPLE`], by path.
    pub sample: Vec<MissingTrack>,
}

/// What the settings page shows of the housekeeping.
#[derive(Debug, Default)]
pub struct MaintenanceState {
    /// `None` until first read.
    pub missing: Option<MissingFiles>,
    /// Missing tracks are being forgotten; the button waits for it.
    pub busy: bool,
}

/// How an operation ended.
#[derive(Debug, Clone)]
pub enum MaintenanceEvent {
    Missing(Result<MissingFiles, String>),
    Purged(Result<usize, String>),
}

/// What to tell the user.
#[derive(Debug, Clone)]
pub enum MaintenanceNotice {
    /// Missing tracks were forgotten.
    Purged(usize),
    Failed(String),
}

fn open() -> Result<LibraryDb, String> {
    LibraryDb::open(&crate::paths::library_db_path())
}

/// Writes a copy of the library database to `dest`.
#[cfg(not(target_arch = "wasm32"))]
pub async fn back_up_library(dest: PathBuf) -> Result<(), String> {
    crate::task::spawn_blocking(move || open()?.backup_to(&dest))
        .await
        .map_err(|e| e.to_string())?
}

/// Writes the favourites, ratings, plays and playlists to `dest`, as a file
/// that can be imported into any library.
#[cfg(not(target_arch = "wasm32"))]
pub async fn export_user_data(dest: PathBuf) -> Result<ExportSummary, String> {
    crate::task::spawn_blocking(move || open()?.export_user_data_to(&dest))
        .await
        .map_err(|e| e.to_string())?
}

/// Merges an export, or a database backup, into the library. The library on
/// screen must be reloaded afterwards ([`Session::reload_library`]).
#[cfg(not(target_arch = "wasm32"))]
pub async fn import_user_data(source: PathBuf) -> Result<UserDataSummary, String> {
    crate::task::spawn_blocking(move || open()?.import_user_data_from(&source))
        .await
        .map_err(|e| e.to_string())?
}

impl Session {
    /// Reads the missing tracks again.
    pub fn refresh_missing_files(&mut self) -> Effect<SessionEvent> {
        Effect::blocking(
            || {
                let db = open()?;
                Ok(MissingFiles {
                    count: db.missing_count(),
                    sample: db.missing_tracks(MISSING_SAMPLE)?,
                })
            },
            |result| MaintenanceEvent::Missing(result).into(),
        )
    }

    /// Forgets every missing track for good, with its favourite, rating,
    /// plays and playlist entries.
    pub fn purge_missing_files(&mut self) -> Effect<SessionEvent> {
        if std::mem::replace(&mut self.maintenance.busy, true) {
            return Effect::none();
        }
        Effect::blocking(
            || open()?.purge_missing(None),
            |result| MaintenanceEvent::Purged(result).into(),
        )
    }

    pub(super) fn apply_maintenance_event(&mut self, event: MaintenanceEvent) -> SessionUpdate {
        let notice = match event {
            MaintenanceEvent::Missing(Ok(missing)) => {
                self.maintenance.missing = Some(missing);
                None
            }
            MaintenanceEvent::Missing(Err(reason)) => {
                tracing::warn!("Missing files not read: {reason}");
                None
            }
            MaintenanceEvent::Purged(result) => {
                self.maintenance.busy = false;
                Some(match result {
                    Ok(removed) => {
                        self.maintenance.missing = Some(MissingFiles::default());
                        MaintenanceNotice::Purged(removed)
                    }
                    Err(reason) => MaintenanceNotice::Failed(reason),
                })
            }
        };
        let mut update = SessionUpdate::none();
        update
            .notices
            .extend(notice.map(SessionNotice::Maintenance));
        update
    }
}
