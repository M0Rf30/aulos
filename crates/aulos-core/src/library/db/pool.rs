// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reuse of SQLite connections.
//!
//! Home loads, favourites, smart playlists, play recording and the scanner
//! each call [`super::LibraryDb::open`]; opening a connection means a file
//! open, a dozen PRAGMAs and the registration of the SQL functions. A
//! connection that is dropped in a clean state (no transaction open) goes
//! back to a small per-file pool instead of being closed, and the next open
//! of that file takes it from there.
//!
//! The browser keeps its database in memory and has a single thread: nothing
//! is pooled there, nor for in-memory databases.

use rusqlite::Connection;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

/// Idle connections kept per database file.
#[cfg(not(target_arch = "wasm32"))]
const MAX_IDLE: usize = 4;

#[cfg(not(target_arch = "wasm32"))]
fn idle() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, Vec<Connection>>> {
    static IDLE: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, Vec<Connection>>>,
    > = std::sync::LazyLock::new(Default::default);
    &IDLE
}

/// A connection that returns to the pool when dropped.
pub struct PooledConnection {
    conn: Option<Connection>,
    /// The database file to return to; `None` when not poolable.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    home: Option<PathBuf>,
}

impl PooledConnection {
    /// A connection that is closed on drop.
    pub(super) fn detached(conn: Connection) -> Self {
        Self {
            conn: Some(conn),
            home: None,
        }
    }

    /// A fresh connection to the file `home`, pooled on drop.
    pub(super) fn pooled(conn: Connection, home: &Path) -> Self {
        let poolable = cfg!(not(target_arch = "wasm32")) && !home.as_os_str().is_empty();
        Self {
            conn: Some(conn),
            home: poolable.then(|| home.to_path_buf()),
        }
    }

    /// An idle connection to `home`, if the pool has one.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn checkout(home: &Path) -> Option<Self> {
        let conn = idle()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(home)?
            .pop()?;
        Some(Self {
            conn: Some(conn),
            home: Some(home.to_path_buf()),
        })
    }

    /// See the native version.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn checkout(_home: &Path) -> Option<Self> {
        None
    }
}

/// Closes the idle connections of `home`: the file was replaced or removed,
/// so they would keep talking to the old one.
pub(super) fn forget(home: &Path) {
    #[cfg(not(target_arch = "wasm32"))]
    idle()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(home);
    #[cfg(target_arch = "wasm32")]
    let _ = home;
}

impl Deref for PooledConnection {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("connection present until drop")
    }
}

impl DerefMut for PooledConnection {
    fn deref_mut(&mut self) -> &mut Connection {
        self.conn.as_mut().expect("connection present until drop")
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(conn), Some(home)) = (self.conn.take(), self.home.take()) {
            // A connection left inside a transaction (a failed batch) must
            // not be handed to the next user.
            if !conn.is_autocommit() {
                return;
            }
            let mut idle = idle().lock().unwrap_or_else(|e| e.into_inner());
            let slot = idle.entry(home).or_default();
            if slot.len() < MAX_IDLE {
                slot.push(conn);
            }
        }
    }
}
