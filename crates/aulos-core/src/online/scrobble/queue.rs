// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Persistent offline scrobble queue.
//!
//! Every scrobble is queued per service and removed only after the service
//! accepted it, so nothing is lost across offline periods or restarts. Loves
//! wait here too, so a love given offline still reaches the service. The
//! queue is a small JSON file in the data dir (`scrobble_queue.json`).

use super::{ScrobbleTrack, Service};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// Hard cap on queued listens per service; the oldest are dropped beyond it.
pub const MAX_QUEUED: usize = 5000;
/// Last.fm rejects listens older than 14 days; don't keep them forever. The
/// other services take older ones, so only Last.fm's are dropped.
pub const MAX_AGE_SECS: i64 = 14 * 24 * 3600;

const FILE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedScrobble {
    pub service: Service,
    pub track: ScrobbleTrack,
}

/// A love or unlove waiting for delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedLove {
    pub service: Service,
    pub artist: String,
    pub title: String,
    pub loved: bool,
}

#[derive(Deserialize)]
struct FileFormat {
    version: u32,
    items: Vec<QueuedScrobble>,
    #[serde(default)]
    loves: Vec<QueuedLove>,
}

/// The queue as written: borrows the listens instead of cloning them all for
/// every save.
struct FileRef<'a>(&'a Queue);

impl Serialize for FileRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct ItemRef<'a> {
            service: Service,
            track: &'a ScrobbleTrack,
        }
        struct Items<'a>(&'a Queue);
        impl Serialize for Items<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_seq(Service::ALL.into_iter().flat_map(|service| {
                    self.0.listens[slot(service)]
                        .iter()
                        .map(move |track| ItemRef { service, track })
                }))
            }
        }
        use serde::ser::SerializeStruct;
        let mut out = serializer.serialize_struct("FileFormat", 3)?;
        out.serialize_field("version", &FILE_VERSION)?;
        out.serialize_field("items", &Items(self.0))?;
        out.serialize_field("loves", &self.0.loves)?;
        out.end()
    }
}

/// Index of `service`'s listens in [`Queue::listens`].
fn slot(service: Service) -> usize {
    match service {
        Service::ListenBrainz => 0,
        Service::LastFm => 1,
        Service::LibreFm => 2,
    }
}

#[derive(Debug, Default)]
pub struct Queue {
    path: Option<PathBuf>,
    /// Oldest first, one queue per service.
    listens: [VecDeque<ScrobbleTrack>; 3],
    /// Oldest first; one entry per (service, artist, title).
    loves: VecDeque<QueuedLove>,
}

/// Default location of the queue file.
pub fn default_path() -> PathBuf {
    crate::paths::data_dir().join("scrobble_queue.json")
}

impl Queue {
    /// An in-memory queue that is never written to disk.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Load the queue from `path`. A missing file yields an empty queue; a
    /// corrupt, unreadable or unknown-version one is moved aside to `<path>.bad` (or the
    /// first free `<path>.bad.N`, so the next save does not destroy it) and an
    /// empty queue is used.
    pub fn load(path: &Path) -> Self {
        let aside = |why: &str| {
            match tagcore::fsutil::set_aside(path) {
                Ok(bad) => tracing::error!(
                    "{why} scrobble queue {}; keeping it as {}",
                    path.display(),
                    bad.display()
                ),
                Err(e) => tracing::warn!(
                    "{why} scrobble queue {}; could not move it aside: {e}",
                    path.display()
                ),
            }
            None
        };
        let file = match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<FileFormat>(&bytes) {
                Ok(f) if f.version == FILE_VERSION => Some(f),
                _ => aside("Unusable"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            // Unreadable now (permissions, I/O) is not the same as empty: the
            // next save would overwrite a queue that may be intact.
            Err(_) => aside("Unreadable"),
        };
        let mut queue = Self {
            path: Some(path.to_path_buf()),
            ..Self::default()
        };
        if let Some(file) = file {
            for item in file.items {
                queue.listens[slot(item.service)].push_back(item.track);
            }
            for love in file.loves {
                queue.push_love(love.service, love.artist, love.title, love.loved);
            }
        }
        queue
    }

    /// Write the queue to disk atomically (temp file + rename).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let data = serde_json::to_vec(&FileRef(self)).map_err(std::io::Error::other)?;
        tagcore::fsutil::atomic_write(path, &data, false)
    }

    pub fn push(&mut self, service: Service, track: ScrobbleTrack) {
        let list = &mut self.listens[slot(service)];
        list.push_back(track);
        while list.len() > MAX_QUEUED {
            list.pop_front();
        }
    }

    /// Up to `max` oldest queued listens for `service`.
    pub fn pending(&self, service: Service, max: usize) -> Vec<ScrobbleTrack> {
        self.listens[slot(service)]
            .iter()
            .take(max)
            .cloned()
            .collect()
    }

    /// Remove the `n` oldest listens of `service`.
    pub fn remove_front(&mut self, service: Service, n: usize) {
        let list = &mut self.listens[slot(service)];
        list.drain(..n.min(list.len()));
    }

    /// Queue a love (or unlove) of `(artist, title)`. A newer one for the
    /// same track replaces the older: only the last word counts.
    pub fn push_love(&mut self, service: Service, artist: String, title: String, loved: bool) {
        self.loves
            .retain(|l| !(l.service == service && l.artist == artist && l.title == title));
        self.loves.push_back(QueuedLove {
            service,
            artist,
            title,
            loved,
        });
        while self.loves.len() > MAX_QUEUED {
            self.loves.pop_front();
        }
    }

    /// The oldest love waiting for `service`.
    pub fn next_love(&self, service: Service) -> Option<QueuedLove> {
        self.loves.iter().find(|l| l.service == service).cloned()
    }

    /// Remove `love` once the service has it.
    pub fn remove_love(&mut self, love: &QueuedLove) {
        self.loves.retain(|l| l != love);
    }

    /// Everything waiting for `service`: listens and loves.
    pub fn waiting(&self, service: Service) -> usize {
        self.count(service) + self.loves.iter().filter(|l| l.service == service).count()
    }

    /// Drop everything queued for `service`.
    pub fn purge(&mut self, service: Service) {
        self.listens[slot(service)].clear();
        self.loves.retain(|l| l.service != service);
    }

    /// Drop listens that can never be accepted: those without a start time
    /// and Last.fm's older than [`MAX_AGE_SECS`]. Returns how many.
    pub fn prune(&mut self, now: i64) -> usize {
        let before = self.len();
        for list in &mut self.listens {
            list.retain(|t| t.timestamp > 0);
        }
        self.listens[slot(Service::LastFm)].retain(|t| now - t.timestamp <= MAX_AGE_SECS);
        before - self.len()
    }

    pub fn count(&self, service: Service) -> usize {
        self.listens[slot(service)].len()
    }

    pub fn len(&self) -> usize {
        self.listens.iter().map(VecDeque::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.listens.iter().all(VecDeque::is_empty) && self.loves.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, ts: i64) -> ScrobbleTrack {
        ScrobbleTrack {
            artist: "Artist".into(),
            title: title.into(),
            album: "Album".into(),
            duration_secs: 200,
            track_number: 1,
            timestamp: ts,
            ..ScrobbleTrack::default()
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aulos-scrobble-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn persists_and_reloads() {
        let dir = temp_path("persist");
        let path = dir.join("queue.json");
        let mut q = Queue::load(&path);
        assert!(q.is_empty());
        q.push(Service::LastFm, track("one", 100));
        q.push(Service::ListenBrainz, track("two", 200));
        q.save().unwrap();

        let q2 = Queue::load(&path);
        assert_eq!(q2.len(), 2);
        assert_eq!(q2.pending(Service::LastFm, 10), vec![track("one", 100)]);
        assert_eq!(q2.count(Service::ListenBrainz), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_file_is_kept_as_bad_and_yields_empty_queue() {
        let dir = temp_path("corrupt");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("queue.json");
        std::fs::write(&path, b"{not json").unwrap();
        let mut q = Queue::load(&path);
        assert!(q.is_empty());
        q.push(Service::LibreFm, track("x", 1));
        q.save().unwrap();
        assert_eq!(Queue::load(&path).len(), 1);
        assert_eq!(
            std::fs::read(dir.join("queue.json.bad")).unwrap(),
            b"{not json"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_front_is_per_service_and_ordered() {
        let mut q = Queue::in_memory();
        q.push(Service::LastFm, track("a", 1));
        q.push(Service::LibreFm, track("b", 2));
        q.push(Service::LastFm, track("c", 3));
        q.push(Service::LastFm, track("d", 4));
        q.remove_front(Service::LastFm, 2);
        assert_eq!(
            q.pending(Service::LastFm, 10),
            vec![track("d", 4)],
            "oldest two lastfm removed"
        );
        assert_eq!(q.count(Service::LibreFm), 1);
    }

    #[test]
    fn pending_respects_limit_and_purge() {
        let mut q = Queue::in_memory();
        for i in 0..5 {
            q.push(Service::ListenBrainz, track("t", i));
        }
        assert_eq!(q.pending(Service::ListenBrainz, 3).len(), 3);
        q.purge(Service::ListenBrainz);
        assert!(q.is_empty());
    }

    #[test]
    fn prune_drops_old_entries() {
        let mut q = Queue::in_memory();
        let now = 10_000_000;
        q.push(Service::LastFm, track("old", now - MAX_AGE_SECS - 1));
        q.push(Service::LastFm, track("new", now - 10));
        assert_eq!(q.prune(now), 1);
        assert_eq!(q.pending(Service::LastFm, 10), vec![track("new", now - 10)]);
    }

    #[test]
    fn prune_keeps_old_entries_of_services_without_an_age_limit() {
        let mut q = Queue::in_memory();
        let now = 10_000_000;
        let old = track("old", now - MAX_AGE_SECS - 1);
        q.push(Service::ListenBrainz, old.clone());
        q.push(Service::LibreFm, old.clone());
        q.push(Service::LastFm, old.clone());
        assert_eq!(q.prune(now), 1);
        assert_eq!(q.pending(Service::ListenBrainz, 10), vec![old.clone()]);
        assert_eq!(q.pending(Service::LibreFm, 10), vec![old]);
    }

    #[test]
    fn prune_drops_listens_without_a_start_time() {
        let mut q = Queue::in_memory();
        q.push(Service::ListenBrainz, track("never started", 0));
        q.push(Service::ListenBrainz, track("ok", 5));
        assert_eq!(q.prune(100), 1);
        assert_eq!(q.pending(Service::ListenBrainz, 10), vec![track("ok", 5)]);
    }

    #[test]
    fn capacity_drops_oldest_per_service() {
        let mut q = Queue::in_memory();
        for i in 0..(MAX_QUEUED + 3) {
            q.push(Service::LastFm, track("t", i as i64 + 1));
        }
        q.push(Service::LibreFm, track("other", 1));
        assert_eq!(q.count(Service::LastFm), MAX_QUEUED);
        assert_eq!(q.count(Service::LibreFm), 1);
        assert_eq!(q.pending(Service::LastFm, 1)[0].timestamp, 4);
    }

    #[test]
    fn a_newer_love_replaces_the_older_for_the_same_track() {
        let mut q = Queue::in_memory();
        q.push_love(Service::LastFm, "A".into(), "T".into(), true);
        q.push_love(Service::LibreFm, "A".into(), "T".into(), true);
        q.push_love(Service::LastFm, "A".into(), "T".into(), false);
        let next = q.next_love(Service::LastFm).unwrap();
        assert!(!next.loved);
        assert_eq!(q.waiting(Service::LastFm), 1);
        assert_eq!(q.waiting(Service::LibreFm), 1);
        q.remove_love(&next);
        assert!(q.next_love(Service::LastFm).is_none());
        q.purge(Service::LibreFm);
        assert!(q.is_empty());
    }

    #[test]
    fn loves_and_ids_survive_a_restart_and_old_files_still_load() {
        let dir = temp_path("loves");
        let path = dir.join("queue.json");
        let mut q = Queue::load(&path);
        let mut t = track("one", 100);
        t.recording_mbid = "rec".into();
        t.artist_mbids = vec!["a1".into()];
        q.push(Service::ListenBrainz, t.clone());
        q.push_love(Service::LastFm, "A".into(), "T".into(), true);
        q.save().unwrap();
        let again = Queue::load(&path);
        assert_eq!(again.pending(Service::ListenBrainz, 1), vec![t]);
        assert_eq!(again.next_love(Service::LastFm).unwrap().title, "T");

        // A file from before loves were queued has no `loves` key.
        std::fs::write(
            &path,
            br#"{"version":1,"items":[{"service":"lastfm","track":{"artist":"A","title":"T"}}]}"#,
        )
        .unwrap();
        let old = Queue::load(&path);
        assert_eq!(old.count(Service::LastFm), 1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
