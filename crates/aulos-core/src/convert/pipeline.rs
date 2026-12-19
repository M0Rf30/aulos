// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The conversion of one job: which files to read, what to do with each, and
//! how the results reach the output folder.
//!
//! The pieces live in their own modules: `source_audio` (decoding),
//! `transcode` (one pass of audio to an encoder), `output` (names, `.part`
//! files, the existing-file policy), `tagging` (tags and loudness tags) and
//! `cue_split` (a sheet's tracks, in parallel). This is the glue.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use tagcore::Metadata;

use super::dsp::{LoudnessMeter, replaygain_db};
use super::fs;
use super::naming::NameFields;
use super::output::{Committed, CreatedDirs, Pending, Planned};
use super::report::{JobWarning, WarningKind};
use super::settings::GainMode;
use super::source::CueSource;
use super::source_audio::Facts;
use super::tagging::{self, GainTags};
use super::transcode::{self, Ctl, Pass, Window};
use super::{ConvertError, ConvertJob, JobKind, JobSettings, cue_split, output};

/// What a finished job produced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// Total size of the files written.
    pub bytes: u64,
    /// The files written.
    pub outputs: Vec<PathBuf>,
    /// Outputs left alone because the file existed (policy: skip).
    pub skipped: u32,
    pub warnings: Vec<JobWarning>,
}

/// A running job's state, shared by its worker threads.
pub(super) struct Ctx<'a> {
    pub job: &'a ConvertJob,
    pub settings: &'a JobSettings,
    pub dirs: CreatedDirs,
    seq: AtomicU32,
    bytes: AtomicU64,
    skipped: AtomicU32,
    outputs: Mutex<Vec<PathBuf>>,
    warnings: Mutex<Vec<JobWarning>>,
}

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl<'a> Ctx<'a> {
    fn new(job: &'a ConvertJob) -> Self {
        Self {
            job,
            settings: job
                .settings
                .as_ref()
                .expect("pipeline::run called on a job without settings (not yet started)"),
            dirs: CreatedDirs::default(),
            seq: AtomicU32::new(0),
            bytes: AtomicU64::new(0),
            skipped: AtomicU32::new(0),
            outputs: Mutex::new(Vec::new()),
            warnings: Mutex::new(Vec::new()),
        }
    }

    pub fn ctl(&self) -> Ctl<'_> {
        Ctl {
            cancel: &self.job.cancel,
            pause: &self.job.pause,
        }
    }

    pub fn next_seq(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    pub fn warn(&self, track: Option<u32>, kind: WarningKind) {
        locked(&self.warnings).push(JobWarning { track, kind });
    }

    pub fn skipped(&self) {
        self.skipped.fetch_add(1, Ordering::Relaxed);
    }

    /// Sets the job's overall progress (permille).
    pub fn set_progress(&self, permille: u32) {
        self.job
            .progress
            .store(permille.min(1000), Ordering::Relaxed);
    }

    /// Deletes what the job has written so far (a failed all-or-nothing job).
    pub fn remove_outputs(&self) {
        for path in locked(&self.outputs).drain(..) {
            let _ = fs::remove_file(&path);
        }
    }

    fn finish(self) -> Output {
        let mut warnings = self.warnings.into_inner().unwrap_or_default();
        warnings.sort_by_key(|w| w.track);
        Output {
            bytes: self.bytes.into_inner(),
            outputs: self.outputs.into_inner().unwrap_or_default(),
            skipped: self.skipped.into_inner(),
            warnings,
        }
    }
}

/// Runs `job` to completion: decodes, optionally mixes channels and
/// resamples, encodes, and tags the output(s). Checks `job.cancel` between
/// chunks of audio.
///
/// Every output is encoded into a hidden file beside its final place and tagged
/// there; it only gets its real name once complete, so nothing partial or
/// untagged is ever visible. On cancellation or an error nothing is left
/// behind: not the partial files, not the finished tracks of a CUE sheet
/// (which is written all or nothing), not the folders made for them.
///
/// # Errors
/// [`ConvertError::Cancelled`], or what made the job fail.
pub fn run(job: &ConvertJob) -> Result<Output, ConvertError> {
    let ctx = Ctx::new(job);
    if let Some(requested) = ctx.settings.target_rate {
        let used = ctx.settings.format.resolve_rate(requested);
        if used != requested {
            ctx.warn(None, WarningKind::RateChanged { requested, used });
        }
    }
    let result = match job.kind {
        JobKind::Convert => convert_file(&ctx, &job.source, 0, 1000),
        JobKind::CueSplit if ctx.settings.split_cue => cue_split::run(&ctx),
        JobKind::CueSplit => convert_whole_sheet(&ctx),
    };
    match result {
        Ok(()) => Ok(ctx.finish()),
        Err(e) => {
            ctx.remove_outputs();
            ctx.dirs.remove_empty();
            Err(e)
        }
    }
}

/// Splitting is off: the sheet is a pointer to the audio it describes, which
/// is converted whole (each file of a multi-file sheet in turn).
fn convert_whole_sheet(ctx: &Ctx<'_>) -> Result<(), ConvertError> {
    let cue = CueSource::load(&ctx.job.source)?;
    let count = u32::try_from(cue.audio.len()).unwrap_or(u32::MAX).max(1);
    for (i, audio) in cue.audio.iter().enumerate() {
        let i = i as u32;
        convert_file(ctx, audio, 1000 * i / count, 1000 * (i + 1) / count)?;
    }
    Ok(())
}

/// Converts the whole of `source` to one output named by the job's file name
/// pattern. Progress goes from `from` to `to` permille of the job's.
fn convert_file(ctx: &Ctx<'_>, source: &Path, from: u32, to: u32) -> Result<(), ConvertError> {
    let settings = ctx.settings;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("track")
        .to_owned();
    let mut source_tags = tagging::read_source_tags(source);
    let fields = NameFields::from_tags(source_tags.as_ref(), &stem);
    let gain = source_tags.as_ref().map(GainTags::read).unwrap_or_default();
    let tags = if settings.copy_tags {
        source_tags.take().map(|mut tags| {
            tagging::apply_cover_mode(&mut tags, settings.options.cover);
            tags
        })
    } else {
        None
    };
    let unit = Unit {
        source,
        window: Window::WHOLE,
        facts: Facts::probe(source),
        fields,
        tags,
        track: None,
        seq: ctx.next_seq(),
        source_gain: gain,
        prefer_album: false,
    };
    let progress = |p: u32| ctx.set_progress(from + (to - from) * p / 1000);
    if let Some(done) = encode(ctx, &unit, &progress)? {
        finalize(ctx, done)?;
    }
    Ok(())
}

/// One output to produce: a file, or a slice of one.
pub(super) struct Unit<'a> {
    pub source: &'a Path,
    pub window: Window,
    pub facts: Facts,
    pub fields: NameFields,
    /// The tags to write (`None`: none, unless the job adds loudness tags).
    pub tags: Option<Metadata>,
    /// The CUE track (1-based; 0 for the hidden one) the warnings concern.
    pub track: Option<u32>,
    pub seq: u32,
    /// The loudness tags the source carries.
    pub source_gain: GainTags,
    /// Prefer the album's gain over the track's when applying ReplayGain.
    pub prefer_album: bool,
}

/// An output encoded into its `.part` file, waiting for its tags and name.
pub(super) struct Done {
    pub pending: Pending,
    pub tags: Option<Metadata>,
    pub track: Option<u32>,
    /// What [`GainMode::Scan`] measured.
    pub measured: Option<Measured>,
}

pub(super) struct Measured {
    pub meter: LoudnessMeter,
    pub gain: GainTags,
}

/// Encodes `unit` into a `.part` file. `None` when the policy leaves an
/// existing file alone.
pub(super) fn encode(
    ctx: &Ctx<'_>,
    unit: &Unit<'_>,
    progress: &dyn Fn(u32),
) -> Result<Option<Done>, ConvertError> {
    let settings = ctx.settings;
    let options = &settings.options;
    let pending = match output::plan(settings, &unit.fields, ctx.job.id, unit.seq, &ctx.dirs)? {
        Planned::Write(pending) => pending,
        Planned::Skip(existing) => {
            tracing::debug!(
                "not converting {}: {} exists",
                unit.source.display(),
                existing.display()
            );
            ctx.skipped();
            progress(1000);
            return Ok(None);
        }
    };
    let ctl = ctx.ctl();
    let pass = |gain_db: f64, limit: bool, measure: bool| Pass {
        source: unit.source,
        window: unit.window,
        facts: unit.facts,
        settings,
        gain_db,
        limit,
        measure,
    };

    let mut gain_db = 0.0;
    let mut limit = options.limiter;
    let mut measure = false;
    let mut first_pass_share = 0;
    match options.gain {
        GainMode::Keep => {}
        GainMode::Apply => match unit.source_gain.choose(unit.prefer_album) {
            Some((db, peak)) => {
                gain_db = peak.map_or(db, |p| db.min(tagging::headroom_db(p)));
                limit |= peak.is_none();
            }
            None => ctx.warn(unit.track, WarningKind::NoReplayGain),
        },
        GainMode::Scan => measure = true,
        GainMode::Normalize => {
            // Measure first, then scale to the target.
            let first = transcode::run(ctl, &pass(0.0, false, true), None, &|p| progress(p / 2))?;
            if let Some(lufs) = first
                .meter
                .as_ref()
                .and_then(LoudnessMeter::integrated_lufs)
            {
                gain_db = (f64::from(options.target_lufs) - lufs).clamp(-60.0, 40.0);
            }
            limit = true;
            first_pass_share = 500;
        }
    }

    let outcome = transcode::run(
        ctl,
        &pass(gain_db, limit, measure),
        Some(pending.part()),
        &|p| progress(first_pass_share + p * (1000 - first_pass_share) / 1000),
    )?;
    for kind in outcome.warnings {
        ctx.warn(unit.track, kind);
    }

    let mut tags = unit.tags.clone();
    let mut measured = None;
    match options.gain {
        GainMode::Keep => {
            if let Some(tags) = &mut tags {
                tagging::translate_gain_tags(tags, settings.format);
            }
        }
        GainMode::Apply | GainMode::Normalize => {
            if let Some(tags) = &mut tags {
                tagging::clear_gain_tags(tags);
            }
        }
        GainMode::Scan => {
            if let Some(meter) = outcome.meter {
                let peak = f64::from(outcome.peak.peak).max(meter.true_peak());
                let gain = GainTags {
                    track_gain: meter.integrated_lufs().map(replaygain_db),
                    track_peak: Some(peak),
                    ..GainTags::default()
                };
                tagging::set_gain_tags(
                    tags.get_or_insert_with(Metadata::new),
                    settings.format,
                    &gain,
                );
                measured = Some(Measured { meter, gain });
            }
        }
    }
    Ok(Some(Done {
        pending,
        tags,
        track: unit.track,
        measured,
    }))
}

/// Tags the encoded file, gives it its name and hands it to the platform.
pub(super) fn finalize(ctx: &Ctx<'_>, done: Done) -> Result<(), ConvertError> {
    if let Some(tags) = &done.tags
        && let Err(reason) = tagging::write_output_tags(done.pending.part(), tags)
    {
        tracing::warn!("couldn't tag the output: {reason}");
        ctx.warn(done.track, WarningKind::TagsNotWritten { reason });
    }
    let bytes = done.pending.len();
    match done.pending.commit()? {
        Committed::Skipped => ctx.skipped(),
        Committed::Written(path) => {
            ctx.bytes.fetch_add(bytes, Ordering::Relaxed);
            locked(&ctx.outputs).push(path.clone());
            deliver(ctx, &path)?;
        }
    }
    Ok(())
}

/// Hands the finished `path` to the platform's output staging (see
/// [`super::OutputStaging`]), if there is one; its failure fails the job.
fn deliver(ctx: &Ctx<'_>, path: &Path) -> Result<(), ConvertError> {
    let Some(staging) = super::STAGING.get() else {
        return Ok(());
    };
    staging
        .deliver(&ctx.settings.out_dir, path)
        .map_err(|reason| ConvertError::Io(std::io::Error::other(reason)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::source_audio::{OpenOptions, SourceAudio};
    use crate::convert::{encoder, naming};
    use crate::library::tags as track_tags;
    use std::f32::consts::TAU;
    use tagcore::file::{self as tag_file, WriteOptions};
    use tagcore::{ImageType, keys};

    /// Writes a mono 44.1kHz sine WAV of `num_frames` samples (no tags —
    /// used only by tests that don't care about tag round-tripping).
    fn write_test_wav_frames(path: &Path, num_frames: u32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..num_frames {
            let s = (TAU * 440.0 * i as f32 / 44_100.0).sin();
            writer
                .write_sample((s * f32::from(i16::MAX)) as i16)
                .unwrap();
        }
        writer.finalize().unwrap();
    }

    /// One second of `write_test_wav_frames`, used by tests that don't care
    /// about the exact clip length or about tags.
    fn write_test_wav(path: &Path) {
        write_test_wav_frames(path, 44_100);
    }

    /// Tags `path` through `tagcore`, as a real tagged source file would be.
    fn tag_source(path: &Path, fields: &[(&str, &str)], picture: Option<tagcore::CoverImage>) {
        let mut tags = Metadata::new();
        for (k, v) in fields {
            tags.set(k, *v);
        }
        tags.images.extend(picture);
        tag_file::save(path, &tags, &WriteOptions::default(), false).expect("tag source fixture");
    }

    /// Writes a mono 44.1kHz sine FLAC of `num_frames` samples, untagged.
    fn write_test_flac_frames(path: &Path, num_frames: u32) {
        let mut sink = encoder::create_sink(&encoder::SinkSpec {
            format: encoder::OutputFormat::Flac,
            path,
            channels: 1,
            sample_rate: 44_100,
            input_rate: 44_100,
            source_bits: Some(16),
            flac: encoder::FlacOptions::default(),
            lossy: encoder::LossyOptions::default(),
            dither: false,
            ffmpeg: None,
        })
        .unwrap();
        let samples: Vec<f32> = (0..num_frames)
            .map(|i| (TAU * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        sink.write(&samples).unwrap();
        sink.finish().unwrap();
    }

    /// One second of `write_test_flac_frames`.
    fn write_test_flac(path: &Path) {
        write_test_flac_frames(path, 44_100);
    }

    #[test]
    fn run_converts_and_copies_tags_end_to_end() {
        let dir = std::env::temp_dir().join(format!("aulos-pipeline-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.flac");
        write_test_flac(&source);
        tag_source(
            &source,
            &[
                (keys::TITLE, "Pipeline Test Track"),
                (
                    keys::MUSICBRAINZ_ALBUMID,
                    "11111111-2222-3333-4444-555555555555",
                ),
                (keys::REPLAYGAIN_TRACK_GAIN, "-6.50 dB"),
            ],
            None,
        );

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Flac,
            None,
            out_dir.clone(),
        ));

        run(&job).expect("conversion job should succeed");

        let out_path = out_dir.join("source.flac");
        assert!(out_path.exists(), "expected {out_path:?} to exist");

        let probed = track_tags::probe(&out_path, false).expect("probe should succeed");
        assert!(
            (probed.properties.duration.as_secs_f64() - 1.0).abs() < 0.05,
            "expected ~1s, got {:?}",
            probed.properties.duration
        );
        assert_eq!(probed.tags.title.as_deref(), Some("Pipeline Test Track"));
        let out_tags = tag_file::load(&out_path).expect("tag read").metadata;
        assert_eq!(
            out_tags.get(keys::MUSICBRAINZ_ALBUMID),
            Some("11111111-2222-3333-4444-555555555555"),
            "MBIDs should survive conversion"
        );
        assert_eq!(out_tags.get(keys::REPLAYGAIN_TRACK_GAIN), Some("-6.50 dB"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_copies_date_and_cover_art_end_to_end() {
        let dir =
            std::env::temp_dir().join(format!("aulos-pipeline-art-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.flac");
        write_test_flac(&source);

        // Tag the source with exactly the fields `shared_tags` is
        // responsible for carrying over: release date and a front-cover
        // picture (title/artist/track number are deliberately left unset,
        // since those come from elsewhere for CUE tracks and shouldn't be
        // conflated with the shared fields this test exercises).
        let cover_bytes = vec![0xFFu8, 0xD8, 0xFF, 0xD9]; // minimal fake JPEG payload
        let picture = tagcore::CoverImage::new(
            cover_bytes.clone(),
            "image/jpeg",
            ImageType::Front,
            String::new(),
        );
        tag_source(&source, &[(keys::DATE, "2024")], Some(picture));

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Flac,
            None,
            out_dir.clone(),
        ));
        run(&job).expect("conversion job should succeed");

        let probed =
            track_tags::probe(&out_dir.join("source.flac"), true).expect("probe should succeed");
        assert_eq!(
            probed.tags.date.as_deref(),
            Some("2024"),
            "release date should carry over"
        );
        assert_eq!(
            probed.tags.pictures.len(),
            1,
            "expected exactly one carried-over picture"
        );
        assert_eq!(
            probed.tags.pictures[0].data, cover_bytes,
            "cover art bytes should be preserved"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cancelled_conversion_leaves_no_output_file() {
        let dir =
            std::env::temp_dir().join(format!("aulos-pipeline-cancel-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.wav");
        write_test_wav(&source);

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Wav16,
            None,
            out_dir.clone(),
        ));
        job.cancel();
        let result = run(&job);
        assert!(
            matches!(result, Err(ConvertError::Cancelled)),
            "expected Cancelled, got {result:?}"
        );

        let entries: Vec<_> = std::fs::read_dir(&out_dir)
            .map(|rd| rd.filter_map(|e| e.ok()).collect())
            .unwrap_or_default();
        assert!(
            entries.is_empty(),
            "expected no leftover files in {out_dir:?}, found {entries:?}"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_with_resample_does_not_drop_a_short_clip() {
        let dir = std::env::temp_dir().join(format!(
            "aulos-pipeline-resample-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.wav");
        // Shorter than the resampler's internal processing chunk (1024
        // source-rate frames), so without draining its buffered tail via
        // `flush()` the whole clip would come out empty.
        write_test_wav_frames(&source, 441);

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Flac,
            Some(48_000),
            out_dir.clone(),
        ));
        run(&job).expect("resampled conversion job should succeed");

        let out_path = out_dir.join("source.flac");
        let probed = track_tags::probe(&out_path, false).expect("probe should succeed");
        assert!(
            probed.properties.duration.as_secs_f64() > 0.0,
            "resampled short clip should not be flushed away entirely, got {:?}",
            probed.properties.duration
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Opus is encoded in Rust, at 48 kHz whatever rate the job asks for, with
    /// more than two source channels mixed down to stereo, and keeps its tags.
    #[test]
    fn run_encodes_opus_at_48k_stereo_without_ffmpeg() {
        let dir = temp_dir("opus");
        let source = dir.join("surround.wav");
        let spec = hound::WavSpec {
            channels: 3,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&source, spec).unwrap();
        for i in 0..44_100 {
            let s = (TAU * 440.0 * i as f32 / 44_100.0).sin();
            for _ in 0..3 {
                writer
                    .write_sample((s * f32::from(i16::MAX / 2)) as i16)
                    .unwrap();
            }
        }
        writer.finalize().unwrap();
        tag_source(&source, &[(keys::TITLE, "Opus Test")], None);

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Opus,
            Some(96_000),
            out_dir.clone(),
        ));
        run(&job).expect("Opus conversion should succeed");

        let out_path = out_dir.join("surround.opus");
        let info = crate::library::tech_info::probe(&out_path).expect("probe the output");
        assert_eq!(info.codec_short.as_deref(), Some("opus"));
        assert_eq!(info.sample_rate, Some(48_000));
        assert_eq!(info.channels, Some(2));
        let secs = info.duration.expect("duration").as_secs_f64();
        assert!((secs - 1.0).abs() < 0.03, "expected ~1s, got {secs}");
        let out_tags = tag_file::load(&out_path).expect("tag read").metadata;
        assert_eq!(out_tags.get(keys::TITLE), Some("Opus Test"));

        std::fs::remove_dir_all(&dir).ok();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aulos-pipeline-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn parallel_jobs_for_the_same_name_keep_separate_outputs() {
        let dir = temp_dir("parallel-same-name");
        let source = dir.join("source.wav");
        write_test_wav(&source);
        let out_dir = dir.join("out");

        let workers: Vec<_> = (0..4)
            .map(|id| {
                let mut job = ConvertJob::new(id, source.clone(), JobKind::Convert);
                job.start(JobSettings::for_test(
                    encoder::OutputFormat::Wav16,
                    None,
                    out_dir.clone(),
                ));
                std::thread::spawn(move || run(&job))
            })
            .collect();
        for worker in workers {
            worker.join().unwrap().expect("conversion should succeed");
        }

        let names = file_names(&out_dir);
        assert_eq!(
            names,
            [
                "source (1).wav",
                "source (2).wav",
                "source (3).wav",
                "source.wav"
            ]
        );
        for name in names {
            let reader = hound::WavReader::open(out_dir.join(&name)).unwrap();
            assert_eq!(reader.duration(), 44_100, "{name} is a complete encode");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Converting a LAME-tagged MP3 with `gapless` on writes exactly the track's frame
    /// count; with it off the encoder delay/padding stay in the output.
    #[test]
    fn gapless_setting_controls_trimming_of_encoder_delay_and_padding() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/probe/gapless_lame.mp3");
        let track_frames = SourceAudio::open(
            &fixture,
            &OpenOptions {
                gapless: true,
                dsd_rate: 176_400,
                target_rate: None,
            },
        )
        .unwrap()
        .total_frames()
        .expect("LAME tag gives the frame count");

        let dir = temp_dir("gapless-setting");
        let mut frames = [0u32; 2];
        for (i, gapless) in [true, false].into_iter().enumerate() {
            let out_dir = dir.join(format!("out{i}"));
            let mut settings =
                JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
            settings.options.gapless = gapless;
            let mut job = ConvertJob::new(i as u64, fixture.clone(), JobKind::Convert);
            job.start(settings);
            run(&job).expect("conversion should succeed");
            let reader = hound::WavReader::open(out_dir.join("gapless_lame.wav")).unwrap();
            frames[i] = reader.duration();
        }
        assert_eq!(u64::from(frames[0]), track_frames);
        assert!(
            frames[1] > frames[0],
            "untrimmed output keeps delay/padding"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_names_the_output_by_pattern_and_reports_its_size() {
        let dir = temp_dir("pattern");
        let source = dir.join("source.flac");
        write_test_flac(&source);
        tag_source(
            &source,
            &[
                (keys::TITLE, "Salt Glass"),
                (keys::ARTIST, "Mira Okafor"),
                (keys::ALBUM, "Low Tide Tapes"),
                (keys::DATE, "2024-03-01"),
                (keys::TRACKNUMBER, "6"),
            ],
            None,
        );

        let out_dir = dir.join("out");
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Flac, None, out_dir.clone());
        settings.name_pattern = "{artist}/{year} - {album}/{track:02} {title}".to_owned();
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(settings);

        let bytes = run(&job).expect("conversion should succeed").bytes;

        let out_path = out_dir
            .join("Mira Okafor")
            .join("2024 - Low Tide Tapes")
            .join("06 Salt Glass.flac");
        assert!(out_path.exists(), "expected {out_path:?}");
        assert_eq!(bytes, std::fs::metadata(&out_path).unwrap().len());
        assert!(bytes > 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_falls_back_to_the_source_name_without_tags() {
        let dir = temp_dir("untagged");
        let source = dir.join("My Song.wav");
        write_test_wav(&source);
        let out_dir = dir.join("out");
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
        settings.name_pattern = naming::DEFAULT_PATTERN.to_owned();
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(settings);
        run(&job).expect("conversion should succeed");
        assert_eq!(file_names(&out_dir), ["My Song.wav"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_without_copy_tags_leaves_the_output_untagged() {
        let dir = temp_dir("no-tags");
        let source = dir.join("source.flac");
        write_test_flac(&source);
        tag_source(&source, &[(keys::TITLE, "Should Not Carry Over")], None);

        let out_dir = dir.join("out");
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Flac, None, out_dir.clone());
        settings.copy_tags = false;
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(settings);
        run(&job).expect("conversion should succeed");

        let probed = track_tags::probe(&out_dir.join("source.flac"), false).unwrap();
        assert_eq!(probed.tags.title, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn run_upmixes_mono_to_stereo_and_downmixes_back() {
        let dir = temp_dir("channels");
        let source = dir.join("source.wav");
        write_test_wav(&source);

        for (mode, expected) in [
            (super::super::ChannelMode::Stereo, 2),
            (super::super::ChannelMode::Mono, 1),
            (super::super::ChannelMode::Source, 1),
        ] {
            let out_dir = dir.join(format!("out-{expected}-{mode:?}"));
            let mut settings =
                JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
            settings.channels = mode;
            let mut job = ConvertJob::new(1, source.clone(), JobKind::Convert);
            job.start(settings);
            run(&job).expect("conversion should succeed");

            let reader = hound::WavReader::open(out_dir.join("source.wav")).unwrap();
            assert_eq!(reader.spec().channels, expected, "{mode:?}");
            assert_eq!(reader.duration(), 44_100, "{mode:?} keeps the length");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    fn write_cue_fixture(dir: &Path) -> PathBuf {
        write_test_wav(&dir.join("album.wav"));
        let cue_path = dir.join("album.cue");
        std::fs::write(
            &cue_path,
            "PERFORMER \"Mira\"\nFILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:00:50\n",
        )
        .unwrap();
        cue_path
    }

    #[test]
    fn cue_sheet_is_split_into_pattern_named_tracks() {
        let dir = temp_dir("cue-split");
        let cue_path = write_cue_fixture(&dir);
        let out_dir = dir.join("out");
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
        settings.name_pattern = naming::DEFAULT_PATTERN.to_owned();
        let mut job = ConvertJob::new(1, cue_path, JobKind::CueSplit);
        job.start(settings);

        let bytes = run(&job).expect("cue split should succeed").bytes;

        assert_eq!(file_names(&out_dir), ["01 One.wav", "02 Two.wav"]);
        let sizes: u64 = file_names(&out_dir)
            .iter()
            .map(|n| std::fs::metadata(out_dir.join(n)).unwrap().len())
            .sum();
        assert_eq!(bytes, sizes);
        assert_eq!(job.cue_total.load(Ordering::Relaxed), 2);
        assert_eq!(job.cue_track.load(Ordering::Relaxed), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cue_sheet_converts_whole_when_splitting_is_off() {
        let dir = temp_dir("cue-whole");
        let cue_path = write_cue_fixture(&dir);
        let out_dir = dir.join("out");
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
        settings.split_cue = false;
        let mut job = ConvertJob::new(1, cue_path, JobKind::CueSplit);
        job.start(settings);

        run(&job).expect("whole conversion should succeed");

        assert_eq!(file_names(&out_dir), ["album.wav"]);
        let reader = hound::WavReader::open(out_dir.join("album.wav")).unwrap();
        assert_eq!(reader.duration(), 44_100);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paused_job_holds_until_resumed() {
        let dir = temp_dir("pause");
        let source = dir.join("source.wav");
        write_test_wav(&source);
        let out_dir = dir.join("out");

        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Wav16,
            None,
            out_dir.clone(),
        ));
        job.pause.store(true, Ordering::Relaxed);
        let worker_job = job.clone();
        let worker = std::thread::spawn(move || run(&worker_job));

        std::thread::sleep(std::time::Duration::from_millis(350));
        assert!(!worker.is_finished(), "a paused job must not finish");
        assert_eq!(job.progress_permille(), 0);

        job.pause.store(false, Ordering::Relaxed);
        worker.join().unwrap().expect("resumed job should finish");
        assert_eq!(job.progress_permille(), 1000);
        assert_eq!(file_names(&out_dir), ["source.wav"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cancelling_a_paused_job_stops_it_without_output() {
        let dir = temp_dir("pause-cancel");
        let source = dir.join("source.wav");
        write_test_wav(&source);
        let out_dir = dir.join("out");

        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Wav16,
            None,
            out_dir.clone(),
        ));
        job.pause.store(true, Ordering::Relaxed);
        let worker_job = job.clone();
        let worker = std::thread::spawn(move || run(&worker_job));

        std::thread::sleep(std::time::Duration::from_millis(150));
        job.cancel();
        let result = worker.join().unwrap();
        assert!(matches!(result, Err(ConvertError::Cancelled)), "{result:?}");
        // The folder made for the job is taken away again with nothing in it.
        assert!(!out_dir.exists() || file_names(&out_dir).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// End-to-end smoke test of the `ffmpeg` fallback path through the
    /// real `pipeline::run`, not just `ffmpeg::spawn_encoder`'s argument
    /// building — skips (rather than fails) when `ffmpeg` isn't on
    /// `$PATH`, since CI/dev environments aren't guaranteed to have it.
    #[test]
    fn run_encodes_mp3_via_ffmpeg_when_available() {
        if crate::convert::ffmpeg::detect(None).is_none() {
            eprintln!("skipping: ffmpeg not found on $PATH");
            return;
        }

        let dir =
            std::env::temp_dir().join(format!("aulos-pipeline-mp3-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.wav");
        write_test_wav(&source);
        tag_source(&source, &[(keys::TITLE, "MP3 Smoke Test")], None);

        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Mp3,
            None,
            out_dir.clone(),
        ));

        run(&job).expect("mp3 conversion job should succeed");

        let out_path = out_dir.join("source.mp3");
        assert!(out_path.exists(), "expected {out_path:?} to exist");

        let probed =
            track_tags::probe(&out_path, false).expect("probe should succeed decoding the mp3");
        assert!(
            probed.properties.duration.as_secs_f64() > 0.5,
            "expected ~1s of decoded mp3 audio, got {:?}",
            probed.properties.duration
        );
        assert_eq!(
            probed.tags.title.as_deref(),
            Some("MP3 Smoke Test"),
            "title tag should have been written by tagcore"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// A mono 44.1 kHz ramp whose sample `n` is `n % 30000` scaled, so the
    /// first sample of a slice says where it started.
    fn write_ramp_wav(path: &Path, rate: u32, frames: u32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for n in 0..frames {
            writer.write_sample((n % 30_000) as i16).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn first_sample(path: &Path) -> i32 {
        hound::WavReader::open(path)
            .unwrap()
            .samples::<i16>()
            .next()
            .unwrap()
            .map(i32::from)
            .unwrap()
    }

    #[test]
    fn cue_tracks_start_on_the_exact_sample_at_any_rate() {
        for rate in [44_100u32, 48_000, 96_000] {
            let dir = temp_dir(&format!("cue-exact-{rate}"));
            write_ramp_wav(&dir.join("album.wav"), rate, rate * 6);
            let cue = dir.join("album.cue");
            std::fs::write(
                &cue,
                "FILE \"album.wav\" WAVE\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  INDEX 01 00:02:01\n TRACK 03 AUDIO\n  INDEX 01 00:04:02\n",
            )
            .unwrap();
            let out_dir = dir.join("out");
            let mut settings =
                JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
            settings.name_pattern = "{track:02}".to_owned();
            let mut job = ConvertJob::new(1, cue, JobKind::CueSplit);
            job.start(settings);
            run(&job).expect("split");
            let start = |cd: u64| (cd * u64::from(rate) / 75) as i32 % 30_000;
            assert_eq!(
                first_sample(&out_dir.join("02.wav")),
                start(2 * 75 + 1),
                "{rate}"
            );
            assert_eq!(
                first_sample(&out_dir.join("03.wav")),
                start(4 * 75 + 2),
                "{rate}"
            );
            // Tracks tile the file exactly: no sample lost or repeated.
            let total: u32 = ["01", "02", "03"]
                .iter()
                .map(|n| {
                    hound::WavReader::open(out_dir.join(format!("{n}.wav")))
                        .unwrap()
                        .duration()
                })
                .sum();
            assert_eq!(total, rate * 6, "{rate}");
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn a_failed_cue_split_leaves_nothing_behind() {
        let dir = temp_dir("cue-cleanup");
        let cue_path = write_cue_fixture(&dir);
        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, cue_path, JobKind::CueSplit);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Wav16,
            None,
            out_dir.clone(),
        ));
        job.cancel();
        assert!(matches!(run(&job), Err(ConvertError::Cancelled)));
        assert!(!out_dir.exists() || file_names(&out_dir).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn existing_files_are_skipped_or_renamed_by_policy() {
        let dir = temp_dir("policy");
        let source = dir.join("source.wav");
        write_test_wav(&source);
        let out_dir = dir.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("source.wav"), b"mine").unwrap();
        for (policy, expect) in [
            (crate::convert::ExistingPolicy::Skip, vec!["source.wav"]),
            (
                crate::convert::ExistingPolicy::Rename,
                vec!["source (1).wav", "source.wav"],
            ),
        ] {
            let mut settings =
                JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
            settings.options.existing = policy;
            let mut job = ConvertJob::new(1, source.clone(), JobKind::Convert);
            job.start(settings);
            let out = run(&job).unwrap();
            assert_eq!(file_names(&out_dir), expect);
            assert_eq!(
                out.skipped,
                u32::from(policy == crate::convert::ExistingPolicy::Skip)
            );
            assert_eq!(std::fs::read(out_dir.join("source.wav")).unwrap(), b"mine");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flac_above_96_khz_is_written() {
        let dir = temp_dir("flac-192k");
        let source = dir.join("hi.wav");
        write_ramp_wav(&source, 192_000, 19_200);
        let out_dir = dir.join("out");
        let mut job = ConvertJob::new(1, source, JobKind::Convert);
        job.start(JobSettings::for_test(
            encoder::OutputFormat::Flac,
            None,
            out_dir.clone(),
        ));
        run(&job).expect("192 kHz FLAC");
        let info = crate::library::tech_info::probe_source(
            &out_dir.join("hi.flac"),
            std::fs::File::open(out_dir.join("hi.flac")).unwrap(),
            std::fs::metadata(out_dir.join("hi.flac")).unwrap().len(),
        )
        .unwrap();
        assert_eq!(info.sample_rate, Some(192_000));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_truncated_source_is_reported_and_strict_mode_fails_it() {
        let dir = temp_dir("truncated");
        let source = dir.join("cut.flac");
        write_test_flac_frames(&source, 88_200);
        let bytes = std::fs::read(&source).unwrap();
        std::fs::write(&source, &bytes[..bytes.len() * 2 / 3]).unwrap();
        for (strict, fails) in [(false, false), (true, true)] {
            let mut settings = JobSettings::for_test(
                encoder::OutputFormat::Wav16,
                None,
                dir.join(format!("out{strict}")),
            );
            settings.options.strict = strict;
            let mut job = ConvertJob::new(1, source.clone(), JobKind::Convert);
            job.start(settings);
            let result = run(&job);
            assert_eq!(result.is_err(), fails, "strict={strict}: {result:?}");
            if let Ok(out) = result {
                assert!(
                    out.warnings
                        .iter()
                        .any(|w| matches!(w.kind, WarningKind::Truncated { .. })),
                    "{:?}",
                    out.warnings
                );
            }
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
