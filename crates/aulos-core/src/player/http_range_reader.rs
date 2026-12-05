// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Buffered, seekable reader over an HTTP resource.
//!
//! The decode thread reads a track through [`HttpRangeReader`] as `Read +
//! Seek`, but never from the socket: a background thread streams the
//! response body into a memory window and the reader copies out of it,
//! blocking on a condition variable only when it has caught up with the
//! download. A network stall shorter than the buffered audio is therefore
//! invisible to the output, instead of stalling the decoder at once.
//!
//! # Buffer strategy
//!
//! One contiguous window `[base, end)` of the body is kept in 64 KiB chunks:
//!
//! - the download pauses while [`Limits::max_ahead`] bytes (24 MiB) are
//!   buffered ahead of the reader, and the chunks further than
//!   [`Limits::max_behind`] (8 MiB) behind it are dropped. A whole typical
//!   track (any lossy file, most CD-quality FLAC) is thus fetched at full
//!   speed and kept for instant back-seeks, while a long hi-res file never
//!   holds more than 32 MiB;
//! - memory rather than a temp file: no cleanup after a crash, no disk
//!   writes on a phone, and the bound above keeps the footprint small;
//! - a seek inside the window is a pointer move. A forward seek just past the
//!   downloaded end waits for the download (cheaper than a new request), and
//!   so does any forward seek on a server without `Range` support (a
//!   transcoded Navidrome stream). Every other seek restarts the download
//!   with `Range: bytes=N-`, validating the `206` and its `Content-Range`;
//! - the format probe reads the *end* of the body before the first frame
//!   (Symphonia looks for appended ID3v1/APE/ID3v2 tags: the last 160 bytes,
//!   then the last 256 KiB). Served by seeks and restarts that would be
//!   three sequential connections, the head thrown away and fetched again
//!   (or, without ranges, the whole body awaited before the first sound); so
//!   the last [`Limits::tail`] bytes are fetched on one side connection at
//!   open, kept apart from the window, and reads of that region come from
//!   there while the main download carries on. A server that says nothing
//!   about ranges and ignores them costs one abandoned request; one that rules
//!   them out gets none, and [`HttpRangeReader::probe_length`] withholds the
//!   length from the probe, so that it does not read the end at all;
//! - a body that breaks off mid-way (a reverse proxy closing a connection it
//!   found idle while the window was full, a network drop) is resumed with a
//!   `Range` request from the buffered end, a few times, when the server
//!   supports ranges; otherwise the error reaches the reader once it has
//!   consumed the buffered bytes.
//!
//! Nothing blocks unboundedly: every wait polls the engine's stop flag, and
//! the downloader gives up its connection as soon as the reader is dropped,
//! the stop flag is set, or a seek supersedes it (a downloader blocked in a
//! socket read notices when that read returns, bounded by the client's read
//! timeout).

use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT_RANGES, CONTENT_RANGE, CONTENT_TYPE, RANGE};

type Client = crate::http::blocking::Client;
type Response = crate::http::blocking::Response;

/// Bytes per buffered chunk (every chunk of a window but the last is full).
const CHUNK: usize = 64 * 1024;

/// How often a blocked reader or downloader re-checks the stop flag.
const POLL: Duration = Duration::from_millis(50);

/// Consecutive failed attempts to resume a broken body before giving up; a
/// resume that delivers bytes starts the count over.
const MAX_RESUMES: u32 = 3;

/// Size of the buffer bounds and seek heuristics; tests shrink them.
#[derive(Clone, Copy, Debug)]
struct Limits {
    /// The download pauses once this many bytes are buffered ahead of the
    /// reader.
    max_ahead: u64,
    /// Bytes kept behind the reader for backward seeks.
    max_behind: u64,
    /// A forward seek to at most this far past the downloaded end waits for
    /// the download instead of opening a new request.
    forward_wait: u64,
    /// Pause before resuming a broken body, times the attempt number.
    resume_backoff: Duration,
    /// How much of the end of the body is fetched on a side connection at
    /// open (when the body is at least twice that); 0 turns it off.
    tail: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_ahead: 24 * 1024 * 1024,
            max_behind: 8 * 1024 * 1024,
            forward_wait: 1024 * 1024,
            resume_backoff: Duration::from_millis(250),
            // Symphonia's trailing ID3v2 search covers the last 256 KiB.
            tail: 256 * 1024,
        }
    }
}

/// Why a download or a request failed, kept so every later read reports it.
#[derive(Clone, Debug)]
struct Failure {
    kind: io::ErrorKind,
    message: String,
}

impl Failure {
    fn new(kind: io::ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    fn other(message: impl Into<String>) -> Self {
        Self::new(io::ErrorKind::Other, message)
    }

    fn to_io(&self) -> io::Error {
        io::Error::new(self.kind, self.message.clone())
    }
}

/// What the downloader of the current generation is doing.
#[derive(Clone, Debug)]
enum Phase {
    /// Waiting for the response headers of the (re)started request.
    Connecting,
    /// Headers accepted; the body is being buffered (or paused for room).
    Streaming,
    /// The whole body is buffered.
    Complete,
    Failed(Failure),
}

/// Whether the server honours `Range` requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ranges {
    /// Not seen yet: a `Range` request is tried and checked.
    Unknown,
    Yes,
    No,
}

/// The end of the body, fetched apart from the window; see the module docs.
enum Tail {
    /// Not fetched: a small body, or the request failed (the server ignores
    /// `Range`).
    Off,
    /// Being fetched: bytes from `start` on.
    Pending {
        start: u64,
    },
    Ready {
        start: u64,
        data: Vec<u8>,
    },
}

impl Tail {
    /// Whether `pos` lies in the region this serves or is about to serve.
    fn covers(&self, pos: u64) -> bool {
        match self {
            Self::Off => false,
            Self::Pending { start } | Self::Ready { start, .. } => pos >= *start,
        }
    }
}

/// The buffered part of the body: bytes `[base, base + len)` in chunks.
struct Window {
    /// Offset of the first byte of `chunks[0]`.
    base: u64,
    /// Every chunk but the last holds exactly [`CHUNK`] bytes, so the chunk
    /// of an offset is a division.
    chunks: VecDeque<Vec<u8>>,
    len: u64,
}

impl Window {
    fn new(base: u64) -> Self {
        Self {
            base,
            chunks: VecDeque::new(),
            len: 0,
        }
    }

    fn end(&self) -> u64 {
        self.base + self.len
    }

    fn append(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        while !data.is_empty() {
            if self.chunks.back().is_none_or(|last| last.len() == CHUNK) {
                self.chunks.push_back(Vec::with_capacity(CHUNK));
            }
            let Some(last) = self.chunks.back_mut() else {
                return;
            };
            let room = (CHUNK - last.len()).min(data.len());
            last.extend_from_slice(&data[..room]);
            data = &data[room..];
        }
    }

    /// Copies from `pos` (which must lie in `[base, end)`) into `out`;
    /// returns the bytes copied.
    fn copy_out(&self, pos: u64, out: &mut [u8]) -> usize {
        let offset = (pos - self.base) as usize;
        let (mut index, mut inner) = (offset / CHUNK, offset % CHUNK);
        let mut copied = 0;
        while copied < out.len() {
            let Some(chunk) = self.chunks.get(index) else {
                break;
            };
            let n = (chunk.len() - inner).min(out.len() - copied);
            out[copied..copied + n].copy_from_slice(&chunk[inner..inner + n]);
            copied += n;
            index += 1;
            inner = 0;
        }
        copied
    }

    /// Drops the full chunks that end at or before `keep_from`.
    fn trim_before(&mut self, keep_from: u64) {
        while self.base + CHUNK as u64 <= keep_from
            && self.chunks.front().is_some_and(|c| c.len() == CHUNK)
        {
            self.chunks.pop_front();
            self.base += CHUNK as u64;
            self.len -= CHUNK as u64;
        }
    }
}

/// The latency of a reader's first request, for diagnostics.
#[derive(Clone, Copy, Debug)]
pub struct OpenTimings {
    /// Until the response headers arrived.
    pub headers: Option<Duration>,
    /// Until the first body byte was buffered.
    pub first_byte: Option<Duration>,
}

/// What the downloads and reads of one reader add up to, logged when the
/// reader is dropped.
#[derive(Default)]
struct Stats {
    /// Body bytes received, across restarts and resumes.
    downloaded: u64,
    /// Requests made after the first (seek restarts).
    restarts: u32,
    /// Resumes of a broken body.
    resumes: u32,
    /// Reads that found the buffer empty while the download was running:
    /// the decoder was starved.
    underruns: u32,
    /// Total time those reads waited.
    stalled: Duration,
    /// First request sent to the response headers.
    headers: Option<Duration>,
    /// First request sent to the first body byte buffered.
    first_byte: Option<Duration>,
}

struct State {
    window: Window,
    /// The reader's position in the body.
    pos: u64,
    /// Incremented by every restart; a downloader serves only the
    /// generation it was started for.
    generation: u64,
    phase: Phase,
    /// Total body length: the response's `Content-Length` or `Content-Range`
    /// total (an estimate for a transcoded stream), or what a body without
    /// one turned out to be once it ended.
    length: Option<u64>,
    ranges: Ranges,
    tail: Tail,
    content_type: Option<String>,
    /// The reader was dropped.
    closed: bool,
    /// A restart happened and no byte has been read since: the wait is a
    /// seek's latency, not an underrun.
    fresh_restart: bool,
    /// The current download got a success response (reset by every restart).
    answered: bool,
    stats: Stats,
}

struct Shared {
    state: Mutex<State>,
    /// Signalled for every change either side may be waiting on.
    changed: Condvar,
    url: String,
    client: Client,
    stop: Arc<AtomicBool>,
    limits: Limits,
    started: Instant,
}

impl Shared {
    /// The URL without its query (which carries the credentials), for logs.
    fn label(&self) -> &str {
        self.url.split('?').next().unwrap_or(&self.url)
    }

    fn cancelled(&self, state: &State) -> bool {
        state.closed || self.stop.load(Ordering::Acquire)
    }

    /// Whether the downloader of `generation` has been superseded or the
    /// stream is being torn down.
    fn abandoned(&self, state: &State, generation: u64) -> bool {
        state.generation != generation || self.cancelled(state)
    }

    /// Waits until the (re)started request has been answered.
    fn wait_for_headers(&self, state: &mut MutexGuard<'_, State>) -> Result<(), Failure> {
        loop {
            match &state.phase {
                Phase::Connecting => {}
                // The server answered and the body broke before this thread
                // woke: the open succeeded, and the reads report the failure
                // after the bytes that did arrive.
                Phase::Failed(_) if state.answered => return Ok(()),
                Phase::Failed(failure) => return Err(failure.clone()),
                Phase::Streaming | Phase::Complete => return Ok(()),
            }
            if self.stop.load(Ordering::Acquire) {
                return Err(Failure::other("playback stopped"));
            }
            self.changed.wait_for(state, POLL);
        }
    }
}

/// A seekable, read-ahead reader over an HTTP resource; see the module docs.
pub struct HttpRangeReader {
    shared: Arc<Shared>,
}

impl HttpRangeReader {
    /// Starts streaming `url` and returns once the server has answered with
    /// a success status (the body keeps downloading in the background).
    ///
    /// `stop` is the playback thread's stop flag: raising it makes every
    /// blocked read, seek and download wind down within [`POLL`].
    ///
    /// # Errors
    /// The request failed, or the server answered with an error status, or
    /// `stop` was raised while waiting.
    pub fn open(url: String, client: Client, stop: Arc<AtomicBool>) -> Result<Self, String> {
        Self::open_with(url, client, stop, Limits::default())
    }

    fn open_with(
        url: String,
        client: Client,
        stop: Arc<AtomicBool>,
        limits: Limits,
    ) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                window: Window::new(0),
                pos: 0,
                generation: 0,
                phase: Phase::Connecting,
                length: None,
                ranges: Ranges::Unknown,
                tail: Tail::Off,
                content_type: None,
                closed: false,
                fresh_restart: false,
                answered: false,
                stats: Stats::default(),
            }),
            changed: Condvar::new(),
            url,
            client,
            stop,
            limits,
            started: Instant::now(),
        });
        let reader = Self {
            shared: Arc::clone(&shared),
        };
        spawn_download(&shared, 0, 0)
            .map_err(|e| format!("cannot start the HTTP download: {e}"))?;
        let mut state = shared.state.lock();
        shared
            .wait_for_headers(&mut state)
            .map_err(|failure| failure.message)?;
        drop(state);
        Ok(reader)
    }

    /// The body length to give the format probe, if any. For a transcoded
    /// stream this is the server's estimate. `None` when the length is
    /// unknown, or when the server ruled out ranges and the body is not all
    /// here yet: with a length the probe reads the end of the body (tags,
    /// the duration of an MP3), which then means waiting for all of it; and
    /// a body that long is the very case of a slow link.
    pub fn probe_length(&self) -> Option<u64> {
        let state = self.shared.state.lock();
        let all_here = matches!(state.phase, Phase::Complete);
        state
            .length
            .filter(|&len| len > 0 && (state.ranges != Ranges::No || all_here))
    }

    /// The `Content-Type` of the response, when it sent one.
    pub fn content_type(&self) -> Option<String> {
        self.shared.state.lock().content_type.clone()
    }

    /// How long the first request took to answer and to deliver its first
    /// body byte, measured from [`Self::open`]; `None` while still waiting.
    pub fn timings(&self) -> OpenTimings {
        let state = self.shared.state.lock();
        OpenTimings {
            headers: state.stats.headers,
            first_byte: state.stats.first_byte,
        }
    }

    /// Waits until `min` bytes are buffered ahead of the position (fewer
    /// when the body is shorter), the download ends or fails, the stop flag
    /// is raised, or `timeout` passes. A slow start then does not turn into a
    /// stall in the first seconds of the track.
    pub fn prebuffer(&self, min: u64, timeout: Duration) {
        let shared = &self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = shared.state.lock();
        loop {
            let buffered = state.window.end().saturating_sub(state.pos);
            let wanted = state
                .length
                .map_or(min, |len| min.min(len.saturating_sub(state.pos)));
            let running = matches!(state.phase, Phase::Connecting | Phase::Streaming);
            let left = deadline.saturating_duration_since(Instant::now());
            if buffered >= wanted || !running || shared.cancelled(&state) || left.is_zero() {
                return;
            }
            shared.changed.wait_for(&mut state, POLL.min(left));
        }
    }
}

impl Drop for HttpRangeReader {
    fn drop(&mut self) {
        let shared = &self.shared;
        let mut state = shared.state.lock();
        state.closed = true;
        shared.changed.notify_all();
        let stats = &state.stats;
        tracing::info!(
            stream = shared.label(),
            downloaded_bytes = stats.downloaded,
            headers_ms = stats.headers.map(|d| d.as_millis()),
            first_byte_ms = stats.first_byte.map(|d| d.as_millis()),
            underruns = stats.underruns,
            stalled_ms = stats.stalled.as_millis(),
            restarts = stats.restarts,
            resumes = stats.resumes,
            "HTTP stream closed"
        );
    }
}

impl Read for HttpRangeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let shared = &self.shared;
        let mut state = shared.state.lock();
        let mut waiting_since: Option<Instant> = None;
        loop {
            let (pos, end) = (state.pos, state.window.end());
            if pos < end && pos >= state.window.base {
                let n = state.window.copy_out(pos, buf);
                state.pos += n as u64;
                state.fresh_restart = false;
                let keep_from = state.pos.saturating_sub(shared.limits.max_behind);
                state.window.trim_before(keep_from);
                if let Some(since) = waiting_since {
                    state.stats.stalled += since.elapsed();
                }
                // The downloader may be paused for room.
                shared.changed.notify_all();
                return Ok(n);
            }
            let from_tail = match &state.tail {
                Tail::Ready { start, data }
                    if pos >= *start && pos - *start < data.len() as u64 =>
                {
                    let at = (pos - *start) as usize;
                    let n = buf.len().min(data.len() - at);
                    buf[..n].copy_from_slice(&data[at..at + n]);
                    Some(n)
                }
                _ => None,
            };
            if let Some(n) = from_tail {
                state.pos += n as u64;
                state.fresh_restart = false;
                return Ok(n);
            }
            if state.length.is_some_and(|len| pos >= len) {
                return Ok(0);
            }
            match &state.phase {
                Phase::Complete => return Ok(0),
                Phase::Failed(failure) => return Err(failure.to_io()),
                Phase::Connecting | Phase::Streaming => {}
            }
            if shared.cancelled(&state) {
                return Err(io::Error::other("playback stopped"));
            }
            if waiting_since.is_none() {
                waiting_since = Some(Instant::now());
                // Waiting for the end of the stream's side fetch is no
                // starvation of the audio buffer.
                if !state.fresh_restart
                    && matches!(state.phase, Phase::Streaming)
                    && !state.tail.covers(pos)
                {
                    state.stats.underruns += 1;
                    tracing::debug!(
                        stream = shared.label(),
                        position = pos,
                        underruns = state.stats.underruns,
                        "HTTP stream underrun: the decoder waits for the download"
                    );
                }
            }
            shared.changed.wait_for(&mut state, POLL);
        }
    }
}

impl Seek for HttpRangeReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let shared = &self.shared;
        let mut state = shared.state.lock();
        let target = match pos {
            SeekFrom::Start(n) => n,
            SeekFrom::Current(n) => state.pos.saturating_add_signed(n),
            SeekFrom::End(n) => match state.length {
                Some(len) if len > 0 => len.saturating_add_signed(n),
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "SeekFrom::End not supported without Content-Length",
                    ));
                }
            },
        };
        // At or past a known end there is nothing to fetch: reads there
        // find the end of the body. Like `File`, the position is the one
        // asked for, whether or not the length is known yet.
        if target == state.pos || state.length.is_some_and(|len| target >= len) {
            state.pos = target;
            shared.changed.notify_all();
            return Ok(target);
        }

        let (base, end) = (state.window.base, state.window.end());
        let running = matches!(state.phase, Phase::Connecting | Phase::Streaming);
        let reachable = if state.tail.covers(target) {
            // Served by the side fetch of the end (or, if that fails, by
            // the main download getting there).
            true
        } else if target < base {
            false
        } else if target <= end {
            true
        } else {
            // Past the buffered end: the download gets there on its own
            // when it is close, when a seek could not do better anyway (no
            // `Range` support), or when it is over and the read will find
            // the end of the body.
            matches!(state.phase, Phase::Complete)
                || (running
                    && (target - end <= shared.limits.forward_wait || state.ranges == Ranges::No))
        };
        if reachable {
            state.pos = target;
            shared.changed.notify_all();
            return Ok(target);
        }

        if target > 0 && state.ranges == Ranges::No {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the server does not support HTTP Range requests",
            ));
        }
        restart(shared, &mut state, target)?;
        Ok(target)
    }
}

/// Supersedes the running download with a new one at `target` and waits for
/// its response, so an unusable `Range` answer fails the seek itself.
fn restart(shared: &Arc<Shared>, state: &mut MutexGuard<'_, State>, target: u64) -> io::Result<()> {
    state.generation += 1;
    let generation = state.generation;
    state.window = Window::new(target);
    state.pos = target;
    state.phase = Phase::Connecting;
    state.answered = false;
    state.fresh_restart = true;
    state.stats.restarts += 1;
    if let Err(e) = spawn_download(shared, generation, target) {
        let failure = Failure::other(format!("cannot start the HTTP download: {e}"));
        state.phase = Phase::Failed(failure.clone());
        return Err(failure.to_io());
    }
    // Wakes a downloader parked for room so it sees it was superseded.
    shared.changed.notify_all();
    shared
        .wait_for_headers(state)
        .map_err(|failure| failure.to_io())
}

fn spawn_download(shared: &Arc<Shared>, generation: u64, offset: u64) -> io::Result<()> {
    let shared = Arc::clone(shared);
    std::thread::Builder::new()
        .name("aulos-http-read".into())
        .spawn(move || download(&shared, generation, offset))
        .map(|_| ())
}

/// What `stream` ended with.
enum Streamed {
    /// The whole body is buffered, or this downloader was superseded or the
    /// reader is gone: nothing more to do either way.
    Done,
    /// The body broke off; `progressed` when it delivered bytes first.
    Broke { progressed: bool, failure: Failure },
}

/// The downloader thread of one generation: requests the body at `offset`,
/// buffers it, and resumes it when it breaks off.
fn download(shared: &Arc<Shared>, generation: u64, mut offset: u64) {
    let mut announced = false;
    let mut failures = 0u32;
    loop {
        let requested = Instant::now();
        let (failure, progressed) = match request(shared, generation, offset, announced) {
            Ok(None) => return,
            Ok(Some(response)) => {
                announced = true;
                match stream(shared, generation, response, requested) {
                    Streamed::Done => return,
                    Streamed::Broke {
                        progressed,
                        failure,
                    } => (failure, progressed),
                }
            }
            // Nobody has seen a response of this generation yet: whoever
            // waits for its headers is told at once.
            Err(failure) if !announced => {
                fail(shared, generation, failure);
                return;
            }
            Err(failure) => (failure, false),
        };

        failures = if progressed { 1 } else { failures + 1 };
        let resume_at = {
            let mut state = shared.state.lock();
            if shared.abandoned(&state, generation) {
                return;
            }
            if state.ranges != Ranges::Yes || failures > MAX_RESUMES {
                drop(state);
                fail(shared, generation, failure);
                return;
            }
            state.stats.resumes += 1;
            state.window.end()
        };
        tracing::warn!(
            stream = shared.label(),
            resume_at,
            attempt = failures,
            "HTTP body broke off ({}); resuming",
            failure.message
        );
        let deadline = Instant::now() + shared.limits.resume_backoff * failures;
        let mut state = shared.state.lock();
        while !shared.abandoned(&state, generation) && Instant::now() < deadline {
            shared.changed.wait_for(&mut state, POLL);
        }
        if shared.abandoned(&state, generation) {
            return;
        }
        offset = resume_at;
    }
}

fn fail(shared: &Shared, generation: u64, failure: Failure) {
    let mut state = shared.state.lock();
    if shared.abandoned(&state, generation) {
        return;
    }
    tracing::warn!(
        stream = shared.label(),
        "HTTP stream failed: {}",
        failure.message
    );
    state.phase = Phase::Failed(failure);
    shared.changed.notify_all();
}

/// The request of `offset` (plain for 0, `Range: bytes=offset-` otherwise)
/// and its validation. With `announced == false` a success also publishes
/// what the headers say and moves the generation to `Streaming`. `Ok(None)`:
/// superseded meanwhile.
fn request(
    shared: &Arc<Shared>,
    generation: u64,
    offset: u64,
    announced: bool,
) -> Result<Option<Response>, Failure> {
    let mut builder = shared.client.get(&shared.url);
    if offset > 0 {
        builder = builder.header(RANGE, format!("bytes={offset}-"));
    }
    let response = builder.send().map_err(|e| {
        let kind = if e.is_timeout() {
            io::ErrorKind::TimedOut
        } else {
            io::ErrorKind::Other
        };
        Failure::new(kind, format!("HTTP request failed: {}", e.without_url()))
    })?;

    let status = response.status();
    let headers = response.headers();
    let accept_ranges = headers
        .get(ACCEPT_RANGES)
        .and_then(|v| v.to_str().ok())
        .map(str::to_ascii_lowercase);
    let mut ranges = match accept_ranges.as_deref() {
        Some(v) if v.contains("bytes") => Ranges::Yes,
        Some(v) if v.contains("none") => Ranges::No,
        _ => Ranges::Unknown,
    };
    let mut length = response.content_length();
    if offset > 0 {
        if status != StatusCode::PARTIAL_CONTENT {
            let mut state = shared.state.lock();
            if status == StatusCode::OK {
                state.ranges = Ranges::No;
            }
            return Err(Failure::other(format!(
                "HTTP Range request returned {status} instead of 206 Partial Content"
            )));
        }
        ranges = Ranges::Yes;
        let (start, total) = content_range(headers);
        if start != Some(offset) {
            return Err(Failure::other(format!(
                "HTTP Range response Content-Range does not start at byte {offset}"
            )));
        }
        length = total;
    } else if !status.is_success() {
        let reason = status.canonical_reason().unwrap_or("error");
        return Err(Failure::other(format!(
            "HTTP request returned an error status: {status} {reason}"
        )));
    }
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_owned())
        .filter(|v| !v.is_empty());

    let mut state = shared.state.lock();
    if shared.abandoned(&state, generation) {
        return Ok(None);
    }
    if ranges != Ranges::Unknown {
        state.ranges = ranges;
    }
    if !announced {
        if length.is_some() {
            state.length = length;
        }
        if state.content_type.is_none() {
            state.content_type = content_type;
        }
        if state.stats.headers.is_none() {
            state.stats.headers = Some(shared.started.elapsed());
        }
        state.phase = Phase::Streaming;
        state.answered = true;
        // Registered before the reader can see the response, so that a seek
        // to the end right after the open finds the fetch under way.
        if generation == 0
            && state.ranges != Ranges::No
            && let Some(len) = state.length
            && shared.limits.tail > 0
            && len >= 2 * shared.limits.tail
        {
            let start = len - shared.limits.tail;
            state.tail = Tail::Pending { start };
            let side = Arc::clone(shared);
            if std::thread::Builder::new()
                .name("aulos-http-tail".into())
                .spawn(move || fetch_tail(&side, start, len))
                .is_err()
            {
                state.tail = Tail::Off;
            }
        }
        shared.changed.notify_all();
        tracing::debug!(
            stream = shared.label(),
            offset,
            length = state.length,
            ranges = ?state.ranges,
            "HTTP response accepted"
        );
    }
    Ok(Some(response))
}

/// `bytes START-END/TOTAL` of a `206` response: the start and the total.
fn content_range(headers: &reqwest::header::HeaderMap) -> (Option<u64>, Option<u64>) {
    let range = headers
        .get(CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "));
    let start = range
        .and_then(|v| v.split_once('-'))
        .and_then(|(start, _)| start.parse().ok());
    let total = range
        .and_then(|v| v.split_once('/'))
        .and_then(|(_, total)| total.parse().ok());
    (start, total)
}

/// The side request of [`Tail`]: bytes `start..length`, validated like any
/// ranged response. Failing leaves the end to the main download.
fn fetch_tail(shared: &Shared, start: u64, length: u64) {
    let began = Instant::now();
    let fetched = read_tail(shared, start, length);
    let mut state = shared.state.lock();
    if let Err(Refused::Ignored) = fetched
        && state.ranges == Ranges::Unknown
    {
        state.ranges = Ranges::No;
    }
    state.tail = match fetched {
        Ok(data) => {
            tracing::debug!(
                stream = shared.label(),
                start,
                bytes = data.len(),
                elapsed_ms = began.elapsed().as_millis(),
                "fetched the end of the stream for the format probe"
            );
            Tail::Ready { start, data }
        }
        Err(refused) => {
            let reason = match &refused {
                Refused::Ignored => "the server ignores Range",
                Refused::Failed(reason) => reason.as_str(),
            };
            tracing::debug!(
                stream = shared.label(),
                "no side fetch of the end of the stream: {reason}"
            );
            Tail::Off
        }
    };
    shared.changed.notify_all();
}

/// Why the side request produced no tail.
enum Refused {
    /// The server answered the `Range` request with the whole body.
    Ignored,
    Failed(String),
}

fn read_tail(shared: &Shared, start: u64, length: u64) -> Result<Vec<u8>, Refused> {
    let failed = Refused::Failed;
    let mut response = shared
        .client
        .get(&shared.url)
        .header(RANGE, format!("bytes={start}-"))
        .send()
        .map_err(|e| failed(e.without_url().to_string()))?;
    let status = response.status();
    if status == StatusCode::OK {
        return Err(Refused::Ignored);
    }
    if status != StatusCode::PARTIAL_CONTENT {
        return Err(failed(format!("the server answered {status}")));
    }
    let (range_start, total) = content_range(response.headers());
    if range_start != Some(start) || total != Some(length) {
        return Err(failed("Content-Range does not match the stream".to_owned()));
    }
    let wanted = usize::try_from(length - start).map_err(|e| failed(e.to_string()))?;
    let mut data = Vec::with_capacity(wanted);
    let mut chunk = [0u8; 16 * 1024];
    while data.len() < wanted {
        if shared.cancelled(&shared.state.lock()) {
            return Err(failed("playback stopped".to_owned()));
        }
        match response.read(&mut chunk) {
            Ok(0) => {
                return Err(failed(format!(
                    "the body ended at {} of {wanted} bytes",
                    data.len()
                )));
            }
            Ok(n) => data.extend_from_slice(&chunk[..n.min(wanted - data.len())]),
            Err(e) => return Err(failed(e.to_string())),
        }
    }
    Ok(data)
}

/// Buffers the body of `response` until it ends, pausing while the reader
/// is [`Limits::max_ahead`] bytes behind.
fn stream(
    shared: &Shared,
    generation: u64,
    mut response: Response,
    requested: Instant,
) -> Streamed {
    let mut chunk = vec![0u8; CHUNK];
    let mut progressed = false;
    loop {
        {
            let mut state = shared.state.lock();
            loop {
                if shared.abandoned(&state, generation) {
                    return Streamed::Done;
                }
                let ahead = state.window.end().saturating_sub(state.pos);
                // A reader served the end of the body apart from the window
                // is no reason to buffer more of it (nor to trim its head,
                // which the format probe is about to come back to).
                let served_apart = state.pos >= state.window.end() && state.tail.covers(state.pos);
                if ahead < shared.limits.max_ahead && !served_apart {
                    break;
                }
                shared.changed.wait_for(&mut state, POLL);
            }
        }

        match response.read(&mut chunk) {
            Ok(0) => {
                let mut state = shared.state.lock();
                if shared.abandoned(&state, generation) {
                    return Streamed::Done;
                }
                let end = state.window.end();
                if let Some(len) = state.length.filter(|&len| end < len) {
                    return Streamed::Broke {
                        progressed,
                        failure: Failure::new(
                            io::ErrorKind::UnexpectedEof,
                            format!("the server ended the body at byte {end} of {len}"),
                        ),
                    };
                }
                state.length.get_or_insert(end);
                state.phase = Phase::Complete;
                shared.changed.notify_all();
                return Streamed::Done;
            }
            Ok(n) => {
                let mut state = shared.state.lock();
                if shared.abandoned(&state, generation) {
                    return Streamed::Done;
                }
                state.window.append(&chunk[..n]);
                state.stats.downloaded += n as u64;
                let keep_from = state.pos.saturating_sub(shared.limits.max_behind);
                state.window.trim_before(keep_from);
                if !progressed {
                    progressed = true;
                    let first_byte = requested.elapsed();
                    if state.stats.first_byte.is_none() {
                        state.stats.first_byte = Some(shared.started.elapsed());
                    }
                    tracing::debug!(
                        stream = shared.label(),
                        first_byte_ms = first_byte.as_millis(),
                        "HTTP body started"
                    );
                }
                shared.changed.notify_all();
            }
            Err(e) => {
                return Streamed::Broke {
                    progressed,
                    failure: Failure::new(e.kind(), format!("HTTP body read failed: {e}")),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8).collect()
    }

    /// What a test server does with the requests it gets.
    #[derive(Clone)]
    struct Script {
        body: Arc<Vec<u8>>,
        /// Answer `Range` requests with `206`; otherwise always the whole
        /// body with `Accept-Ranges: none`.
        ranges: bool,
        /// Send `Accept-Ranges` at all; without it the server leaves the
        /// matter open.
        says_ranges: bool,
        /// Bytes per write, with `delay` after each (a slow link).
        chunk: usize,
        delay: Duration,
        /// Close the response of a request for the whole body after this
        /// many body bytes, and the responses to ranged requests after
        /// `cut_ranged`.
        cut_whole: Option<usize>,
        cut_ranged: Option<usize>,
        /// Stop sending after this many bytes of a response until released.
        stall_at: Option<usize>,
    }

    impl Script {
        fn new(len: usize) -> Self {
            Self {
                body: Arc::new(pattern(len)),
                ranges: true,
                says_ranges: true,
                chunk: 16 * 1024,
                delay: Duration::ZERO,
                cut_whole: None,
                cut_ranged: None,
                stall_at: None,
            }
        }
    }

    struct TestServer {
        url: String,
        /// The start of each request's `Range`, in arrival order.
        requests: Arc<Mutex<Vec<Option<u64>>>>,
        release: Arc<AtomicBool>,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.release.store(true, Ordering::Release);
        }
    }

    fn handle(stream: TcpStream, script: &Script, server: &Handles) {
        let mut head = BufReader::new(&stream);
        let mut range = None;
        loop {
            let mut line = String::new();
            if head.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                range = value.trim().trim_end_matches('-').parse::<usize>().ok();
            }
        }
        server.requests.lock().push(range.map(|r| r as u64));
        let total = script.body.len();
        let range = range.filter(|_| script.ranges);
        let (status, offset) = match range {
            Some(offset) if offset < total => ("206 Partial Content", offset),
            Some(_) => ("416 Range Not Satisfiable", total),
            None => ("200 OK", 0),
        };
        let mut response = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: audio/test; charset=x\r\n\
             Content-Length: {}\r\n",
            total - offset,
        );
        if script.says_ranges {
            let value = if script.ranges { "bytes" } else { "none" };
            response.push_str(&format!("Accept-Ranges: {value}\r\n"));
        }
        if status.starts_with("206") {
            response.push_str(&format!(
                "Content-Range: bytes {offset}-{}/{total}\r\n",
                total - 1
            ));
        }
        response.push_str("\r\n");
        let mut out = &stream;
        if out.write_all(response.as_bytes()).is_err() {
            return;
        }
        let cut = if range.is_some() {
            script.cut_ranged
        } else {
            script.cut_whole
        };
        let mut sent = 0;
        let mut stalled = false;
        for part in script.body[offset..].chunks(script.chunk) {
            let part = match cut {
                Some(cut) => &part[..part.len().min(cut.saturating_sub(sent))],
                None => part,
            };
            if part.is_empty() || out.write_all(part).is_err() {
                return;
            }
            sent += part.len();
            if let Some(at) = script.stall_at
                && !stalled
                && sent >= at
            {
                stalled = true;
                while !server.release.load(Ordering::Acquire) {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            thread::sleep(script.delay);
        }
    }

    /// The server state shared with its connection threads.
    #[derive(Clone)]
    struct Handles {
        requests: Arc<Mutex<Vec<Option<u64>>>>,
        release: Arc<AtomicBool>,
    }

    fn serve(script: Script) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/track", listener.local_addr().unwrap());
        let shared = Handles {
            requests: Arc::new(Mutex::new(Vec::new())),
            release: Arc::new(AtomicBool::new(false)),
        };
        let server = TestServer {
            url,
            requests: Arc::clone(&shared.requests),
            release: Arc::clone(&shared.release),
        };
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let (script, shared) = (script.clone(), shared.clone());
                thread::spawn(move || handle(stream, &script, &shared));
            }
        });
        server
    }

    fn client() -> Client {
        crate::http::blocking_client()
    }

    fn open(server: &TestServer, limits: Limits) -> HttpRangeReader {
        HttpRangeReader::open_with(
            server.url.clone(),
            client(),
            Arc::new(AtomicBool::new(false)),
            limits,
        )
        .expect("opens")
    }

    /// Fast retries and no side fetch of the end of the body, which the
    /// tests of requests and seeks would otherwise have to account for.
    fn fast() -> Limits {
        Limits {
            resume_backoff: Duration::from_millis(5),
            tail: 0,
            ..Limits::default()
        }
    }

    /// A 64 KiB side fetch, and a main download that parks far from the end
    /// of a 1 MiB body, keeping little behind the reader.
    fn tail_limits() -> Limits {
        Limits {
            max_ahead: 128 * 1024,
            max_behind: 64 * 1024,
            forward_wait: 64 * 1024,
            tail: 64 * 1024,
            ..fast()
        }
    }

    fn read_exactly(reader: &mut HttpRangeReader, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        reader.read_exact(&mut out).expect("reads");
        out
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    // ---- the window ----

    #[test]
    fn window_copies_across_chunk_boundaries() {
        let data = pattern(CHUNK * 2 + 100);
        let mut window = Window::new(1000);
        window.append(&data[..10]);
        window.append(&data[10..CHUNK + 5]);
        window.append(&data[CHUNK + 5..]);
        assert_eq!(window.end(), 1000 + data.len() as u64);

        let mut out = vec![0; 300];
        let from = CHUNK - 100;
        assert_eq!(window.copy_out(1000 + from as u64, &mut out), 300);
        assert_eq!(out, data[from..from + 300]);

        let mut tail = vec![0; 500];
        let from = data.len() - 40;
        assert_eq!(window.copy_out(1000 + from as u64, &mut tail), 40);
        assert_eq!(tail[..40], data[from..]);
    }

    #[test]
    fn window_trims_whole_chunks_only() {
        let data = pattern(CHUNK * 3 + 10);
        let mut window = Window::new(0);
        window.append(&data);

        window.trim_before(CHUNK as u64 - 1);
        assert_eq!(window.base, 0, "a partly needed chunk stays");
        window.trim_before(CHUNK as u64 * 2 + 5);
        assert_eq!(window.base, CHUNK as u64 * 2);
        window.trim_before(u64::MAX);
        assert_eq!(
            window.base,
            CHUNK as u64 * 3,
            "the partial last chunk is never dropped"
        );
        assert_eq!(window.end(), data.len() as u64);

        let mut out = [0; 4];
        assert_eq!(window.copy_out(CHUNK as u64 * 3 + 2, &mut out), 4);
        assert_eq!(out, data[CHUNK * 3 + 2..CHUNK * 3 + 6]);
    }

    // ---- reading ----

    #[test]
    fn a_slow_server_blocks_the_reader_until_the_bytes_arrive() {
        let server = serve(Script {
            chunk: 8 * 1024,
            delay: Duration::from_millis(3),
            ..Script::new(200 * 1024)
        });
        let mut reader = open(&server, fast());
        assert_eq!(reader.probe_length(), Some(200 * 1024));
        assert_eq!(reader.content_type().as_deref(), Some("audio/test"));

        let mut all = Vec::new();
        reader.read_to_end(&mut all).unwrap();
        assert_eq!(all, pattern(200 * 1024));
        assert_eq!(server.requests.lock().len(), 1);
        let stats = reader.shared.state.lock();
        assert!(stats.stats.underruns > 0, "the reader outran the server");
        assert!(stats.stats.first_byte.is_some());
        assert_eq!(stats.stats.downloaded, 200 * 1024);
    }

    #[test]
    fn a_body_without_content_length_reads_to_its_end() {
        // The test server always sends a length, so use the canned kind.
        // The rest of the body waits for `go`, so the length is checked
        // while it is still unknown.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/t", listener.local_addr().unwrap());
        let (go, wait) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request);
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n\
                      3\r\nabc\r\n",
                )
                .unwrap();
            wait.recv().unwrap();
            stream.write_all(b"3\r\ndef\r\n0\r\n\r\n").unwrap();
        });
        let mut reader =
            HttpRangeReader::open_with(url, client(), Arc::new(AtomicBool::new(false)), fast())
                .unwrap();
        assert_eq!(reader.probe_length(), None, "unknown up front");
        go.send(()).unwrap();

        let mut all = Vec::new();
        reader.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"abcdef");
        assert_eq!(reader.probe_length(), Some(6), "known once the body ended");
        assert_eq!(reader.seek(SeekFrom::End(-2)).unwrap(), 4);
        assert_eq!(read_exactly(&mut reader, 2), b"ef");
    }

    #[test]
    fn a_forward_seek_past_the_body_reads_as_the_end() {
        let url = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/t", listener.local_addr().unwrap());
            thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 1024];
                let _ = stream.read(&mut request);
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n\
                          3\r\nabc\r\n0\r\n\r\n",
                    )
                    .unwrap();
            });
            url
        };
        let mut reader =
            HttpRangeReader::open_with(url, client(), Arc::new(AtomicBool::new(false)), fast())
                .unwrap();
        assert_eq!(reader.seek(SeekFrom::Start(5)).unwrap(), 5);
        let mut byte = [0];
        assert_eq!(reader.read(&mut byte).unwrap(), 0);
    }

    #[test]
    fn the_buffer_stays_within_its_bounds_on_a_long_body() {
        let limits = Limits {
            max_ahead: 128 * 1024,
            max_behind: 64 * 1024,
            ..fast()
        };
        let len = 2 * 1024 * 1024;
        let server = serve(Script::new(len));
        let mut reader = open(&server, limits);

        let mut all = Vec::with_capacity(len);
        let mut buf = vec![0; 16 * 1024];
        let most = (limits.max_ahead + limits.max_behind) as usize + 2 * CHUNK;
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            all.extend_from_slice(&buf[..n]);
            let held = reader.shared.state.lock().window.len as usize;
            assert!(held <= most, "{held} bytes held, bound {most}");
        }
        assert_eq!(all, pattern(len));
        assert_eq!(server.requests.lock().len(), 1);
    }

    #[test]
    fn prebuffer_returns_once_the_threshold_is_buffered() {
        let server = serve(Script {
            chunk: 8 * 1024,
            delay: Duration::from_millis(5),
            ..Script::new(400 * 1024)
        });
        let reader = open(&server, fast());
        reader.prebuffer(64 * 1024, Duration::from_secs(5));
        let state = reader.shared.state.lock();
        assert!(state.window.end() >= 64 * 1024);
        assert!(
            state.window.end() < 400 * 1024,
            "returned before the whole body arrived"
        );
    }

    #[test]
    fn prebuffer_gives_up_at_its_timeout_on_a_stalled_server() {
        let server = serve(Script {
            stall_at: Some(8 * 1024),
            chunk: 8 * 1024,
            ..Script::new(400 * 1024)
        });
        let reader = open(&server, fast());
        let started = Instant::now();
        reader.prebuffer(64 * 1024, Duration::from_millis(200));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(reader.shared.state.lock().window.end(), 8 * 1024);
    }

    // ---- seeking ----

    #[test]
    fn a_seek_inside_the_buffer_makes_no_request() {
        let server = serve(Script::new(300 * 1024));
        let mut reader = open(&server, fast());
        let mut all = Vec::new();
        reader.read_to_end(&mut all).unwrap();

        assert_eq!(reader.seek(SeekFrom::Start(1234)).unwrap(), 1234);
        assert_eq!(
            read_exactly(&mut reader, 100),
            pattern(300 * 1024)[1234..1334]
        );
        assert_eq!(reader.seek(SeekFrom::Current(-50)).unwrap(), 1284);
        assert_eq!(reader.seek(SeekFrom::End(-10)).unwrap(), 300 * 1024 - 10);
        assert_eq!(
            read_exactly(&mut reader, 10),
            pattern(300 * 1024)[300 * 1024 - 10..]
        );
        assert_eq!(*server.requests.lock(), vec![None]);
    }

    #[test]
    fn a_seek_just_past_the_downloaded_end_waits_for_the_download() {
        let server = serve(Script {
            chunk: 8 * 1024,
            delay: Duration::from_millis(2),
            ..Script::new(300 * 1024)
        });
        let mut reader = open(&server, fast());
        assert_eq!(
            reader.seek(SeekFrom::Start(100 * 1024)).unwrap(),
            100 * 1024
        );
        assert_eq!(
            read_exactly(&mut reader, 1000),
            pattern(300 * 1024)[100 * 1024..100 * 1024 + 1000]
        );
        assert_eq!(*server.requests.lock(), vec![None]);
    }

    #[test]
    fn a_seek_far_beyond_the_buffer_restarts_the_download_with_a_range() {
        let limits = Limits {
            max_ahead: 128 * 1024,
            forward_wait: 64 * 1024,
            ..fast()
        };
        let len = 2 * 1024 * 1024;
        let server = serve(Script::new(len));
        let mut reader = open(&server, limits);
        // The downloader parks once it is `max_ahead` ahead.
        wait_until("the download to fill its window", || {
            reader.shared.state.lock().window.len >= limits.max_ahead
        });

        let target = 1_500_000;
        assert_eq!(reader.seek(SeekFrom::Start(target)).unwrap(), target);
        assert_eq!(
            read_exactly(&mut reader, 5000),
            pattern(len)[target as usize..target as usize + 5000]
        );
        // And back to the start: outside the new window, so another request.
        assert_eq!(reader.seek(SeekFrom::Start(10)).unwrap(), 10);
        assert_eq!(read_exactly(&mut reader, 5000), pattern(len)[10..5010]);
        assert_eq!(*server.requests.lock(), vec![None, Some(target), Some(10)]);
        assert_eq!(reader.shared.state.lock().stats.restarts, 2);
    }

    #[test]
    fn the_end_of_the_stream_comes_from_a_side_request_that_leaves_the_head_alone() {
        let limits = tail_limits();
        let len = 1024 * 1024;
        let server = serve(Script::new(len));
        let mut reader = open(&server, limits);
        wait_until("the download to fill its window", || {
            reader.shared.state.lock().window.len >= limits.max_ahead
        });
        let downloaded = reader.shared.state.lock().stats.downloaded;

        // What the format probe does: the last bytes, then the last 64 KiB,
        // then back to the first.
        assert_eq!(
            reader.seek(SeekFrom::End(-160)).unwrap(),
            (len - 160) as u64
        );
        assert_eq!(read_exactly(&mut reader, 160), pattern(len)[len - 160..]);
        let start = len - 64 * 1024;
        assert_eq!(
            reader.seek(SeekFrom::Start(start as u64)).unwrap(),
            start as u64
        );
        assert_eq!(read_exactly(&mut reader, 64 * 1024), pattern(len)[start..]);
        assert_eq!(
            reader.read(&mut [0u8; 8]).unwrap(),
            0,
            "the end of the body"
        );
        // The probe takes its time over the rest; the download must not run
        // on and trim the head meanwhile.
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            reader.shared.state.lock().stats.downloaded,
            downloaded,
            "no buffering meanwhile"
        );
        // Reading the head again lets the download resume, so the count is
        // checked before.
        assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
        assert_eq!(read_exactly(&mut reader, 5000), pattern(len)[..5000]);

        assert_eq!(*server.requests.lock(), vec![None, Some(start as u64)]);
        let state = reader.shared.state.lock();
        assert_eq!(state.stats.restarts, 0, "the buffered head was kept");
        assert_eq!(state.stats.underruns, 0);
    }

    #[test]
    fn a_failed_side_request_leaves_the_end_to_a_restart() {
        let limits = tail_limits();
        let len = 1024 * 1024;
        let server = serve(Script {
            cut_ranged: Some(1000),
            ..Script::new(len)
        });
        let mut reader = open(&server, limits);
        wait_until("the side request to fail", || {
            let state = reader.shared.state.lock();
            matches!(state.tail, Tail::Off) && state.window.len >= limits.max_ahead
        });

        let target = (len - 160) as u64;
        assert_eq!(reader.seek(SeekFrom::Start(target)).unwrap(), target);
        assert_eq!(read_exactly(&mut reader, 160), pattern(len)[len - 160..]);
        assert_eq!(
            *server.requests.lock(),
            vec![None, Some((len - 64 * 1024) as u64), Some(target)]
        );
    }

    #[test]
    fn a_server_that_rules_out_ranges_gets_no_side_request_and_no_probe_length() {
        let len = 1024 * 1024;
        let server = serve(Script {
            ranges: false,
            ..Script::new(len)
        });
        let mut reader = open(&server, tail_limits());
        assert!(matches!(reader.shared.state.lock().tail, Tail::Off));
        assert_eq!(
            reader.probe_length(),
            None,
            "the probe would await the body"
        );
        read_exactly(&mut reader, 1000);
        assert_eq!(*server.requests.lock(), vec![None]);
    }

    #[test]
    fn a_server_that_ignores_ranges_without_saying_so_leaves_the_end_to_the_download() {
        let limits = Limits {
            max_behind: 2 * 1024 * 1024,
            ..tail_limits()
        };
        let len = 1024 * 1024;
        let server = serve(Script {
            ranges: false,
            says_ranges: false,
            ..Script::new(len)
        });
        let mut reader = open(&server, limits);
        assert_eq!(reader.shared.state.lock().ranges, Ranges::Unknown);
        wait_until("the side request to be refused", || {
            matches!(reader.shared.state.lock().tail, Tail::Off)
        });
        assert_eq!(reader.shared.state.lock().ranges, Ranges::No);

        assert_eq!(
            reader.seek(SeekFrom::End(-160)).unwrap(),
            (len - 160) as u64
        );
        assert_eq!(read_exactly(&mut reader, 160), pattern(len)[len - 160..]);
        assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
        assert_eq!(read_exactly(&mut reader, 5000), pattern(len)[..5000]);
        let start = (len - 64 * 1024) as u64;
        assert_eq!(*server.requests.lock(), vec![None, Some(start)]);
    }

    #[test]
    fn a_small_body_needs_no_side_request() {
        let server = serve(Script::new(100 * 1024));
        let mut reader = open(&server, tail_limits());
        assert!(matches!(reader.shared.state.lock().tail, Tail::Off));
        read_exactly(&mut reader, 1000);
        assert_eq!(*server.requests.lock(), vec![None]);
    }

    #[test]
    fn a_server_without_ranges_serves_forward_seeks_by_waiting() {
        let limits = Limits {
            max_behind: 32 * 1024,
            forward_wait: 4 * 1024,
            ..fast()
        };
        let len = 1024 * 1024;
        let server = serve(Script {
            ranges: false,
            chunk: 32 * 1024,
            delay: Duration::from_millis(1),
            ..Script::new(len)
        });
        let mut reader = open(&server, limits);

        // Far past the downloaded end, beyond `forward_wait`: no `Range`.
        assert_eq!(reader.seek(SeekFrom::Start(700_000)).unwrap(), 700_000);
        assert_eq!(
            read_exactly(&mut reader, 4000),
            pattern(len)[700_000..704_000]
        );
        assert_eq!(*server.requests.lock(), vec![None]);

        // Behind the window there is nothing to serve it from...
        let error = reader.seek(SeekFrom::Start(100_000)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        // ...except a fresh request for the whole body.
        assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
        assert_eq!(read_exactly(&mut reader, 1000), pattern(len)[..1000]);
        assert_eq!(*server.requests.lock(), vec![None, None]);
    }

    #[test]
    fn rejects_initial_error_status() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/t", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 1024];
            let _ = stream.read(&mut request);
            stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )
                .unwrap();
        });
        let error =
            HttpRangeReader::open_with(url, client(), Arc::new(AtomicBool::new(false)), fast())
                .err()
                .expect("a 404 is an error");
        assert!(error.contains("404"), "{error}");
    }

    /// A server whose first answer sends the headers of a `len`-byte body
    /// and then stalls with the connection held open, so nothing is buffered
    /// and a seek must open a ranged request; every later request gets
    /// `reply`, to check how a ranged answer is judged. Closing the first
    /// connection instead would break its body, and the download could
    /// report that before the headers were even looked at.
    fn range_reply_server(reply: &'static str, len: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/t", listener.local_addr().unwrap());
        thread::spawn(move || {
            let mut held = Vec::new();
            for (i, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 1024];
                let _ = stream.read(&mut request);
                if i == 0 {
                    let headers = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n");
                    let _ = stream.write_all(headers.as_bytes());
                    held.push(stream);
                } else {
                    let _ = stream.write_all(reply.as_bytes());
                }
            }
        });
        url
    }

    fn seek_reply(reply: &'static str) -> io::Result<u64> {
        const OFFSET: u64 = 262_144;
        let url = range_reply_server(reply, OFFSET as usize + 1);
        let mut reader = HttpRangeReader::open_with(
            url,
            client(),
            Arc::new(AtomicBool::new(false)),
            Limits {
                forward_wait: 0,
                ..fast()
            },
        )
        .unwrap();
        reader.seek(SeekFrom::Start(OFFSET))
    }

    #[test]
    fn rejects_range_response_that_ignores_range_header() {
        let error = seek_reply("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
            .unwrap_err();
        assert!(error.to_string().contains("instead of 206"), "{error}");
    }

    #[test]
    fn accepts_matching_partial_content_range() {
        assert_eq!(
            seek_reply(
                "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: 0\r\n\
                 Content-Range: bytes 262144-262144/262145\r\n\r\n"
            )
            .unwrap(),
            262_144
        );
    }

    #[test]
    fn rejects_mismatched_partial_content_range() {
        let error = seek_reply(
            "HTTP/1.1 206 Partial Content\r\nConnection: close\r\nContent-Length: 0\r\n\
             Content-Range: bytes 7-8/262145\r\n\r\n",
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("does not start at byte"),
            "{error}"
        );
    }

    // ---- failures ----

    #[test]
    fn a_body_that_breaks_off_is_resumed_with_a_range() {
        let len = 300 * 1024;
        let server = serve(Script {
            cut_whole: Some(100_000),
            ..Script::new(len)
        });
        let mut reader = open(&server, fast());
        let mut all = Vec::new();
        reader.read_to_end(&mut all).unwrap();
        assert_eq!(all, pattern(len));

        let requests = server.requests.lock().clone();
        assert_eq!(requests[0], None);
        assert_eq!(requests[1], Some(100_000), "resumed at the buffered end");
        assert_eq!(reader.shared.state.lock().stats.resumes, 1);
    }

    #[test]
    fn a_broken_body_without_range_support_fails_after_the_buffered_bytes() {
        let server = serve(Script {
            ranges: false,
            cut_whole: Some(100_000),
            ..Script::new(300 * 1024)
        });
        let mut reader = open(&server, fast());
        let mut got = 0;
        let mut buf = [0; 4096];
        let error = loop {
            match reader.read(&mut buf) {
                Ok(0) => panic!("a truncated body must not look complete"),
                Ok(n) => got += n,
                Err(e) => break e,
            }
        };
        assert_eq!(got, 100_000, "everything received is still readable");
        assert!(
            error.to_string().contains("HTTP body read failed"),
            "{error}"
        );
        assert_eq!(server.requests.lock().len(), 1, "nothing to resume with");
    }

    #[test]
    fn resuming_gives_up_after_repeated_failures() {
        let server = serve(Script {
            cut_whole: Some(10_000),
            cut_ranged: Some(0),
            ..Script::new(300 * 1024)
        });
        let mut reader = open(&server, fast());
        let mut got = 0;
        let mut buf = [0; 4096];
        let error = loop {
            match reader.read(&mut buf) {
                Ok(0) => panic!("a truncated body must not look complete"),
                Ok(n) => got += n,
                Err(e) => break e,
            }
        };
        assert_eq!(got, 10_000);
        assert!(!error.to_string().is_empty());
        assert_eq!(
            server.requests.lock().len() as u32,
            1 + MAX_RESUMES,
            "the first request and each allowed resume"
        );
        // Reads keep reporting it, and a seek retries with a fresh download.
        assert!(reader.read(&mut buf).is_err());
    }

    #[test]
    fn stop_unblocks_a_reader_waiting_for_the_download() {
        let server = serve(Script {
            stall_at: Some(64 * 1024),
            ..Script::new(1024 * 1024)
        });
        let stop = Arc::new(AtomicBool::new(false));
        let mut reader =
            HttpRangeReader::open_with(server.url.clone(), client(), Arc::clone(&stop), fast())
                .unwrap();
        read_exactly(&mut reader, 64 * 1024);

        let stopper = {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                stop.store(true, Ordering::Release);
            })
        };
        let started = Instant::now();
        let mut buf = [0; 4096];
        assert!(reader.read(&mut buf).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
        stopper.join().unwrap();
    }

    #[test]
    fn stop_unblocks_a_seek_waiting_for_the_response() {
        // Stalled far before the target: without it a fast runner buffers
        // the whole body first, and the seek lands in it without waiting.
        let server = serve(Script {
            stall_at: Some(64 * 1024),
            ..Script::new(1024 * 1024)
        });
        let stop = Arc::new(AtomicBool::new(false));
        let mut reader = HttpRangeReader::open_with(
            server.url.clone(),
            client(),
            Arc::clone(&stop),
            Limits {
                forward_wait: 0,
                ..fast()
            },
        )
        .unwrap();
        // Raised before the seek: whatever it waits on ends at once.
        stop.store(true, Ordering::Release);
        assert!(reader.seek(SeekFrom::Start(900_000)).is_err());
    }

    #[test]
    fn dropping_the_reader_releases_a_downloader_paused_for_room() {
        let limits = Limits {
            max_ahead: 128 * 1024,
            ..fast()
        };
        let server = serve(Script::new(2 * 1024 * 1024));
        let reader = open(&server, limits);
        wait_until("the window to fill", || {
            reader.shared.state.lock().window.len >= limits.max_ahead
        });

        let shared = Arc::downgrade(&reader.shared);
        drop(reader);
        // The downloader held the last other reference; it is gone (and its
        // connection with it) once it noticed.
        wait_until("the downloader to exit", || shared.upgrade().is_none());
    }
}
