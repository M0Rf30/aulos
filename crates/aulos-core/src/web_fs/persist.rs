// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Keeps the library database across page loads.
//!
//! In the browser SQLite runs on its in-memory file system. This module
//! saves a snapshot of that database file into IndexedDB once it has been
//! quiet for a few seconds (a scan changes it every moment, so it is also
//! saved at least once in [`MAX_DELAY`] while it keeps changing), and when
//! the page is hidden or closed, and puts the snapshot back before the first
//! connection opens at the next visit. A save copies the whole file, so
//! saving less often is what keeps a long scan smooth.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use sqlite_wasm_rs::vfs::VfsFilesManager;
use sqlite_wasm_rs::vfs::memvfs::MemVfsUtil;
use sqlite_wasm_rs::vfs::transfer::DbTransfer;
use wasm_bindgen::prelude::*;

use super::idb;

const KEY: &str = "library.db";

/// How often the page checks whether a save is due.
const TICK: Duration = Duration::from_secs(1);

/// How long the database must stay unchanged before the snapshot is saved.
const QUIET: Duration = Duration::from_secs(4);

/// The longest a change waits for its save while the database keeps changing.
const MAX_DELAY: Duration = Duration::from_secs(30);

static DIRTY: AtomicBool = AtomicBool::new(false);
/// `Date.now()` of the first change since the last save, and of the latest.
static FIRST_CHANGE_MS: AtomicU64 = AtomicU64::new(0);
static LAST_CHANGE_MS: AtomicU64 = AtomicU64::new(0);
static SAVING: AtomicBool = AtomicBool::new(false);

fn db_name() -> String {
    crate::paths::library_db_path()
        .to_string_lossy()
        .into_owned()
}

/// The in-memory file system SQLite registers as its default VFS.
fn memvfs() -> MemVfsUtil {
    // SAFETY: the browser build is single-threaded, so SQLite's registration
    // and every use of the VFS stay on this thread. Initialising SQLite is
    // what installs the VFS, and it is idempotent.
    unsafe {
        sqlite_wasm_rs::sqlite3_initialize();
        MemVfsUtil::get().expect("SQLite's initialisation installs the memory VFS")
    }
}

fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// The database changed: save it soon.
pub fn mark_dirty() {
    let now = now_ms();
    if !DIRTY.swap(true, Ordering::Relaxed) {
        FIRST_CHANGE_MS.store(now, Ordering::Relaxed);
    }
    LAST_CHANGE_MS.store(now, Ordering::Relaxed);
}

/// Whether the snapshot is due: changed, and either quiet for [`QUIET`] or waiting for
/// [`MAX_DELAY`].
fn save_due() -> bool {
    if !DIRTY.load(Ordering::Relaxed) {
        return false;
    }
    let now = now_ms();
    let since =
        |then: &AtomicU64| Duration::from_millis(now.saturating_sub(then.load(Ordering::Relaxed)));
    since(&LAST_CHANGE_MS) >= QUIET || since(&FIRST_CHANGE_MS) >= MAX_DELAY
}

/// Puts the saved snapshot (if any) into the in-memory file system. Runs
/// before the first connection is opened.
pub(super) async fn restore() {
    let name = db_name();
    let vfs = memvfs();
    if vfs.contains(&name) == Ok(true) {
        return;
    }
    let bytes = match idb::get(KEY).await {
        Ok(Some(bytes)) => js_sys::Uint8Array::new(&bytes).to_vec(),
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("The saved library could not be read: {error}");
            return;
        }
    };
    match vfs.import_db(&name, &bytes) {
        Ok(()) => tracing::info!("Restored the library ({} KiB)", bytes.len() / 1024),
        Err(error) => tracing::warn!("The saved library is unusable: {error}"),
    }
}

/// Saves the snapshot now when the database changed since the last save.
pub async fn flush() {
    if SAVING.swap(true, Ordering::Relaxed) {
        return;
    }
    // One snapshot: a change made while it is written sets DIRTY again and waits its turn.
    // Saving that one at once would copy the whole file back to back for as long as a scan
    // runs; a page that is closing meanwhile has `flush_now`.
    if DIRTY.swap(false, Ordering::Relaxed) {
        let saved = match memvfs().export_db(&db_name()) {
            Ok(bytes) => idb::put_bytes(KEY, &bytes).await,
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = saved {
            tracing::warn!("The library could not be saved: {error}");
            mark_dirty();
        }
    }
    SAVING.store(false, Ordering::Relaxed);
}

/// Saves the snapshot now, synchronously, when the database changed since the last save. For the
/// page being hidden, reloaded or closed: [`flush`] needs later turns of the event loop, which a
/// page going away does not get, so a change made inside [`QUIET`] before a reload was lost.
/// A save [`flush`] still has in flight wrote an older snapshot in an earlier transaction, which
/// IndexedDB commits first, so this one wins.
fn flush_now() {
    if !DIRTY.swap(false, Ordering::Relaxed) {
        return;
    }
    let bytes = match memvfs().export_db(&db_name()) {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::warn!("The library could not be saved: {error}");
            mark_dirty();
            return;
        }
    };
    match idb::put_bytes_now(KEY, &bytes) {
        Some(Ok(())) => {}
        Some(Err(error)) => {
            tracing::warn!("The library could not be saved: {error}");
            mark_dirty();
        }
        // No IndexedDB connection yet: the asynchronous save is the only way left.
        None => {
            mark_dirty();
            wasm_bindgen_futures::spawn_local(flush());
        }
    }
}

/// Starts the saves when due and the saves on page hide.
pub(super) fn start() {
    wasm_bindgen_futures::spawn_local(async {
        loop {
            crate::task::sleep(TICK).await;
            if save_due() {
                flush().await;
            }
        }
    });

    let Some(window) = web_sys::window() else {
        return;
    };
    let on_hide = Closure::<dyn FnMut()>::new(|| {
        let hidden = web_sys::window()
            .and_then(|w| w.document())
            .is_none_or(|d| d.visibility_state() == web_sys::VisibilityState::Hidden);
        if hidden {
            flush_now();
        }
    });
    let on_page_hide = Closure::<dyn FnMut()>::new(flush_now);
    if let Some(document) = window.document() {
        let _ = document
            .add_event_listener_with_callback("visibilitychange", on_hide.as_ref().unchecked_ref());
    }
    let _ =
        window.add_event_listener_with_callback("pagehide", on_page_hide.as_ref().unchecked_ref());
    on_hide.forget();
    on_page_hide.forget();
}
