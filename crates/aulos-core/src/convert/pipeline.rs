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
    /// The `outputs` that took the place of an existing file: removing them
    /// after a failure would lose both.
    replaced: Mutex<Vec<PathBuf>>,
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
            replaced: Mutex::new(Vec::new()),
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

    /// Deletes what the job has added so far (a failed all-or-nothing job).
    /// Files it wrote over existing ones stay.
    pub fn remove_outputs(&self) {
        let replaced = locked(&self.replaced);
        for path in locked(&self.outputs).drain(..) {
            if !replaced.contains(&path) {
                let _ = fs::remove_file(&path);
            }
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
/// untagged is ever visible. On cancellation or an error nothing new is left
/// behind: not the partial files, not the finished tracks of a CUE sheet
/// (which is written all or nothing), not the folders made for them. Only
/// files already written over existing ones stay.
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
        JobKind::Convert => convert_file(
            &ctx,
            std::slice::from_ref(&job.source),
            &job.source,
            0,
            1000,
        ),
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
        let (from, to) = (1000 * i / count, 1000 * (i + 1) / count);
        convert_file(ctx, &cue.audio, audio, from, to)?;
    }
    Ok(())
}

/// Converts the whole of `source` to one output named by the job's file name
/// pattern. Progress goes from `from` to `to` permille of the job's.
fn convert_file(
    ctx: &Ctx<'_>,
    sources: &[PathBuf],
    source: &Path,
    from: u32,
    to: u32,
) -> Result<(), ConvertError> {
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
        sources,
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
    /// Every file the job reads: none may be overwritten.
    pub sources: &'a [PathBuf],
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
    let planned = output::plan(
        settings,
        &unit.fields,
        unit.sources,
        ctx.job.id,
        unit.seq,
        &ctx.dirs,
        &locked(&ctx.outputs),
    )?;
    let pending = match planned {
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
    let committed = done.pending.commit(&locked(&ctx.outputs))?;
    let path = match committed {
        Committed::Skipped => {
            ctx.skipped();
            return Ok(());
        }
        Committed::Written(path) => path,
        Committed::Replaced(path) => {
            locked(&ctx.replaced).push(path.clone());
            path
        }
    };
    ctx.bytes.fetch_add(bytes, Ordering::Relaxed);
    locked(&ctx.outputs).push(path.clone());
    deliver(ctx, &path)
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

    // ---- processing stages -------------------------------------------------

    /// A mono 44.1 kHz FLAC sine of amplitude `amp` (0..=1), 440 Hz.
    fn write_flac_amp(path: &Path, amp: f32, frames: u32) {
        let mut sink = encoder::create_sink(&encoder::SinkSpec {
            format: encoder::OutputFormat::Flac,
            path,
            channels: 1,
            sample_rate: 44_100,
            input_rate: 44_100,
            source_bits: Some(24),
            flac: encoder::FlacOptions::default(),
            lossy: encoder::LossyOptions::default(),
            dither: false,
            ffmpeg: None,
        })
        .unwrap();
        let samples: Vec<f32> = (0..frames)
            .map(|i| amp * (TAU * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        sink.write(&samples).unwrap();
        sink.finish().unwrap();
    }

    fn convert_with(
        source: &Path,
        out_dir: &Path,
        format: encoder::OutputFormat,
        tweak: impl FnOnce(&mut JobSettings),
    ) -> Output {
        let mut settings = JobSettings::for_test(format, None, out_dir.to_path_buf());
        tweak(&mut settings);
        let mut job = ConvertJob::new(1, source.to_path_buf(), JobKind::Convert);
        job.start(settings);
        run(&job).expect("conversion should succeed")
    }

    fn wav_samples(path: &Path) -> Vec<i16> {
        hound::WavReader::open(path)
            .unwrap()
            .samples::<i16>()
            .map(Result::unwrap)
            .collect()
    }

    fn peak(samples: &[i16]) -> f64 {
        samples
            .iter()
            .map(|s| f64::from(s.unsigned_abs()))
            .fold(0.0, f64::max)
            / 32768.0
    }

    #[test]
    fn replaygain_is_applied_to_the_audio_and_the_limiter_holds_the_ceiling() {
        let dir = temp_dir("gain-apply");
        let source = dir.join("quiet.flac");
        write_flac_amp(&source, 0.5, 22_050);
        tag_source(&source, &[(keys::REPLAYGAIN_TRACK_GAIN, "-6.00 dB")], None);

        convert_with(
            &source,
            &dir.join("keep"),
            encoder::OutputFormat::Wav16,
            |_| {},
        );
        convert_with(
            &source,
            &dir.join("apply"),
            encoder::OutputFormat::Wav16,
            |s| {
                s.options.gain = crate::convert::GainMode::Apply;
            },
        );
        let kept = peak(&wav_samples(&dir.join("keep/quiet.wav")));
        let applied = peak(&wav_samples(&dir.join("apply/quiet.wav")));
        assert!((applied / kept - 0.5).abs() < 0.01, "{kept} -> {applied}");

        // +12 dB would push the 0.5 peak well over full scale: the limiter
        // brings it under its ceiling instead of clipping.
        tag_source(&source, &[(keys::REPLAYGAIN_TRACK_GAIN, "+12.00 dB")], None);
        let out = convert_with(
            &source,
            &dir.join("loud"),
            encoder::OutputFormat::Wav16,
            |s| {
                s.options.gain = crate::convert::GainMode::Apply;
                s.options.limiter = true;
            },
        );
        let loud = peak(&wav_samples(&dir.join("loud/quiet.wav")));
        assert!(loud <= 0.9886 + 1e-3 && loud > 0.9, "limited peak {loud}");
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);

        // Without it, a source that claims more headroom than it has clips,
        // and says so.
        tag_source(
            &source,
            &[
                (keys::REPLAYGAIN_TRACK_GAIN, "+12.00 dB"),
                (keys::REPLAYGAIN_TRACK_PEAK, "0.100000"),
            ],
            None,
        );
        let out = convert_with(
            &source,
            &dir.join("clip"),
            encoder::OutputFormat::Wav16,
            |s| {
                s.options.gain = crate::convert::GainMode::Apply;
                s.options.limiter = false;
            },
        );
        assert!(
            out.warnings
                .iter()
                .any(|w| matches!(w.kind, WarningKind::Clipped { .. })),
            "{:?}",
            out.warnings
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn applying_replaygain_to_an_untagged_source_warns() {
        let dir = temp_dir("gain-missing");
        let source = dir.join("plain.flac");
        write_flac_amp(&source, 0.5, 4_410);
        let out = convert_with(
            &source,
            &dir.join("out"),
            encoder::OutputFormat::Wav16,
            |s| {
                s.options.gain = crate::convert::GainMode::Apply;
            },
        );
        assert!(
            out.warnings
                .iter()
                .any(|w| w.kind == WarningKind::NoReplayGain)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dither_is_explicit_and_random_while_off_is_exact() {
        let dir = temp_dir("dither");
        let source = dir.join("deep.wav");
        // A 24-bit ramp of tiny steps: every 16-bit value is hit by many
        // 24-bit ones, so plain rounding is a staircase and dither is not.
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&source, spec).unwrap();
        for n in 0..20_000i32 {
            writer.write_sample(n * 40).unwrap();
        }
        writer.finalize().unwrap();
        let run_with = |name: &str, mode| {
            convert_with(
                &source,
                &dir.join(name),
                encoder::OutputFormat::Wav16,
                |s| {
                    s.options.dither = mode;
                },
            );
            wav_samples(&dir.join(name).join("deep.wav"))
        };
        let off_a = run_with("off-a", crate::convert::DitherMode::Off);
        let off_b = run_with("off-b", crate::convert::DitherMode::Off);
        let on = run_with("on", crate::convert::DitherMode::On);
        assert_eq!(off_a, off_b, "no dither is deterministic");
        let differing = off_a.iter().zip(&on).filter(|(a, b)| a != b).count();
        assert!(differing > 1_000, "dither changed only {differing} samples");
        let worst = off_a
            .iter()
            .zip(&on)
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs())
            .max();
        assert!(
            worst <= Some(2),
            "dither stays within a couple of steps: {worst:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn scan_measures_loudness_and_writes_replaygain_tags() {
        let dir = temp_dir("scan");
        let (quiet, loud) = (dir.join("quiet.flac"), dir.join("loud.flac"));
        write_flac_amp(&quiet, 0.25, 88_200);
        write_flac_amp(&loud, 0.5, 88_200);
        let mut gains = Vec::new();
        for source in [&quiet, &loud] {
            convert_with(source, &dir.join("out"), encoder::OutputFormat::Flac, |s| {
                s.options.gain = crate::convert::GainMode::Scan;
            });
            let name = source.file_stem().unwrap().to_string_lossy().into_owned();
            let tags = tag_file::load(&dir.join("out").join(format!("{name}.flac")))
                .unwrap()
                .metadata;
            let read = crate::convert::tagging::GainTags::read(&tags);
            gains.push((
                read.track_gain.expect("gain"),
                read.track_peak.expect("peak"),
            ));
        }
        // 6 dB louder source, 6 dB less gain; a 440 Hz sine of 0.25 is about
        // -15.7 LUFS, so about -2.3 dB to the -18 LUFS reference.
        assert!(((gains[0].0 - gains[1].0) - 6.02).abs() < 0.2, "{gains:?}");
        assert!((gains[0].0 + 2.3).abs() < 0.7, "{gains:?}");
        assert!(
            (gains[0].1 - 0.25).abs() < 0.01 && (gains[1].1 - 0.5).abs() < 0.01,
            "{gains:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn normalize_brings_the_output_to_the_target_loudness() {
        let dir = temp_dir("normalize");
        let source = dir.join("faint.flac");
        write_flac_amp(&source, 0.05, 88_200);
        convert_with(
            &source,
            &dir.join("norm"),
            encoder::OutputFormat::Flac,
            |s| {
                s.options.gain = crate::convert::GainMode::Normalize;
                s.options.target_lufs = -18.0;
                s.options.limiter = true;
            },
        );
        // Measure the result the way Scan does: it should need no more gain.
        convert_with(
            &dir.join("norm/faint.flac"),
            &dir.join("check"),
            encoder::OutputFormat::Flac,
            |s| {
                s.options.gain = crate::convert::GainMode::Scan;
            },
        );
        let tags = tag_file::load(&dir.join("check/faint.flac"))
            .unwrap()
            .metadata;
        let gain = crate::convert::tagging::GainTags::read(&tags)
            .track_gain
            .expect("gain");
        assert!(gain.abs() < 0.3, "still {gain} dB off the target");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn opus_gets_r128_tags_that_read_back_as_the_same_loudness() {
        let dir = temp_dir("r128");
        let source = dir.join("tone.flac");
        write_flac_amp(&source, 0.25, 88_200);
        convert_with(
            &source,
            &dir.join("out"),
            encoder::OutputFormat::Opus,
            |s| {
                s.options.gain = crate::convert::GainMode::Scan;
            },
        );
        let tags = tag_file::load(&dir.join("out/tone.opus")).unwrap().metadata;
        assert!(tags.get("r128_track_gain").is_some(), "R128 tag written");
        assert!(
            tags.get(keys::REPLAYGAIN_TRACK_GAIN).is_none(),
            "no ReplayGain in Opus"
        );
        let gain = crate::convert::tagging::GainTags::read(&tags)
            .track_gain
            .expect("gain");
        assert!((gain + 2.3).abs() < 0.8, "{gain}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A DSD64 stereo `.dsf` of a 1 kHz tone at half scale, `seconds` long.
    fn write_dsf(path: &Path, seconds: f64) {
        const RATE: u32 = 2_822_400;
        let samples = (f64::from(RATE) * seconds) as u64;
        let bytes_per_channel = samples.div_ceil(8);
        let block = 4096u64;
        let padded = bytes_per_channel.div_ceil(block) * block;
        let mut channel = vec![0u8; padded as usize];
        // First-order sigma-delta, LSB first.
        let (mut integrator, mut last) = (0.0f64, -1.0f64);
        for n in 0..samples {
            let input = 0.5 * (std::f64::consts::TAU * 1000.0 * n as f64 / f64::from(RATE)).sin();
            integrator += input - last;
            let bit = integrator >= 0.0;
            last = if bit { 1.0 } else { -1.0 };
            if bit {
                channel[(n / 8) as usize] |= 1 << (n % 8);
            }
        }
        let data_len = padded * 2;
        let mut out = Vec::new();
        out.extend(b"DSD ");
        out.extend(28u64.to_le_bytes());
        out.extend((28 + 52 + 12 + data_len).to_le_bytes());
        out.extend(0u64.to_le_bytes());
        out.extend(b"fmt ");
        out.extend(52u64.to_le_bytes());
        out.extend(1u32.to_le_bytes()); // format version
        out.extend(0u32.to_le_bytes()); // DSD raw
        out.extend(2u32.to_le_bytes()); // channel type: stereo
        out.extend(2u32.to_le_bytes()); // channels
        out.extend(RATE.to_le_bytes());
        out.extend(1u32.to_le_bytes()); // bits per sample (LSB first)
        out.extend(samples.to_le_bytes());
        out.extend((block as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(b"data");
        out.extend((12 + data_len).to_le_bytes());
        for chunk in 0..(padded / block) as usize {
            for _ in 0..2 {
                out.extend(&channel[chunk * block as usize..(chunk + 1) * block as usize]);
            }
        }
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn a_dsd_source_becomes_pcm_at_a_sane_rate() {
        let dir = temp_dir("dsd");
        let source = dir.join("tone.dsf");
        write_dsf(&source, 0.5);
        let out = convert_with(
            &source,
            &dir.join("out"),
            encoder::OutputFormat::Wav24,
            |_| {},
        );
        assert!(out.bytes > 0);
        let reader = hound::WavReader::open(dir.join("out/tone.wav")).unwrap();
        let spec = reader.spec();
        assert_eq!(spec.sample_rate, 176_400, "decimated, not 2.8 MHz");
        assert_eq!(spec.channels, 2);
        let frames = reader.duration();
        assert!(
            (i64::from(frames) - 88_200).abs() < 2_000,
            "{frames} frames"
        );
        let samples: Vec<i32> = hound::WavReader::open(dir.join("out/tone.wav"))
            .unwrap()
            .samples::<i32>()
            .map(Result::unwrap)
            .collect();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap() as f64 / 8_388_608.0;
        assert!((0.35..0.7).contains(&peak), "tone peak {peak}");

        // And at a rate asked for.
        convert_with(
            &source,
            &dir.join("rate"),
            encoder::OutputFormat::Wav16,
            |s| {
                s.target_rate = Some(44_100);
            },
        );
        let spec = hound::WavReader::open(dir.join("rate/tone.wav"))
            .unwrap()
            .spec();
        assert_eq!(spec.sample_rate, 44_100);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn cue_job(dir: &Path, pregap: crate::convert::PregapMode, out: &str) -> PathBuf {
        let rate = 44_100;
        write_ramp_wav(&dir.join("disc.wav"), rate, rate * 6);
        let cue = dir.join("disc.cue");
        std::fs::write(
            &cue,
            "FILE \"disc.wav\" WAVE\n TRACK 01 AUDIO\n  TITLE \"One\"\n  INDEX 01 00:02:00\n TRACK 02 AUDIO\n  TITLE \"Two\"\n  INDEX 00 00:03:00\n  INDEX 01 00:03:30\n",
        )
        .unwrap();
        let out_dir = dir.join(out);
        let mut settings =
            JobSettings::for_test(encoder::OutputFormat::Wav16, None, out_dir.clone());
        settings.name_pattern = "{track:02} {title}".to_owned();
        settings.options.pregap = pregap;
        let mut job = ConvertJob::new(1, cue, JobKind::CueSplit);
        job.start(settings);
        run(&job).expect("split");
        out_dir
    }

    #[test]
    fn pregap_modes_decide_where_the_hidden_track_and_gaps_go() {
        use crate::convert::PregapMode::{Append, Discard, Prepend};
        let dir = temp_dir("pregap");
        let frames =
            |out: &Path, name: &str| hound::WavReader::open(out.join(name)).unwrap().duration();
        let rate = 44_100u32;

        // Append: the 2 s before track 1 is its own "track 0"; the gap goes to
        // the track before it.
        let out = cue_job(&dir, Append, "append");
        let names = file_names(&out);
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names[0].starts_with("00 "), "{names:?}");
        assert_eq!(frames(&out, &names[0]), 2 * rate);
        assert_eq!(frames(&out, "01 One.wav"), rate * 14 / 10);
        assert_eq!(
            frames(&out, "02 Two.wav"),
            rate * 6 - rate * 3 - rate * 30 / 75
        );

        // Discard: neither the hidden audio nor the gap is written.
        let out = cue_job(&dir, Discard, "discard");
        assert_eq!(file_names(&out), ["01 One.wav", "02 Two.wav"]);
        assert_eq!(frames(&out, "01 One.wav"), rate);
        assert_eq!(
            frames(&out, "02 Two.wav"),
            rate * 6 - rate * 3 - rate * 30 / 75
        );

        // Prepend: the hidden audio joins track 1, the gap starts track 2.
        let out = cue_job(&dir, Prepend, "prepend");
        assert_eq!(file_names(&out), ["01 One.wav", "02 Two.wav"]);
        assert_eq!(frames(&out, "01 One.wav"), 3 * rate);
        assert_eq!(frames(&out, "02 Two.wav"), rate * 3);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ratings_and_extra_pictures_survive_by_cover_mode() {
        let dir = temp_dir("rating-pictures");
        let source = dir.join("song.flac");
        write_test_flac(&source);
        let front = tagcore::CoverImage::new(
            vec![0xFF, 0xD8, 0xFF, 0xD9],
            "image/jpeg",
            ImageType::Front,
            String::new(),
        );
        let back = tagcore::CoverImage::new(
            vec![0xFF, 0xD8, 0xFF, 0xD9, 0],
            "image/jpeg",
            ImageType::Back,
            String::new(),
        );
        let mut tags = Metadata::new();
        tags.set(keys::TITLE, "Rated");
        tags.set("~rating", "4");
        tags.images.push(front);
        tags.images.push(back);
        tag_file::save(
            &source,
            &tags,
            &WriteOptions {
                rating_email: Some("aulos".into()),
                ..WriteOptions::default()
            },
            false,
        )
        .unwrap();

        for (mode, expected) in [
            (crate::convert::CoverMode::Front, 1),
            (crate::convert::CoverMode::All, 2),
            (crate::convert::CoverMode::None, 0),
        ] {
            let name = format!("{mode:?}");
            convert_with(
                &source,
                &dir.join(&name),
                encoder::OutputFormat::Flac,
                |s| {
                    s.options.cover = mode;
                },
            );
            let out = tag_file::load(&dir.join(&name).join("song.flac"))
                .unwrap()
                .metadata;
            assert_eq!(out.images.len(), expected, "{name}");
            assert_eq!(out.get("~rating"), Some("4"), "rating kept ({name})");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
