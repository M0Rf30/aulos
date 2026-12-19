// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! One pass of audio from a source (or a slice of it) to an encoder, or to
//! nothing but a loudness measurement.
//!
//! The chain is: decode → channel mix → resample → gain → limiter → encode,
//! with the loudness meter on the resampled signal before the gain (so a
//! measurement describes the audio as it would be written, and does not
//! depend on the gain applied in the same pass).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use playcore::resample::StreamResampler;

use super::dsp::{Limiter, LoudnessMeter, PeakStats, from_db};
use super::encoder::{SampleSink, SinkSpec, create_sink};
use super::report::WarningKind;
use super::source_audio::{Facts, OpenOptions, ReadResult, SourceAudio};
use super::{ConvertError, JobSettings, OutputFormat};
use crate::channel_mix::Mixer;

/// How often a paused job re-checks its pause/cancel flags.
const PAUSE_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// Samples decoded per read: a few thousand frames, so cancel and progress
/// stay responsive at any rate.
const CHUNK_SAMPLES: usize = 16 * 1024;

/// A fully limited signal stays this far under full scale (−0.1 dBFS, a
/// little headroom for the encoders' and DACs' reconstruction overshoot).
const LIMITER_CEILING: f32 = 0.988_553;

/// The job's cooperative cancel and pause switches.
#[derive(Clone, Copy)]
pub struct Ctl<'a> {
    pub cancel: &'a AtomicBool,
    pub pause: &'a AtomicBool,
}

impl Ctl<'_> {
    /// Returns once the job is not paused; `Err(Cancelled)` as soon as it is
    /// cancelled (a paused job can be cancelled too).
    ///
    /// # Errors
    /// [`ConvertError::Cancelled`].
    pub fn checkpoint(&self) -> Result<(), ConvertError> {
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(ConvertError::Cancelled);
            }
            if !self.pause.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(PAUSE_POLL);
        }
    }
}

/// A position in a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    /// Frames of the decoded stream.
    Frame(u64),
    /// CD frames (1/75 s), as a CUE sheet counts; exact at any rate, since
    /// it is converted to a frame count with integer arithmetic.
    Cd(u64),
}

impl Position {
    /// The position as a frame of a stream at `rate`.
    #[must_use]
    pub fn frame(self, rate: u32) -> u64 {
        match self {
            Self::Frame(n) => n,
            Self::Cd(cd) => cd * u64::from(rate) / super::cue::FRAMES_PER_SECOND,
        }
    }
}

/// A slice of the source (`end` `None`: to the end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub start: Position,
    pub end: Option<Position>,
}

impl Window {
    pub const WHOLE: Self = Self {
        start: Position::Frame(0),
        end: None,
    };
}

/// What to do with the audio.
pub struct Pass<'a> {
    pub source: &'a Path,
    pub window: Window,
    pub facts: Facts,
    pub settings: &'a JobSettings,
    /// Linear gain to apply, in dB.
    pub gain_db: f64,
    /// Run the peak limiter (a gain that can push peaks over full scale).
    pub limit: bool,
    /// Measure loudness.
    pub measure: bool,
}

/// What a pass saw.
pub struct Outcome {
    pub peak: PeakStats,
    pub meter: Option<LoudnessMeter>,
    pub warnings: Vec<WarningKind>,
}

/// The processing between decoder and encoder, for the stream's current format.
struct Stage<'a> {
    pass: &'a Pass<'a>,
    out_channels: u16,
    out_rate: u32,
    mixer: Option<Mixer>,
    resampler: Option<StreamResampler>,
    gain: f32,
    limiter: Option<Limiter>,
    meter: Option<LoudnessMeter>,
    peak: PeakStats,
    sink: Option<Box<dyn SampleSink>>,
    mixed: Vec<f32>,
    shaped: Vec<f32>,
    limited: Vec<f32>,
}

impl<'a> Stage<'a> {
    fn new(
        pass: &'a Pass<'a>,
        sink_path: Option<&Path>,
        source: &SourceAudio,
    ) -> Result<Self, ConvertError> {
        let settings = pass.settings;
        let out_channels = {
            let wanted = settings.channels.output_channels(source.channels());
            settings
                .format
                .max_channels()
                .map_or(wanted, |max| wanted.min(max))
        };
        let out_rate = settings
            .format
            .resolve_rate(settings.target_rate.unwrap_or(source.rate()));
        let mut stage = Self {
            pass,
            out_channels,
            out_rate,
            mixer: None,
            resampler: None,
            gain: from_db(pass.gain_db) as f32,
            limiter: None,
            meter: None,
            peak: PeakStats::default(),
            sink: None,
            mixed: Vec::new(),
            shaped: Vec::new(),
            limited: Vec::new(),
        };
        stage.retarget(source)?;
        if pass.measure {
            stage.meter = LoudnessMeter::new(out_channels, out_rate);
        }
        if pass.limit {
            stage.limiter = Some(Limiter::new(
                usize::from(out_channels),
                out_rate,
                LIMITER_CEILING,
            ));
        }
        if let Some(path) = sink_path {
            let processed = pass.gain_db != 0.0
                || pass.limit
                || stage.mixer.is_some()
                || stage.resampler.is_some()
                || source.is_dsd();
            let dither = pass.settings.options.dither.enabled(
                out_bits(settings, pass.facts.bits),
                pass.facts.bits,
                processed,
            );
            stage.sink = Some(create_sink(&SinkSpec {
                format: settings.format,
                path,
                channels: out_channels,
                sample_rate: out_rate,
                input_rate: source.rate(),
                source_bits: pass.facts.bits,
                flac: settings.flac_options,
                lossy: settings.lossy_options,
                dither,
                ffmpeg: settings.options.ffmpeg_path.as_deref(),
            })?);
        }
        Ok(stage)
    }

    /// Rebuilds the mixer and resampler for the decoder's current format,
    /// keeping the output format.
    fn retarget(&mut self, source: &SourceAudio) -> Result<(), ConvertError> {
        self.mixer = Mixer::new(source.channels(), self.out_channels);
        self.resampler = if source.rate() == self.out_rate {
            None
        } else {
            Some(
                StreamResampler::new(
                    source.rate(),
                    self.out_rate,
                    usize::from(self.out_channels),
                    self.pass.settings.options.resampler.quality(),
                )
                .ok_or_else(|| {
                    ConvertError::Encode(format!(
                        "cannot resample {} Hz to {} Hz",
                        source.rate(),
                        self.out_rate
                    ))
                })?,
            )
        };
        Ok(())
    }

    /// Everything after the resampler.
    fn emit(&mut self, resampled: &[f32]) -> Result<(), ConvertError> {
        if resampled.is_empty() {
            return Ok(());
        }
        if let Some(meter) = &mut self.meter {
            meter.add(resampled);
        }
        let Some(sink) = &mut self.sink else {
            return Ok(());
        };
        self.shaped.clear();
        self.shaped.extend_from_slice(resampled);
        if self.gain != 1.0 {
            for s in &mut self.shaped {
                *s *= self.gain;
            }
        }
        let out: &[f32] = if let Some(limiter) = &mut self.limiter {
            self.limited.clear();
            limiter.process(&self.shaped, &mut self.limited);
            &self.limited
        } else {
            &self.shaped
        };
        self.peak.observe(out);
        sink.write(out)
    }

    /// Feeds decoded `samples` (in the decoder's current format).
    fn push(&mut self, samples: &[f32]) -> Result<(), ConvertError> {
        let mut mixed = std::mem::take(&mut self.mixed);
        let input = if let Some(mixer) = &self.mixer {
            mixer.process(samples, &mut mixed);
            &mixed[..]
        } else {
            samples
        };
        let result = if let Some(resampler) = &mut self.resampler {
            let out = resampler.process(input);
            self.emit(&out)
        } else {
            self.emit(input)
        };
        self.mixed = mixed;
        result
    }

    /// Flushes the resampler's tail.
    fn drain_resampler(&mut self) -> Result<(), ConvertError> {
        if let Some(resampler) = &mut self.resampler {
            let tail = resampler.flush();
            self.emit(&tail)?;
        }
        Ok(())
    }

    /// Flushes everything and closes the encoder.
    fn finish(mut self) -> Result<(PeakStats, Option<LoudnessMeter>), ConvertError> {
        self.drain_resampler()?;
        if let Some(limiter) = &mut self.limiter {
            self.limited.clear();
            limiter.flush(&mut self.limited);
            self.peak.observe(&self.limited);
            if let Some(sink) = &mut self.sink {
                sink.write(&self.limited)?;
            }
        }
        if let Some(sink) = self.sink.take() {
            sink.finish()?;
        }
        Ok((self.peak, self.meter))
    }
}

/// The depth of the integer samples a format writes; `None` for float and
/// lossy output, which are not quantized here.
fn out_bits(settings: &JobSettings, source_bits: Option<u32>) -> Option<u32> {
    match settings.format {
        OutputFormat::Flac | OutputFormat::Alac => {
            Some(settings.flac_options.bit_depth.resolve(source_bits))
        }
        OutputFormat::Wav16 | OutputFormat::Aiff16 => Some(16),
        OutputFormat::Wav24 | OutputFormat::Aiff24 => Some(24),
        _ => None,
    }
}

/// Runs `pass`, writing the result to `sink_path` (`None`: only measure).
/// `progress` is told the permille done (0..=1000).
///
/// # Errors
/// Cancelled, undecodable, unencodable, or — with the strict option — a source
/// that turns out shorter than it says.
pub fn run(
    ctl: Ctl<'_>,
    pass: &Pass<'_>,
    sink_path: Option<&Path>,
    progress: &dyn Fn(u32),
) -> Result<Outcome, ConvertError> {
    let settings = pass.settings;
    let mut source = SourceAudio::open(
        pass.source,
        &OpenOptions {
            gapless: settings.options.gapless,
            dsd_rate: settings.options.dsd_rate,
            target_rate: settings.target_rate,
        },
    )?;
    let total = source.total_frames();
    let start = pass.window.start.frame(source.rate());
    let window_end = pass.window.end.map(|end| end.frame(source.rate()));
    if start > 0 {
        source.seek_to_frame(start)?;
    }
    // Frames the window should hold, when known.
    let expected = window_end
        .or(total)
        .map(|end| end.min(total.unwrap_or(end)).saturating_sub(start));
    let limit = window_end.map(|end| end.saturating_sub(start));

    let mut stage = Stage::new(pass, sink_path, &source)?;
    let mut buf = vec![0.0f32; CHUNK_SAMPLES - CHUNK_SAMPLES % 16];
    let mut frames = 0u64;
    let mut last_permille = u32::MAX;
    let mut report = |frames: u64, source: &SourceAudio| {
        let permille = match (expected, source.byte_progress()) {
            (Some(total), _) if total > 0 => (frames.saturating_mul(1000) / total).min(999),
            (_, Some((done, len))) if len > 0 => (done.saturating_mul(1000) / len).min(999),
            _ => 0,
        } as u32;
        if permille != last_permille {
            last_permille = permille;
            progress(permille);
        }
    };

    loop {
        ctl.checkpoint()?;
        if limit.is_some_and(|l| frames >= l) {
            break;
        }
        let channels = usize::from(source.channels().max(1));
        // Never read past the window: whole frames only.
        let cap = limit.map_or(buf.len(), |l| {
            let left = (l - frames).saturating_mul(channels as u64);
            usize::try_from(left).unwrap_or(usize::MAX).min(buf.len())
        });
        let cap = cap - cap % channels;
        match source.read(&mut buf[..cap])? {
            ReadResult::End => break,
            ReadResult::Samples {
                samples,
                new_format,
            } => {
                if new_format {
                    // What is already queued belongs to the old format.
                    stage.drain_resampler()?;
                    stage.retarget(&source)?;
                }
                let channels = usize::from(source.channels().max(1));
                let samples = samples - samples % channels;
                frames += (samples / channels) as u64;
                stage.push(&buf[..samples])?;
                report(frames, &source);
            }
        }
    }

    let mut warnings = Vec::new();
    let rate = u64::from(source.rate().max(1));
    let mut missing_ms = expected.and_then(|expected| {
        let missing = expected.saturating_sub(frames);
        // A lossless source decodes to exactly its length; a lossy one only
        // to roughly the length its header estimates.
        let tolerance = if pass.facts.lossless {
            rate / 1000 + 1
        } else {
            (expected / 50).max(rate / 4)
        };
        (missing > tolerance).then(|| missing * 1000 / rate)
    });
    if missing_ms.is_none() && source.truncated() {
        missing_ms = Some(0);
    }
    if let Some(missing_ms) = missing_ms {
        warnings.push(WarningKind::Truncated { missing_ms });
    }
    if settings.options.strict && !warnings.is_empty() {
        return Err(ConvertError::Decode(
            "the source is shorter than it should be (corrupt or truncated)".to_owned(),
        ));
    }
    if frames == 0 {
        return Err(ConvertError::Decode(
            "the source holds no audio in the requested range".to_owned(),
        ));
    }

    let (peak, meter) = stage.finish()?;
    if peak.clipped > 0 && settings.format != OutputFormat::Wav32Float {
        warnings.push(WarningKind::Clipped {
            samples: peak.clipped,
        });
    }
    progress(1000);
    Ok(Outcome {
        peak,
        meter,
        warnings,
    })
}
