// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Play reports to the server (`scrobble`): "now playing" and finished
//! listens. A listen that cannot be delivered (offline, server down) is kept
//! on disk and sent with the next one, stamped with when it was heard.

use super::{SubsonicProvider, describe_error};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

/// Most undelivered listens kept; the oldest go first.
const MAX_PENDING: usize = 2000;
/// Listens sent per flush, so one delivery cannot hold up playback reporting.
const FLUSH_BATCH: usize = 25;

/// A finished listen waiting for delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Listen {
    provider_id: String,
    song_id: String,
    /// When the listen started, in milliseconds since the Unix epoch (the
    /// `time` the Subsonic API takes).
    time_ms: i64,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize)]
struct FileFormat {
    version: u32,
    listens: Vec<Listen>,
}

#[cfg(not(target_arch = "wasm32"))]
const FILE_VERSION: u32 = 1;

/// The undelivered listens of every Subsonic server, in one file.
#[derive(Debug, Default)]
pub(super) struct PendingListens {
    #[cfg(not(target_arch = "wasm32"))]
    path: Option<PathBuf>,
    listens: std::collections::VecDeque<Listen>,
}

impl PendingListens {
    /// A queue that is never written to disk.
    #[cfg(test)]
    pub(super) fn in_memory() -> Self {
        Self::default()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load(path: PathBuf) -> Self {
        let listens = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<FileFormat>(&bytes) {
                Ok(f) if f.version == FILE_VERSION => f.listens.into(),
                _ => Self::set_aside(&path),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(_) => Self::set_aside(&path),
        };
        Self {
            path: Some(path),
            listens,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn set_aside(path: &std::path::Path) -> std::collections::VecDeque<Listen> {
        match tagcore::fsutil::set_aside(path) {
            Ok(bad) => tracing::error!(
                "Unusable Subsonic scrobble queue {}; kept as {}",
                path.display(),
                bad.display()
            ),
            Err(e) => tracing::warn!(
                "Unusable Subsonic scrobble queue {}; could not move it aside: {e}",
                path.display()
            ),
        }
        Default::default()
    }

    fn save(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = &self.path {
            let result = serde_json::to_vec(&FileFormat {
                version: FILE_VERSION,
                listens: self.listens.iter().cloned().collect(),
            })
            .map_err(std::io::Error::other)
            .and_then(|data| tagcore::fsutil::atomic_write(path, &data, false));
            if let Err(e) = result {
                tracing::warn!("Subsonic scrobble queue not saved: {e}");
            }
        }
    }

    fn push(&mut self, listen: Listen) {
        if !self.listens.contains(&listen) {
            self.listens.push_back(listen);
        }
        while self.listens.len() > MAX_PENDING {
            self.listens.pop_front();
        }
        self.save();
    }

    /// The oldest listen of `provider_id`.
    fn oldest(&self, provider_id: &str) -> Option<Listen> {
        self.listens
            .iter()
            .find(|l| l.provider_id == provider_id)
            .cloned()
    }

    fn remove(&mut self, listen: &Listen) {
        self.listens.retain(|l| l != listen);
        self.save();
    }

    fn count(&self, provider_id: &str) -> usize {
        self.listens
            .iter()
            .filter(|l| l.provider_id == provider_id)
            .count()
    }
}

/// The queue shared by every Subsonic provider.
pub(super) fn shared() -> Arc<Mutex<PendingListens>> {
    static SHARED: LazyLock<Arc<Mutex<PendingListens>>> = LazyLock::new(|| {
        #[cfg(not(target_arch = "wasm32"))]
        let queue = PendingListens::load(crate::paths::data_dir().join("subsonic_scrobbles.json"));
        #[cfg(target_arch = "wasm32")]
        let queue = PendingListens::default();
        Arc::new(Mutex::new(queue))
    });
    Arc::clone(&SHARED)
}

/// Whether sending the same listen again later may work: the server could
/// not be reached or is failing, something else answered in its place (a
/// captive portal's page), or it turned the credentials down (they may be
/// fixed). Any other verdict (an unknown song, say) is final.
fn is_retryable(error: &opensubsonic::Error) -> bool {
    use opensubsonic::Error;
    match error {
        Error::Http(e) => e
            .status()
            .is_none_or(|s| s.is_server_error() || matches!(s.as_u16(), 401 | 403 | 408 | 429)),
        Error::Api(api) => (40..=44).contains(&api.code),
        Error::Parse(_) => true,
        _ => false,
    }
}

impl SubsonicProvider {
    /// Reports a finished listen of `song_id` (the Subsonic song id, not a
    /// stream URL) that started at `started_ms` (Unix milliseconds). A
    /// delivery that fails for a reason that may pass is queued, and the
    /// queue is sent after the next successful report; failures are logged.
    pub async fn scrobble(&self, song_id: &str, started_ms: i64) {
        match self
            .client
            .scrobble(song_id, Some(started_ms), Some(true))
            .await
        {
            Ok(_) => {
                tracing::debug!("Scrobbled song '{song_id}'");
                self.flush_pending_scrobbles().await;
            }
            Err(e) => {
                tracing::warn!(
                    "Subsonic scrobble failed for '{song_id}': {}",
                    describe_error(&self.config.url, "scrobble", &e)
                );
                if is_retryable(&e) {
                    self.pending.lock().push(Listen {
                        provider_id: self.config.id.clone(),
                        song_id: song_id.to_owned(),
                        time_ms: started_ms,
                    });
                }
            }
        }
    }

    /// Sends the queued listens of this server, oldest first, until one
    /// fails for a reason that may pass.
    pub async fn flush_pending_scrobbles(&self) {
        for _ in 0..FLUSH_BATCH {
            let Some(listen) = self.pending.lock().oldest(&self.config.id) else {
                return;
            };
            match self
                .client
                .scrobble(&listen.song_id, Some(listen.time_ms), Some(true))
                .await
            {
                Ok(_) => self.pending.lock().remove(&listen),
                Err(e) if is_retryable(&e) => return,
                Err(e) => {
                    tracing::warn!(
                        "Subsonic scrobble of '{}' refused, dropping it: {}",
                        listen.song_id,
                        describe_error(&self.config.url, "scrobble", &e)
                    );
                    self.pending.lock().remove(&listen);
                }
            }
        }
    }

    /// Listens of this server still waiting for delivery.
    #[must_use]
    pub fn pending_scrobbles(&self) -> usize {
        self.pending.lock().count(&self.config.id)
    }

    /// Sends a "now playing" notification; failures are only logged.
    pub async fn now_playing(&self, song_id: &str) {
        if let Err(e) = self.client.scrobble(song_id, None, Some(false)).await {
            tracing::debug!(
                "Subsonic now-playing failed for '{song_id}': {}",
                describe_error(&self.config.url, "now playing", &e)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listen(song: &str, at: i64) -> Listen {
        Listen {
            provider_id: "srv".into(),
            song_id: song.into(),
            time_ms: at,
        }
    }

    #[test]
    fn the_queue_keeps_order_drops_duplicates_and_caps_its_size() {
        let mut q = PendingListens::in_memory();
        q.push(listen("a", 1));
        q.push(listen("a", 1));
        q.push(listen("b", 2));
        assert_eq!(q.count("srv"), 2);
        assert_eq!(q.oldest("srv"), Some(listen("a", 1)));
        q.remove(&listen("a", 1));
        assert_eq!(q.oldest("srv"), Some(listen("b", 2)));
        assert_eq!(q.oldest("other"), None);

        for i in 0..(MAX_PENDING + 5) {
            q.push(listen("s", 10 + i as i64));
        }
        assert_eq!(q.count("srv"), MAX_PENDING);
        assert_eq!(q.oldest("srv"), Some(listen("s", 15)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_queue_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("aulos-sub-scrobble-{}", std::process::id()));
        let path = dir.join("q.json");
        let mut q = PendingListens::load(path.clone());
        q.push(listen("a", 1));
        let again = PendingListens::load(path);
        assert_eq!(again.oldest("srv"), Some(listen("a", 1)));
        std::fs::remove_dir_all(dir).ok();
    }
}
