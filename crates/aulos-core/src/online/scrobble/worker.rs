// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Background worker: owns the offline queue and the backends, and retries
//! failed submissions with exponential backoff.
//!
//! All network I/O happens on a dedicated thread so the UI never blocks.
//! [`Engine`] holds the (testable) logic; [`WorkerHandle`] is the cloneable
//! front the app talks to.

#[cfg(not(target_arch = "wasm32"))]
use super::audioscrobbler::{self, Audioscrobbler, Endpoint};
#[cfg(not(target_arch = "wasm32"))]
use super::ids;
#[cfg(not(target_arch = "wasm32"))]
use super::keys;
#[cfg(not(target_arch = "wasm32"))]
use super::listenbrainz::ListenBrainz;
use super::queue::Queue;
use super::{ScrobbleError, ScrobbleTrack, Scrobbler, Service};
use crate::unix_now;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use web_time::Instant;

/// Pause between batches of one flush, so a long backlog does not hammer a
/// service (and a rate limit has time to show up in a response).
const FLUSH_PAUSE: Duration = Duration::from_millis(500);
const BASE_BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// Bad credentials won't fix themselves quickly: retry rarely.
const AUTH_BACKOFF: Duration = Duration::from_secs(10 * 60);
#[cfg(not(target_arch = "wasm32"))]
/// Pause between bulk love/unlove calls (loved-track sync).
const BULK_LOVE_PAUSE: Duration = Duration::from_millis(300);

/// Delay before the next attempt after `attempts` consecutive failures
/// (1 → 30 s, doubling, capped at 30 min).
pub fn backoff_delay(attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(16);
    BASE_BACKOFF.saturating_mul(1u32 << shift).min(MAX_BACKOFF)
}

/// Which services the worker should talk to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerSettings {
    pub listenbrainz: bool,
    pub lastfm: bool,
    pub librefm: bool,
    pub lastfm_api_key: String,
    /// Base URL of a self-hosted ListenBrainz; empty for listenbrainz.org.
    pub listenbrainz_url: String,
}

pub enum Cmd {
    Configure(WorkerSettings),
    /// With the audio file the track plays from, when there is one: its
    /// MusicBrainz ids are read from the tags (off the UI thread).
    NowPlaying(ScrobbleTrack, Option<PathBuf>),
    Scrobble(ScrobbleTrack, Option<PathBuf>),
    Love {
        artist: String,
        title: String,
        loved: bool,
        bulk: bool,
    },
    /// Forget everything queued for a service (on disconnect).
    Purge(Service),
    /// Retry queued listens now, ignoring backoff.
    FlushNow,
}

/// State shared with the UI for status display.
#[derive(Debug, Default)]
pub struct Shared {
    pub queued: HashMap<Service, usize>,
    pub errors: HashMap<Service, String>,
}

#[derive(Clone)]
pub struct WorkerHandle {
    tx: mpsc::Sender<Cmd>,
    shared: Arc<Mutex<Shared>>,
}

impl WorkerHandle {
    /// Start the worker thread, loading the queue from `queue_path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn(queue_path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread_shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("aulos-scrobbler".into())
            .spawn(move || {
                let queue = Queue::load(&queue_path);
                let mut engine = Engine::new(queue, thread_shared);
                run(&mut engine, rx);
            });
        if let Err(e) = spawned {
            tracing::error!("failed to start scrobbler thread: {e}");
        }
        Self { tx, shared }
    }

    /// A handle with no worker behind it: a page has no thread to submit
    /// scrobbles from (and no blocking HTTP to submit them with), so every
    /// command is dropped and nothing is ever queued.
    #[cfg(target_arch = "wasm32")]
    pub fn spawn(_queue_path: PathBuf) -> Self {
        let (tx, _rx) = mpsc::channel::<Cmd>();
        Self {
            tx,
            shared: Arc::new(Mutex::new(Shared::default())),
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn queued(&self, service: Service) -> usize {
        self.shared
            .lock()
            .queued
            .get(&service)
            .copied()
            .unwrap_or(0)
    }

    pub fn error(&self, service: Service) -> Option<String> {
        self.shared.lock().errors.get(&service).cloned()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(engine: &mut Engine, rx: mpsc::Receiver<Cmd>) {
    let mut settings: Option<WorkerSettings> = None;
    let mut ids = ids::Cache::default();
    // Re-read the credentials of services that had none (a locked keyring
    // may be open by now) so their queued listens can go out.
    let rebuild = |engine: &mut Engine, settings: &Option<WorkerSettings>| {
        if let (true, Some(settings)) = (engine.has_unavailable(), settings) {
            apply_settings(engine, settings);
        }
    };
    loop {
        let wait = engine
            .next_retry_in(Instant::now())
            .unwrap_or(Duration::from_secs(3600));
        match rx.recv_timeout(wait) {
            Ok(Cmd::Configure(new)) => {
                engine.reset_retries();
                apply_settings(engine, &new);
                engine.flush_all(Instant::now(), true);
                settings = Some(new);
            }
            Ok(Cmd::NowPlaying(mut t, file)) => {
                ids.fill(&mut t, file.as_deref());
                engine.now_playing(&t, Instant::now());
            }
            Ok(Cmd::Scrobble(mut t, file)) => {
                ids.fill(&mut t, file.as_deref());
                engine.scrobble(t, Instant::now());
            }
            Ok(Cmd::Love {
                artist,
                title,
                loved,
                bulk,
            }) => {
                engine.love(&artist, &title, loved, Instant::now());
                if bulk {
                    std::thread::sleep(BULK_LOVE_PAUSE);
                }
            }
            Ok(Cmd::Purge(service)) => engine.purge(service),
            Ok(Cmd::FlushNow) => {
                rebuild(engine, &settings);
                engine.flush_all(Instant::now(), true);
            }
            Err(RecvTimeoutError::Timeout) => {
                rebuild(engine, &settings);
                engine.flush_all(Instant::now(), false);
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn apply_settings(engine: &mut Engine, settings: &WorkerSettings) {
    let (backends, unavailable) = build_backends(settings);
    engine.set_backends(backends);
    engine.set_unavailable(unavailable);
}

/// A service that is enabled but has no live backend, with why.
#[cfg(not(target_arch = "wasm32"))]
type Unavailable = (Service, String);

#[cfg(not(target_arch = "wasm32"))]
/// Instantiate a backend for every enabled service that has credentials; the
/// rest are returned with the reason, so their listens still get queued.
fn build_backends(settings: &WorkerSettings) -> (Vec<Box<dyn Scrobbler>>, Vec<Unavailable>) {
    let secret = |id: String| match crate::credentials::retrieve_password(&id) {
        Ok(s) => Ok(s.filter(|s| !s.is_empty())),
        Err(e) => Err(format!("Could not read credentials: {e}")),
    };
    let mut out: Vec<Box<dyn Scrobbler>> = Vec::new();
    let mut missing: Vec<Unavailable> = Vec::new();
    if settings.listenbrainz {
        match secret(keys::listenbrainz_token()) {
            Ok(Some(token)) => out.push(Box::new(ListenBrainz::with_base_url(
                super::listenbrainz::base_url_or_default(&settings.listenbrainz_url),
                token,
            ))),
            Ok(None) => missing.push((Service::ListenBrainz, "Not signed in".into())),
            Err(e) => missing.push((Service::ListenBrainz, e)),
        }
    }
    let lastfm_secret = secret(keys::lastfm_secret())
        .ok()
        .flatten()
        .unwrap_or_default();
    for (enabled, service) in [
        (settings.lastfm, Service::LastFm),
        (settings.librefm, Service::LibreFm),
    ] {
        if !enabled {
            continue;
        }
        let Some(endpoint) = Endpoint::for_service(service) else {
            continue;
        };
        let session = match secret(keys::session_key(service)) {
            Ok(Some(session)) => session,
            Ok(None) => {
                missing.push((service, "Not signed in".into()));
                continue;
            }
            Err(e) => {
                missing.push((service, e));
                continue;
            }
        };
        let (key, sec) =
            audioscrobbler::api_credentials(service, &settings.lastfm_api_key, &lastfm_secret);
        if key.is_empty() || sec.is_empty() {
            missing.push((service, "Missing API credentials".into()));
            continue;
        }
        out.push(Box::new(Audioscrobbler::new(endpoint, key, sec, session)));
    }
    (out, missing)
}

#[derive(Debug, Clone, Copy)]
struct Backoff {
    attempts: u32,
    next: Instant,
}

/// Queue + backends + retry state. Single-threaded; driven by [`run`].
pub struct Engine {
    backends: Vec<Box<dyn Scrobbler>>,
    /// Enabled services without a live backend: listens are still queued for
    /// them and go out once a rebuild succeeds.
    unavailable: Vec<Service>,
    queue: Queue,
    backoff: HashMap<Service, Backoff>,
    shared: Arc<Mutex<Shared>>,
    /// Pause between the batches of one flush.
    flush_pause: Duration,
}

impl Engine {
    pub fn new(mut queue: Queue, shared: Arc<Mutex<Shared>>) -> Self {
        queue.prune(unix_now());
        let engine = Self {
            backends: Vec::new(),
            unavailable: Vec::new(),
            queue,
            backoff: HashMap::new(),
            shared,
            flush_pause: FLUSH_PAUSE,
        };
        engine.publish();
        engine
    }

    /// Swap in new backends. Services waiting out a failure keep waiting;
    /// see [`Self::reset_retries`].
    pub fn set_backends(&mut self, backends: Vec<Box<dyn Scrobbler>>) {
        self.backends = backends;
        for service in std::mem::take(&mut self.unavailable) {
            self.set_error(service, None);
        }
        self.publish();
    }

    /// Forget every wait and error: the settings changed.
    #[cfg(not(target_arch = "wasm32"))]
    fn reset_retries(&mut self) {
        self.backoff.clear();
        self.shared.lock().errors.clear();
    }

    /// Record enabled services that have no backend (call after
    /// [`Self::set_backends`]) and surface why.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_unavailable(&mut self, unavailable: Vec<Unavailable>) {
        for (service, reason) in unavailable {
            self.set_error(service, Some(reason));
            self.unavailable.push(service);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn has_unavailable(&self) -> bool {
        !self.unavailable.is_empty()
    }

    fn publish(&self) {
        let mut s = self.shared.lock();
        for service in Service::ALL {
            s.queued.insert(service, self.queue.count(service));
        }
    }

    fn set_error(&self, service: Service, error: Option<String>) {
        let mut s = self.shared.lock();
        match error {
            Some(e) => {
                s.errors.insert(service, e);
            }
            None => {
                s.errors.remove(&service);
            }
        }
    }

    fn save(&self) {
        if let Err(e) = self.queue.save() {
            tracing::warn!("failed to save scrobble queue: {e}");
        }
    }

    /// Announce `track` to every service that is not waiting out a failure:
    /// a "now playing" is worthless late, and a request to a service that
    /// is down or rate limiting only delays the listens it should get.
    pub fn now_playing(&self, track: &ScrobbleTrack, now: Instant) {
        for b in &self.backends {
            if self.backoff.get(&b.service()).is_some_and(|b| b.next > now) {
                continue;
            }
            if let Err(e) = b.now_playing(track) {
                tracing::debug!("{} now-playing failed: {e}", b.service().display_name());
                if let ScrobbleError::Auth(m) = e {
                    self.set_error(b.service(), Some(m));
                }
            }
        }
    }

    /// Queue a finished listen for every active service and try to send it.
    pub fn scrobble(&mut self, track: ScrobbleTrack, now: Instant) {
        let services: Vec<Service> = self.backends.iter().map(|b| b.service()).collect();
        if services.is_empty() && self.unavailable.is_empty() {
            return;
        }
        for s in services.iter().chain(&self.unavailable) {
            self.queue.push(*s, track.clone());
        }
        self.save();
        self.publish();
        for s in services {
            self.flush_service(s, now, false);
        }
    }

    /// Queue a love (or unlove) for every service that has loves and try to
    /// send it; one that cannot be delivered now stays queued.
    pub fn love(&mut self, artist: &str, title: &str, loved: bool, now: Instant) {
        let live: Vec<Service> = self
            .backends
            .iter()
            .filter(|b| b.supports_love())
            .map(|b| b.service())
            .collect();
        let targets: Vec<Service> = live
            .iter()
            .chain(self.unavailable.iter().filter(|s| s.supports_love()))
            .copied()
            .collect();
        if targets.is_empty() {
            return;
        }
        for service in targets {
            self.queue
                .push_love(service, artist.to_owned(), title.to_owned(), loved);
        }
        self.save();
        for service in live {
            self.flush_service(service, now, false);
        }
    }

    pub fn purge(&mut self, service: Service) {
        self.queue.purge(service);
        self.backoff.remove(&service);
        self.save();
        self.set_error(service, None);
        self.publish();
    }

    /// Try every service with something queued.
    pub fn flush_all(&mut self, now: Instant, force: bool) {
        if self.queue.prune(unix_now()) > 0 {
            self.save();
            self.publish();
        }
        let services: Vec<Service> = self.backends.iter().map(|b| b.service()).collect();
        for s in services {
            self.flush_service(s, now, force);
        }
    }

    /// Time until the earliest scheduled retry, if any queue is waiting.
    pub fn next_retry_in(&self, now: Instant) -> Option<Duration> {
        self.backends
            .iter()
            .map(|b| b.service())
            .filter(|s| self.queue.waiting(*s) > 0)
            .filter_map(|s| self.backoff.get(&s))
            .map(|b| b.next.saturating_duration_since(now))
            .min()
    }

    fn flush_service(&mut self, service: Service, now: Instant, force: bool) {
        if !force
            && let Some(b) = self.backoff.get(&service)
            && b.next > now
        {
            return;
        }
        let Some(idx) = self.backends.iter().position(|b| b.service() == service) else {
            return;
        };
        let mut changed = false;
        let mut failure = None;
        let mut first = true;
        loop {
            let batch = self.queue.pending(service, self.backends[idx].max_batch());
            if batch.is_empty() {
                break;
            }
            if !std::mem::take(&mut first) {
                std::thread::sleep(self.flush_pause);
            }
            let (done, error) = submit_batch(self.backends[idx].as_ref(), &batch);
            if done > 0 {
                self.queue.remove_front(service, done);
                // Saved per batch: quitting in the middle of a long backlog
                // must not send the settled listens again.
                self.save();
            }
            if error.is_some() {
                failure = error;
                break;
            }
        }
        if failure.is_none() {
            failure = self.flush_loves(idx, &mut changed);
        }
        match failure {
            None => {
                self.backoff.remove(&service);
                self.set_error(service, None);
            }
            Some(e) => self.record_failure(service, &e, now),
        }
        if changed {
            self.save();
        }
        self.publish();
    }

    /// Send the queued loves of the backend at `idx`; returns the error that
    /// stopped progress, if any.
    fn flush_loves(&mut self, idx: usize, changed: &mut bool) -> Option<ScrobbleError> {
        let service = self.backends[idx].service();
        while let Some(love) = self.queue.next_love(service) {
            match self.backends[idx].set_loved(&love.artist, &love.title, love.loved) {
                Ok(()) => {}
                Err(ScrobbleError::Rejected(m)) => {
                    tracing::warn!("{} love rejected, dropping: {m}", service.display_name());
                }
                Err(e) => return Some(e),
            }
            self.queue.remove_love(&love);
            *changed = true;
        }
        None
    }

    /// Schedule the next attempt for `service` after `error`.
    fn record_failure(&mut self, service: Service, error: &ScrobbleError, now: Instant) {
        let attempts = self.backoff.get(&service).map_or(0, |b| b.attempts) + 1;
        let delay = match error {
            ScrobbleError::Auth(_) => backoff_delay(attempts).max(AUTH_BACKOFF),
            // The service said how long to wait: that, not a guess.
            ScrobbleError::Throttled(_, wait) => *wait,
            _ => backoff_delay(attempts),
        };
        tracing::warn!(
            "{} submit failed (attempt {attempts}, retry in {delay:?}): {error}",
            service.display_name()
        );
        self.backoff.insert(
            service,
            Backoff {
                attempts,
                next: now + delay,
            },
        );
        self.set_error(service, Some(error.to_string()));
    }
}

/// Submit `batch`; returns how many leading listens are settled (accepted or
/// permanently rejected) and the error that stopped progress, if any.
fn submit_batch(
    backend: &dyn Scrobbler,
    batch: &[ScrobbleTrack],
) -> (usize, Option<ScrobbleError>) {
    match backend.submit(batch) {
        Ok(()) => (batch.len(), None),
        Err(ScrobbleError::Rejected(m)) if batch.len() > 1 => {
            tracing::debug!("batch rejected ({m}); retrying listens one by one");
            let mut done = 0;
            for t in batch {
                match backend.submit(std::slice::from_ref(t)) {
                    Ok(()) | Err(ScrobbleError::Rejected(_)) => done += 1,
                    Err(e) => return (done, Some(e)),
                }
            }
            (done, None)
        }
        Err(ScrobbleError::Rejected(m)) => {
            tracing::warn!("listen rejected, dropping: {m}");
            (batch.len(), None)
        }
        Err(e) => (0, Some(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Scripted backend: pops one result per `submit` call (default Ok).
    struct Fake {
        service: Service,
        script: Mutex<Vec<Result<(), ScrobbleError>>>,
        accepted: Arc<Mutex<Vec<String>>>,
        calls: Arc<AtomicUsize>,
        batch: usize,
        /// Titles that are rejected when submitted alone.
        poison: Vec<&'static str>,
        /// Delivered loves as `artist/title/loved`.
        loves: Arc<Mutex<Vec<String>>>,
        /// Pops one result per `set_loved` call (default Ok).
        love_script: Mutex<Vec<Result<(), ScrobbleError>>>,
        /// Titles announced as now playing.
        now_playing: Arc<Mutex<Vec<String>>>,
    }

    impl Scrobbler for Fake {
        fn service(&self) -> Service {
            self.service
        }
        fn now_playing(&self, t: &ScrobbleTrack) -> Result<(), ScrobbleError> {
            self.now_playing.lock().push(t.title.clone());
            Ok(())
        }
        fn supports_love(&self) -> bool {
            true
        }
        fn set_loved(&self, artist: &str, title: &str, loved: bool) -> Result<(), ScrobbleError> {
            if let Some(r) = {
                let mut s = self.love_script.lock();
                (!s.is_empty()).then(|| s.remove(0))
            } {
                r?;
            }
            self.loves.lock().push(format!("{artist}/{title}/{loved}"));
            Ok(())
        }
        fn submit(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(r) = {
                let mut s = self.script.lock();
                (!s.is_empty()).then(|| s.remove(0))
            } {
                r?;
            }
            if tracks
                .iter()
                .any(|t| self.poison.contains(&t.title.as_str()))
            {
                if tracks.len() == 1 {
                    return Err(ScrobbleError::Rejected("bad".into()));
                }
                return Err(ScrobbleError::Rejected("batch has bad".into()));
            }
            let mut a = self.accepted.lock();
            a.extend(tracks.iter().map(|t| t.title.clone()));
            Ok(())
        }
        fn max_batch(&self) -> usize {
            self.batch
        }
    }

    struct Rig {
        engine: Engine,
        accepted: Arc<Mutex<Vec<String>>>,
        calls: Arc<AtomicUsize>,
        shared: Arc<Mutex<Shared>>,
        loves: Arc<Mutex<Vec<String>>>,
        announced: Arc<Mutex<Vec<String>>>,
    }

    fn rig(script: Vec<Result<(), ScrobbleError>>, poison: Vec<&'static str>, batch: usize) -> Rig {
        rig_with_loves(script, poison, batch, Vec::new())
    }

    fn rig_with_loves(
        script: Vec<Result<(), ScrobbleError>>,
        poison: Vec<&'static str>,
        batch: usize,
        love_script: Vec<Result<(), ScrobbleError>>,
    ) -> Rig {
        let loves = Arc::new(Mutex::new(Vec::new()));
        let announced = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::new(Mutex::new(Shared::default()));
        let accepted = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut engine = Engine::new(Queue::in_memory(), Arc::clone(&shared));
        engine.flush_pause = Duration::ZERO;
        engine.set_backends(vec![Box::new(Fake {
            service: Service::LastFm,
            script: Mutex::new(script),
            accepted: Arc::clone(&accepted),
            calls: Arc::clone(&calls),
            batch,
            poison,
            loves: Arc::clone(&loves),
            love_script: Mutex::new(love_script),
            now_playing: Arc::clone(&announced),
        })]);
        Rig {
            engine,
            accepted,
            calls,
            shared,
            loves,
            announced,
        }
    }

    fn tr(title: &str) -> ScrobbleTrack {
        ScrobbleTrack {
            artist: "A".into(),
            title: title.into(),
            duration_secs: 200,
            timestamp: unix_now(),
            ..ScrobbleTrack::default()
        }
    }

    fn queued(r: &Rig) -> usize {
        r.shared.lock().queued[&Service::LastFm]
    }

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(backoff_delay(1), Duration::from_secs(30));
        assert_eq!(backoff_delay(2), Duration::from_secs(60));
        assert_eq!(backoff_delay(3), Duration::from_secs(120));
        assert_eq!(backoff_delay(50), MAX_BACKOFF);
        assert_eq!(backoff_delay(0), Duration::from_secs(30));
    }

    #[test]
    fn accepted_scrobble_leaves_queue_empty() {
        let mut r = rig(vec![], vec![], 50);
        r.engine.scrobble(tr("one"), Instant::now());
        assert_eq!(*r.accepted.lock(), vec!["one"]);
        assert_eq!(queued(&r), 0);
    }

    #[test]
    fn swapping_backends_keeps_a_waiting_service_waiting() {
        let mut r = rig(
            vec![Err(ScrobbleError::Transient("down".into()))],
            vec![],
            50,
        );
        let now = Instant::now();
        r.engine.scrobble(tr("one"), now);
        let backends = std::mem::take(&mut r.engine.backends);
        r.engine.set_backends(backends);
        r.engine.flush_all(now, false);
        assert_eq!(r.calls.load(Ordering::SeqCst), 1);
        assert!(r.shared.lock().errors.contains_key(&Service::LastFm));
    }

    #[test]
    fn transient_failure_keeps_listen_and_backs_off() {
        let mut r = rig(
            vec![Err(ScrobbleError::Transient("offline".into()))],
            vec![],
            50,
        );
        let t0 = Instant::now();
        r.engine.scrobble(tr("one"), t0);
        assert_eq!(queued(&r), 1);
        assert!(r.shared.lock().errors.contains_key(&Service::LastFm));
        let calls = r.calls.load(Ordering::SeqCst);

        // Still inside the backoff window: no new attempt.
        r.engine.flush_all(t0 + Duration::from_secs(10), false);
        assert_eq!(r.calls.load(Ordering::SeqCst), calls);
        assert_eq!(r.engine.next_retry_in(t0), Some(Duration::from_secs(30)));

        // After the window it retries and succeeds.
        r.engine.flush_all(t0 + Duration::from_secs(31), false);
        assert_eq!(queued(&r), 0);
        assert_eq!(*r.accepted.lock(), vec!["one"]);
        assert!(r.shared.lock().errors.is_empty());
    }

    #[test]
    fn failures_accumulate_while_offline_then_flush_in_batches() {
        let mut r = rig(
            vec![Err(ScrobbleError::Transient("offline".into()))],
            vec![],
            2,
        );
        let t0 = Instant::now();
        r.engine.scrobble(tr("a"), t0); // fails, backoff
        r.engine.scrobble(tr("b"), t0); // queued, in backoff
        r.engine.scrobble(tr("c"), t0);
        assert_eq!(queued(&r), 3);
        r.engine.flush_all(t0 + Duration::from_secs(60), false);
        assert_eq!(queued(&r), 0);
        assert_eq!(*r.accepted.lock(), vec!["a", "b", "c"]);
    }

    #[test]
    fn auth_failure_keeps_queue_with_long_backoff() {
        let mut r = rig(
            vec![Err(ScrobbleError::Auth("bad session".into()))],
            vec![],
            50,
        );
        let t0 = Instant::now();
        r.engine.scrobble(tr("one"), t0);
        assert_eq!(queued(&r), 1);
        assert!(r.engine.next_retry_in(t0).unwrap() >= AUTH_BACKOFF);
    }

    #[test]
    fn rejected_listen_is_dropped_not_retried() {
        let mut r = rig(vec![], vec!["bad"], 50);
        r.engine.scrobble(tr("bad"), Instant::now());
        assert_eq!(queued(&r), 0);
        assert!(r.accepted.lock().is_empty());
    }

    #[test]
    fn rejected_batch_isolates_the_bad_listen() {
        let mut r = rig(
            vec![Err(ScrobbleError::Transient("offline".into()))],
            vec!["bad"],
            50,
        );
        let t0 = Instant::now();
        r.engine.scrobble(tr("a"), t0);
        r.engine.scrobble(tr("bad"), t0);
        r.engine.scrobble(tr("c"), t0);
        r.engine.flush_all(t0 + Duration::from_secs(60), true);
        assert_eq!(queued(&r), 0);
        assert_eq!(*r.accepted.lock(), vec!["a", "c"]);
    }

    #[test]
    fn a_service_that_asks_to_wait_is_not_asked_again_before_then() {
        let mut r = rig(
            vec![Err(ScrobbleError::Throttled(
                "slow down".into(),
                Duration::from_secs(300),
            ))],
            vec![],
            50,
        );
        let t0 = Instant::now();
        r.engine.scrobble(tr("one"), t0);
        // Exactly what the service asked for, not the 30 s guess.
        assert_eq!(r.engine.next_retry_in(t0), Some(Duration::from_secs(300)));
        let calls = r.calls.load(Ordering::SeqCst);
        r.engine.flush_all(t0 + Duration::from_secs(299), false);
        assert_eq!(r.calls.load(Ordering::SeqCst), calls);
        r.engine.flush_all(t0 + Duration::from_secs(301), false);
        assert_eq!(*r.accepted.lock(), vec!["one"]);
    }

    #[test]
    fn now_playing_is_skipped_while_a_service_waits_out_a_failure() {
        let mut r = rig(
            vec![Err(ScrobbleError::Transient("offline".into()))],
            vec![],
            50,
        );
        let t0 = Instant::now();
        r.engine.now_playing(&tr("before"), t0);
        r.engine.scrobble(tr("one"), t0);
        r.engine
            .now_playing(&tr("during"), t0 + Duration::from_secs(5));
        r.engine
            .now_playing(&tr("after"), t0 + Duration::from_secs(31));
        assert_eq!(*r.announced.lock(), vec!["before", "after"]);
    }

    #[test]
    fn a_love_given_offline_is_delivered_later_and_only_its_last_word_counts() {
        let mut r = rig_with_loves(
            vec![],
            vec![],
            50,
            vec![Err(ScrobbleError::Transient("offline".into()))],
        );
        let t0 = Instant::now();
        r.engine.love("A", "T", true, t0);
        assert!(r.loves.lock().is_empty(), "first delivery failed");
        // Unloved while still queued: only the unlove is sent.
        r.engine.love("A", "T", false, t0 + Duration::from_secs(1));
        assert!(r.loves.lock().is_empty(), "inside the backoff window");
        r.engine.flush_all(t0 + Duration::from_secs(31), false);
        assert_eq!(*r.loves.lock(), vec!["A/T/false"]);
        assert_eq!(r.engine.next_retry_in(t0), None);
    }

    #[test]
    fn loves_are_kept_for_a_service_without_credentials_yet() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut e = Engine::new(Queue::in_memory(), shared);
        e.unavailable = vec![Service::LibreFm, Service::ListenBrainz];
        e.love("A", "T", true, Instant::now());
        assert_eq!(e.queue.waiting(Service::LibreFm), 1);
        // ListenBrainz has no loves in this backend.
        assert_eq!(e.queue.waiting(Service::ListenBrainz), 0);
    }

    #[test]
    fn purge_clears_one_service() {
        let mut r = rig(vec![Err(ScrobbleError::Transient("x".into()))], vec![], 50);
        r.engine.scrobble(tr("a"), Instant::now());
        assert_eq!(queued(&r), 1);
        r.engine.purge(Service::LastFm);
        assert_eq!(queued(&r), 0);
        assert!(r.shared.lock().errors.is_empty());
    }

    #[test]
    fn no_backends_means_nothing_is_queued() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut e = Engine::new(Queue::in_memory(), Arc::clone(&shared));
        e.scrobble(tr("a"), Instant::now());
        assert_eq!(shared.lock().queued[&Service::LastFm], 0);
    }
}
