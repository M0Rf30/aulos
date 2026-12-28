// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self};
use std::thread;
use std::time::Duration;
use web_time::Instant;

use parking_lot::Mutex;

use playcore::convert::db_to_linear;

use super::context::*;
use super::crossfade::*;
use super::dsd_loop::*;
use super::lookahead::*;
use super::pcm_loop::*;
use super::playback_engine::*;
use super::source::*;
use crate::player::backend::{PlaybackEvent, PlayerError};
use crate::player::gain::MAX_REPLAY_GAIN_DB;

use crate::player::eq_source::new_shared_coeffs;

fn idle_engine() -> PlaybackEngine {
    PlaybackEngine::new(new_shared_coeffs(), Arc::new(AtomicBool::new(true)))
}

/// A short mono 16-bit WAV in the temp dir; unique per `name` and process.
fn test_wav(name: &str, frames: u32) -> PathBuf {
    let path = std::env::temp_dir().join(format!("aulos-engine-{}-{name}.wav", std::process::id()));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 8_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for n in 0..frames {
        writer.write_sample((n % 100) as i16).unwrap();
    }
    writer.finalize().unwrap();
    path
}

/// Plays the FLAC of the loopback Soulseek fixture (`scripts/stream-fixture.sh` of orf)
/// through orfd: the Soulseek provider lists the peer's share, the track's stream is
/// opened, and the decoder yields frames, also after a seek past what has arrived.
///
/// Needs `ORF_FIXTURE_URL`, `ORF_FIXTURE_KEY`, `ORF_FIXTURE_USER` and `ORF_FIXTURE_FILE`.
#[test]
#[ignore = "needs the orf stream fixture (ORF_FIXTURE_*)"]
fn a_soulseek_stream_through_orfd_decodes_and_seeks() {
    use crate::config::SoulseekConfigEntry;
    use crate::library::TrackSource;
    use crate::provider::MusicProvider as _;
    use crate::provider::soulseek::SoulseekProvider;

    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let file = var("ORF_FIXTURE_FILE");
    let provider = SoulseekProvider::new(SoulseekConfigEntry {
        id: "soulseek-fixture".into(),
        name: "fixture".into(),
        url: var("ORF_FIXTURE_URL"),
        api_key: Some(var("ORF_FIXTURE_KEY")),
        api_key_in_keyring: false,
        users: vec![var("ORF_FIXTURE_USER")],
    });
    let tracks = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(provider.browse_tracks())
        .expect("the peer's share is listed");
    let track = tracks
        .iter()
        .find(|t| t.source_uri.contains(&file))
        .unwrap_or_else(|| panic!("{file} is not shared: {tracks:?}"));

    let TrackSource::HttpStream {
        url,
        format_hint,
        progressive,
        ..
    } = crate::player::resolve_track_source(track)
    else {
        panic!("a Soulseek track plays as an HTTP stream");
    };
    assert!(url.contains("/stream"), "{url}");
    let source = PlaySource::Reader {
        url,
        client: crate::http::blocking_client(),
        hint_extension: format_hint,
        progressive,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let mut decoder = source.open_decoder(&stop, false).expect("the stream opens");
    let rate = decoder.sample_rate() as usize * usize::from(decoder.channels());
    assert!(rate > 0);

    let mut buffer = vec![0.0_f32; 8192];
    let mut decoded = 0;
    while decoded < rate {
        let n = decoder.read(&mut buffer).expect("decodes");
        assert!(n > 0, "the stream ended after {decoded} samples");
        decoded += n;
    }
    // The fixture is a 440 Hz sine, so the audio is not silence.
    assert!(buffer.iter().any(|s| s.abs() > 0.01));

    decoder.seek(10.0).expect("seeks past the start");
    let n = decoder.read(&mut buffer).expect("decodes after the seek");
    assert!(n > 0);
}

#[test]
fn a_claimed_look_ahead_can_be_handed_back_without_deadlock() {
    // The crossfade abandons by calling `requeue_next`, which locks the
    // slot `claim_next` just emptied; that must work on the same thread.
    let path = test_wav("requeue", 800);
    let engine = idle_engine();
    let ctx = engine.context();
    *ctx.next_track.lock() = Some(PendingTrack {
        source: PendingSource::Lazy(PlaySource::LocalFile(path.clone())),
        replay_gain_db: Some(-6.0),
        token: 7,
        retry: None,
    });

    let pending = claim_next(&ctx).expect("slot holds the track");
    assert!(ctx.next_track.try_lock().is_some_and(|slot| slot.is_none()));
    let claimed = open_pending(pending, &ctx.stop_flag, true).expect("opens");
    assert_eq!(claimed.token, 7);
    requeue_next(claimed, true, &ctx);

    let slot = ctx.next_track.lock();
    let requeued = slot.as_ref().expect("handed back");
    assert_eq!(requeued.token, 7, "the track keeps its identity");
    assert!(matches!(requeued.source, PendingSource::Opened(_)));
    let db = requeued.replay_gain_db.expect("gain kept");
    assert!((db + 6.0).abs() < 0.01, "{db}");
    drop(slot);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_failed_look_ahead_open_is_left_for_the_track_end_to_report() {
    let engine = idle_engine();
    let ctx = engine.context();
    let error = PlayerError("file vanished".into());

    requeue_failure(&error, &ctx);
    let pending = claim_next(&ctx).expect("failure left in the slot");
    let reported = open_pending(pending, &ctx.stop_flag, true)
        .err()
        .expect("fails again");
    assert_eq!(
        next_track_failure(&reported),
        "Cannot play the next track: file vanished"
    );

    // A look-ahead the controlling side queued meanwhile wins.
    let queued = test_wav("kept", 80);
    *ctx.next_track.lock() = Some(PendingTrack {
        source: PendingSource::Lazy(PlaySource::LocalFile(queued.clone())),
        replay_gain_db: None,
        token: 1,
        retry: None,
    });
    requeue_failure(&error, &ctx);
    let slot = ctx.next_track.lock();
    assert!(matches!(
        slot.as_ref().map(|p| &p.source),
        Some(PendingSource::Lazy(_))
    ));
    drop(slot);
    let _ = std::fs::remove_file(queued);
}

#[test]
fn a_stopped_thread_leaves_the_look_ahead_alone() {
    let engine = idle_engine();
    let ctx = engine.context();
    ctx.stop_flag.store(true, Ordering::Release);

    requeue_failure(&PlayerError("late".into()), &ctx);
    assert!(ctx.next_track.lock().is_none());

    *ctx.next_track.lock() = Some(PendingTrack {
        source: PendingSource::Failed("the successor's".into()),
        replay_gain_db: None,
        token: 7,
        retry: None,
    });
    assert!(claim_next(&ctx).is_none());
    assert_eq!(ctx.next_track.lock().as_ref().map(|p| p.token), Some(7));
}

#[test]
fn opening_a_missing_look_ahead_file_fails() {
    let engine = idle_engine();
    let ctx = engine.context();
    let pending = PendingTrack {
        source: PendingSource::Lazy(PlaySource::LocalFile(
            std::env::temp_dir().join("aulos-engine-does-not-exist.wav"),
        )),
        replay_gain_db: None,
        token: 1,
        retry: None,
    };
    assert!(open_pending(pending, &ctx.stop_flag, true).is_err());
}

/// Serves `body` once per connection as `200 OK`, on a loopback port.
fn serve_bytes(body: Vec<u8>) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/rest/stream?id=1", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0; 2048];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: audio/wav\r\n\
                     Content-Length: {}\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    url
}

fn reader_source(url: String) -> PlaySource {
    PlaySource::Reader {
        url,
        client: crate::http::blocking_client(),
        hint_extension: None,
        progressive: false,
    }
}

fn slot_source(engine: &PlaybackEngine) -> Option<&'static str> {
    engine.next_track.lock().as_ref().map(|p| match p.source {
        PendingSource::Lazy(_) => "lazy",
        PendingSource::Opening(_) => "opening",
        PendingSource::Opened(_) => "opened",
        PendingSource::Failed(_) => "failed",
    })
}

#[test]
fn the_pre_open_starts_a_fixed_lead_before_the_end() {
    assert!(!pre_open_due(Some(PRE_OPEN_LEAD_SECS + 1.0), 0.0));
    assert!(pre_open_due(Some(PRE_OPEN_LEAD_SECS), 0.0));
    assert!(pre_open_due(Some(3.0), 0.0));
    assert!(pre_open_due(Some(-1.0), 0.0), "past the reported length");
    // A track of unknown length has no telling end: open now.
    assert!(pre_open_due(None, 0.0));
}

#[test]
fn a_long_crossfade_moves_the_pre_open_earlier() {
    // The crossfade claims the look-ahead 30 s out; the open needs room.
    let lead = pre_open_lead_secs(30.0);
    assert_eq!(lead, 30.0 + PRE_OPEN_CROSSFADE_MARGIN_SECS);
    assert!(!pre_open_due(Some(lead + 1.0), 30.0));
    assert!(pre_open_due(Some(lead), 30.0));
    // A short one changes nothing.
    assert_eq!(pre_open_lead_secs(2.0), PRE_OPEN_LEAD_SECS);
}

#[test]
fn a_streamed_look_ahead_opens_when_the_current_track_nears_its_end() {
    let path = test_wav("preopen", 8_000);
    let body = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let engine = idle_engine();
    let ctx = engine.context();

    engine.queue_next(reader_source(serve_bytes(body)), Some(-3.0), 1);
    assert_eq!(slot_source(&engine), Some("lazy"), "no idle connection yet");
    assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

    start_pending_open(&ctx, Some(PRE_OPEN_LEAD_SECS + 60.0));
    assert_eq!(slot_source(&engine), Some("lazy"));
    assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

    start_pending_open(&ctx, Some(PRE_OPEN_LEAD_SECS - 1.0));
    assert_eq!(slot_source(&engine), Some("opening"));
    assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));

    // The claim hands over the decoder the helper opened, whole.
    let pending = claim_next(&ctx).expect("still queued");
    let claimed = open_pending(pending, &ctx.stop_flag, true).expect("opens");
    assert_eq!(claimed.decoder.duration(), Some(1.0));
    assert!((claimed.gain - replay_gain_linear(Some(-3.0))).abs() < 1e-6);
    assert_eq!(claimed.token, 1);
    assert!(
        claimed.retry.is_some(),
        "a stream can be reopened if it drops"
    );
}

#[test]
fn a_failed_early_open_is_reported_at_the_claim() {
    let engine = idle_engine();
    let ctx = engine.context();
    // Nothing listens on port 1: the connect is refused at once.
    engine.queue_next(
        reader_source("http://127.0.0.1:1/rest/stream".into()),
        None,
        1,
    );
    start_pending_open(&ctx, None);
    assert_eq!(slot_source(&engine), Some("opening"));

    let pending = claim_next(&ctx).expect("still queued");
    let error = open_pending(pending, &ctx.stop_flag, true)
        .err()
        .expect("the open failed");
    assert!(!next_track_failure(&error).is_empty());
    assert!(next_track_failure(&error).starts_with("Cannot play the next track: "));
}

#[test]
fn a_local_look_ahead_is_never_opened_early() {
    let path = test_wav("local-lazy", 800);
    let engine = idle_engine();
    let ctx = engine.context();
    engine.queue_next(PlaySource::LocalFile(path.clone()), None, 1);
    assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));
    start_pending_open(&ctx, None);
    assert_eq!(slot_source(&engine), Some("lazy"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn requeueing_or_clearing_discards_a_pending_early_open() {
    let engine = idle_engine();
    let ctx = engine.context();
    engine.queue_next(reader_source("http://127.0.0.1:1/a".into()), None, 1);
    start_pending_open(&ctx, None);
    assert_eq!(slot_source(&engine), Some("opening"));

    // A new prediction replaces it, and the waiting flag follows it.
    engine.queue_next(reader_source("http://127.0.0.1:1/b".into()), None, 2);
    assert_eq!(slot_source(&engine), Some("lazy"));
    assert!(ctx.status.preopen_waiting.load(Ordering::Acquire));

    engine.clear_next();
    assert_eq!(slot_source(&engine), None);
    assert!(!ctx.status.preopen_waiting.load(Ordering::Acquire));
    start_pending_open(&ctx, None);
    assert_eq!(slot_source(&engine), None);
}

#[test]
fn replay_gain_is_validated_and_clamped() {
    assert_eq!(replay_gain_linear(None), 1.0);
    assert_eq!(replay_gain_linear(Some(f32::NAN)), 1.0);
    assert_eq!(replay_gain_linear(Some(f32::INFINITY)), 1.0);
    assert_eq!(replay_gain_linear(Some(f32::NEG_INFINITY)), 1.0);
    assert!((replay_gain_linear(Some(-6.0206)) - 0.5).abs() < 1e-3);
    let max = db_to_linear(MAX_REPLAY_GAIN_DB);
    assert_eq!(replay_gain_linear(Some(1.0e30)), max);
    assert_eq!(
        replay_gain_linear(Some(-1.0e30)),
        db_to_linear(-MAX_REPLAY_GAIN_DB)
    );
    assert!(replay_gain_linear(Some(MAX_REPLAY_GAIN_DB)) <= max);
}

#[test]
fn icy_title_survives_empty_metadata_blocks() {
    let slot = Mutex::new(None);
    let title = |raw: &str| raw.parse::<icy_metadata::IcyMetadata>().unwrap();

    record_icy_title(&slot, Some(&title("StreamTitle='Artist - Song';")));
    assert_eq!(slot.lock().as_deref(), Some("Artist - Song"));

    record_icy_title(&slot, None);
    record_icy_title(&slot, Some(&title("StreamUrl='http://x';")));
    assert_eq!(slot.lock().as_deref(), Some("Artist - Song"));

    record_icy_title(&slot, Some(&title("StreamTitle='Next';")));
    assert_eq!(slot.lock().as_deref(), Some("Next"));
}

/// A thread standing in for a playback thread stuck on a network read
/// until `release` fires.
fn stalled_thread() -> (thread::JoinHandle<()>, mpsc::Sender<()>) {
    let (release, blocked) = mpsc::channel::<()>();
    let handle = thread::spawn(move || {
        let _ = blocked.recv();
    });
    (handle, release)
}

#[test]
fn stop_does_not_wait_for_a_stalled_playback_thread() {
    let mut engine = idle_engine();
    let (handle, release) = stalled_thread();
    engine.thread = Some(handle);

    let started = Instant::now();
    engine.stop();
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(engine.retiring.len(), 1, "left to be joined later");
    assert!(engine.thread.is_none());

    // A later stop keeps tracking it until it ends, then forgets it.
    engine.stop();
    assert_eq!(engine.retiring.len(), 1);
    release.send(()).unwrap();
    while !engine.retiring[0].is_finished() {
        thread::sleep(Duration::from_millis(5));
    }
    engine.stop();
    assert!(engine.retiring.is_empty());
}

#[test]
fn join_bounded_gives_up_on_a_stalled_thread() {
    let (stalled, release) = stalled_thread();
    let finished = thread::spawn(|| {});
    let started = Instant::now();
    join_bounded(vec![finished, stalled], Duration::from_millis(100));
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(100), "{waited:?}");
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    release.send(()).unwrap();
}

#[test]
fn blend_chunk_keeps_the_outgoing_samples_the_incoming_track_cannot_cover() {
    let mut cur = [1.0, 1.0, 1.0, 1.0, 1.0];
    blend_chunk(&mut cur, &[2.0, 2.0], 0.5, 0.25, 0.75);
    assert_eq!(cur, [1.0, 1.0, 0.75, 0.75, 0.75]);

    let mut cur = [1.0, 1.0];
    blend_chunk(&mut cur, &[2.0, 4.0], 0.5, 0.25, 0.75);
    assert_eq!(cur, [1.0, 1.5]);
}

#[test]
fn dop_write_stalls_must_be_consecutive() {
    let mut stalls = WriteStalls::default();
    for _ in 0..MAX_DOP_WRITE_TIMEOUTS - 1 {
        assert!(!stalls.record_timeout());
    }
    stalls.reset();
    for _ in 0..MAX_DOP_WRITE_TIMEOUTS - 1 {
        assert!(!stalls.record_timeout());
    }
    assert!(stalls.record_timeout());
}

#[test]
fn output_failure_is_reported_and_is_not_a_finished_track() {
    let engine = idle_engine();
    engine.status.probing.store(true, Ordering::Release);
    engine.context().report_failure("device lost");

    assert!(
        !engine.status.probing.load(Ordering::Acquire),
        "a failed open must not read as still opening"
    );
    assert_eq!(
        engine.poll_event(),
        Some(PlaybackEvent::Failed("device lost".into())),
        "a failure is its own event, never an end that advances the queue"
    );
    assert_eq!(engine.poll_event(), None, "the message is handed out once");
    assert!(
        engine.context().events.is_terminal(),
        "the thread end still sees the failure after it was taken"
    );
}

#[test]
fn a_seek_before_the_source_is_open_is_the_position_even_if_it_never_opens() {
    let mut engine = idle_engine();
    let (tx, _rx) = std::sync::mpsc::channel();
    engine.command_tx = Some(tx);
    engine.status.reset_for_play();
    let resume = Duration::from_secs(40);
    engine.seek(resume).expect("seek while opening");
    assert_eq!(engine.position(), resume);

    engine.context().report_failure("offline");
    assert_eq!(engine.position(), resume, "the resume point survives");
}

#[test]
fn rebuild_budget_allows_a_few_reopens_in_a_row() {
    let mut budget = RebuildBudget::new();
    for _ in 0..MAX_OUTPUT_REBUILDS {
        assert!(budget.take());
    }
    assert!(!budget.take());
}

#[test]
fn a_thread_told_to_stop_reports_no_failure() {
    let engine = idle_engine();
    let ctx = engine.context();
    ctx.stop_flag.store(true, Ordering::Release);
    ctx.report_failure("write failed during teardown");
    ctx.events.ended();

    assert_eq!(engine.poll_event(), None);
    assert!(!ctx.events.is_terminal());
}

#[test]
fn events_come_out_in_order_and_only_for_the_current_play() {
    let mut engine = idle_engine();
    let ctx = engine.context();
    ctx.events.advanced(4);
    ctx.events.advanced(5);
    ctx.events.ended();
    assert_eq!(
        engine.poll_event(),
        Some(PlaybackEvent::Advanced { token: 4 })
    );
    assert_eq!(
        engine.poll_event(),
        Some(PlaybackEvent::Advanced { token: 5 })
    );
    assert_eq!(engine.poll_event(), Some(PlaybackEvent::Ended));
    assert_eq!(engine.poll_event(), None);

    // What a thread of an earlier play sends after a new play started is
    // stale: its boundary is not this track's.
    let stale = engine.context();
    engine.generation += 1; // what a new `play` does
    stale.events.advanced(9);
    stale.events.ended();
    assert_eq!(engine.poll_event(), None);
    engine.context().events.advanced(10);
    assert_eq!(
        engine.poll_event(),
        Some(PlaybackEvent::Advanced { token: 10 })
    );
}

#[test]
fn stopping_discards_events_nobody_collected() {
    let mut engine = idle_engine();
    engine.context().events.advanced(1);
    engine.stop();
    assert_eq!(engine.poll_event(), None);
}

#[test]
fn a_chunk_is_a_whole_number_of_frames() {
    for channels in [1usize, 2, 3, 6, 8] {
        let len = chunk_len(channels);
        assert_eq!(len % channels, 0, "{channels} channels");
        assert!(len > BUFFER_SIZE - channels);
    }
}
