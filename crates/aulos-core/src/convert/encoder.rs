// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Output encoders for the local file converter.
//!
//! Pure Rust covers every lossless format: WAV via `hound`, FLAC via
//! `flacenc` (see [`super::flac`]), and AIFF via a small hand-written writer
//! (see [`super::aiff`] — no pure-Rust AIFF-*writing* crate exists, but the
//! container is simple enough that hand-rolling it is far less code than a
//! new dependency).
//!
//! Opus is pure Rust too: the CELT encoder and Ogg Opus muxer of the
//! Symphonia fork (`symphonia-codec-opus`, features `encoder`/`ogg`, the
//! same one rmpd streams with). It takes 48 kHz mono or stereo, which
//! [`OutputFormat::fixed_rate`] and [`OutputFormat::max_channels`] make the
//! pipeline deliver.
//!
//! MP3, AAC/M4A, Ogg Vorbis, and ALAC have no usable pure-Rust encoder as
//! of this writing (the fork only decodes them, and has no MP4 muxer).
//! crates.io was searched (`cargo search`,
//! `cargo info`) for candidates before falling back to `ffmpeg`; every hit
//! (`rusty_mp3`/`rusty_aac`/`rusty_vorbis`/`rusty-opus`, all from the same
//! "Remade-With-Rust" org, plus `shine-rs`, `opus-pure`) was a brand-new,
//! single-maintainer reimplementation of an intricate psychoacoustic
//! codec with suspiciously polished self-marketing ("beats ffmpeg",
//! "bit-exact", "PEAQ-measured") and no real-world track record —
//! exactly the shape of an untrustworthy/AI-slop supply-chain risk, not
//! something to depend on for a production GPL desktop app regardless of
//! its claimed purity. None were adopted. Those four formats fall back to
//! shelling out to the system `ffmpeg` binary instead, where the platform
//! can start one (see
//! `super::ffmpeg`), piping the exact same decoded/resampled `f32`
//! interleaved PCM the pure-Rust sinks below receive — `pipeline`'s
//! decode/resample/write loop never needs to know which kind of sink it's
//! writing to.

use std::io::{BufWriter, Write};
use std::path::Path;

use symphonia_codec_opus::encoder::ogg::OggOpusWriter;

use super::ConvertError;
use super::aiff::AiffSink;
use super::dsp::Quantizer;
use super::flac::{self, FlacSink};
use super::fs::{self, File};

/// Output container/codec choice. The four formats [`Self::requires_ffmpeg`]
/// flags need the system `ffmpeg` binary; every other one is encoded by a
/// pure-Rust sink in this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OutputFormat {
    #[default]
    Flac,
    Wav16,
    Wav24,
    Wav32Float,
    Aiff16,
    Aiff24,
    Mp3,
    Aac,
    Opus,
    OggVorbis,
    Alac,
}

impl OutputFormat {
    pub const ALL: [OutputFormat; 11] = [
        Self::Flac,
        Self::Wav16,
        Self::Wav24,
        Self::Wav32Float,
        Self::Aiff16,
        Self::Aiff24,
        Self::Mp3,
        Self::Aac,
        Self::Opus,
        Self::OggVorbis,
        Self::Alac,
    ];

    /// File extension for this format, used to build output filenames.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav16 | Self::Wav24 | Self::Wav32Float => "wav",
            Self::Aiff16 | Self::Aiff24 => "aiff",
            Self::Mp3 => "mp3",
            // Both AAC-LC and ALAC are conventionally stored in an MP4/M4A
            // container; ffmpeg picks the right one from `-c:a`.
            Self::Aac | Self::Alac => "m4a",
            Self::Opus => "opus",
            Self::OggVorbis => "ogg",
        }
    }

    /// True for the formats with no usable pure-Rust encoder (see the
    /// module docs) — these need an `ffmpeg`, probed once and cached by
    /// [`super::ffmpeg::detect`].
    pub fn requires_ffmpeg(self) -> bool {
        matches!(self, Self::Mp3 | Self::Aac | Self::OggVorbis | Self::Alac)
    }

    /// Whether this platform can write the format at all: every format
    /// except the `ffmpeg` ones where no `ffmpeg` can run (see
    /// [`super::ffmpeg::SUPPORTED`]).
    #[must_use]
    pub fn is_available(self) -> bool {
        !self.requires_ffmpeg() || super::ffmpeg::SUPPORTED
    }

    /// The output sample rate the encoder requires, whatever the job asks
    /// for: Opus is always encoded at 48 kHz.
    #[must_use]
    pub fn fixed_rate(self) -> Option<u32> {
        (self == Self::Opus).then_some(OPUS_RATE)
    }

    /// The most channels the encoder takes; more are downmixed to stereo.
    #[must_use]
    pub fn max_channels(self) -> Option<u16> {
        (self == Self::Opus).then_some(2)
    }

    /// The closed set of rates the encoder can write, if it is not "any".
    fn rate_list(self) -> Option<&'static [u32]> {
        match self {
            Self::Opus => Some(&[OPUS_RATE]),
            // MPEG-1/2/2.5 Layer III.
            Self::Mp3 => Some(&[
                8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
            ]),
            // ffmpeg's native AAC encoder (the MPEG-4 sampling-frequency table).
            Self::Aac => Some(&[
                7_350, 8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000,
                64_000, 88_200, 96_000,
            ]),
            // libvorbis accepts 8-192 kHz; the table lists the usual rates.
            Self::OggVorbis => Some(&[
                8_000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400,
                192_000,
            ]),
            _ => None,
        }
    }

    /// Whether the encoder can write `rate` (every format takes a rate that
    /// is in [`Self::rate_list`]; the lossless ones take any up to what the
    /// container holds).
    #[must_use]
    pub fn supports_rate(self, rate: u32) -> bool {
        match self.rate_list() {
            Some(list) => list.contains(&rate),
            None => (1..=flac::MAX_RATE).contains(&rate),
        }
    }

    /// The rate the encoder will really be fed for a job that asks for
    /// `requested`: the request itself when supported, otherwise the nearest
    /// supported rate that does not exceed it within the same family
    /// (44.1 or 48 kHz), so a converted file never silently plays at a
    /// different speed or quality than the UI says.
    #[must_use]
    pub fn resolve_rate(self, requested: u32) -> u32 {
        if let Some(fixed) = self.fixed_rate() {
            return fixed;
        }
        if self.supports_rate(requested) {
            return requested;
        }
        let Some(list) = self.rate_list() else {
            return requested.clamp(1, flac::MAX_RATE);
        };
        let family_441 = requested.is_multiple_of(11_025);
        let same_family = |r: &&u32| r.is_multiple_of(11_025) == family_441;
        list.iter()
            .filter(same_family)
            .filter(|r| **r <= requested)
            .max()
            .or_else(|| list.iter().filter(|r| **r <= requested).max())
            .or_else(|| list.first())
            .copied()
            .unwrap_or(requested)
    }

    /// Whether [`FlacOptions::bit_depth`] decides the output depth of the
    /// format (FLAC and ALAC; the others have a depth of their own).
    #[must_use]
    pub fn has_selectable_depth(self) -> bool {
        matches!(self, Self::Flac | Self::Alac)
    }
}

/// The only input rate the Opus encoder takes.
const OPUS_RATE: u32 = 48_000;

/// FLAC and ALAC output bit depth: either auto-picked from the source (see
/// [`flac_bit_depth_auto`]) or forced regardless of the source's own depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FlacBitDepth {
    #[default]
    Auto,
    Bits16,
    Bits24,
}

impl FlacBitDepth {
    pub fn resolve(self, source_bits: Option<u32>) -> u32 {
        match self {
            Self::Auto => flac_bit_depth_auto(source_bits),
            Self::Bits16 => 16,
            Self::Bits24 => 24,
        }
    }
}

/// Lossless-encoder knobs (FLAC; ALAC takes the bit depth), persisted in
/// [`crate::config::Config`] and captured onto a job's [`super::JobSettings`]
/// like everything else there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FlacOptions {
    pub bit_depth: FlacBitDepth,
    /// 0 (fastest, largest output) .. 8 (slowest, smallest output),
    /// mirroring the reference FLAC encoder's `-0`..`-8` scale — see
    /// [`super::flac::tune`] for what it actually maps to.
    pub compression_level: u8,
}

impl Default for FlacOptions {
    fn default() -> Self {
        Self {
            bit_depth: FlacBitDepth::default(),
            compression_level: 5,
        }
    }
}

/// MP3 encoding mode: constant or variable bitrate (`ffmpeg`'s `-b:a` vs
/// `libmp3lame`'s `-q:a`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mp3Mode {
    /// Constant bitrate, in kbps (e.g. 320).
    Cbr(u32),
    /// VBR quality, 0 (best/largest) to 9 (worst/smallest) —
    /// `libmp3lame`'s `-q:a` scale.
    Vbr(u32),
}

impl Default for Mp3Mode {
    fn default() -> Self {
        Self::Vbr(2)
    }
}

/// Opus rate control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OpusMode {
    /// Variable bitrate around the target (best quality per byte).
    #[default]
    Vbr,
    /// VBR with a bit reservoir keeping the short-term rate near the target
    /// (libopus's "constrained VBR"; good for streaming).
    ConstrainedVbr,
    /// Every packet the same size.
    Cbr,
}

/// Per-format lossy quality/bitrate knobs (MP3, AAC, Opus, Ogg Vorbis),
/// persisted in [`crate::config::Config`] and captured onto a job's
/// [`super::JobSettings`]. Formats a given field doesn't apply to simply
/// ignore it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LossyOptions {
    pub mp3_mode: Mp3Mode,
    /// AAC bitrate, kbps.
    pub aac_bitrate_kbps: u32,
    /// Opus bitrate, kbps (the encoder takes 6..=510; speech-grade presets
    /// start at 24).
    pub opus_bitrate_kbps: u32,
    pub opus_mode: OpusMode,
    /// Ogg Vorbis quality, `libvorbis`'s `-q:a` scale (-1.0 lowest ..
    /// 10.0 highest).
    pub vorbis_quality: f32,
}

impl Default for LossyOptions {
    fn default() -> Self {
        Self {
            mp3_mode: Mp3Mode::default(),
            aac_bitrate_kbps: 192,
            opus_bitrate_kbps: 160,
            opus_mode: OpusMode::default(),
            vorbis_quality: 6.0,
        }
    }
}

/// Sink for interleaved `f32` PCM frames, writing an encoded output file.
/// Implementations buffer as needed internally; [`SampleSink::finish`]
/// flushes and finalizes the file.
pub trait SampleSink: Send {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError>;
    fn finish(self: Box<Self>) -> Result<(), ConvertError>;
}

/// Picks the FLAC bits-per-sample to encode at when [`FlacBitDepth::Auto`]
/// applies, from the source's reported bit depth (`None` for formats
/// symphonia doesn't expose one for, e.g. lossy sources being transcoded
/// to a lossless container).
fn flac_bit_depth_auto(source_bits: Option<u32>) -> u32 {
    match source_bits {
        Some(bits) if bits <= 16 => 16,
        _ => 24,
    }
}

/// Everything a sink needs to know about the stream it will receive.
#[derive(Debug, Clone, Copy)]
pub struct SinkSpec<'a> {
    pub format: OutputFormat,
    pub path: &'a Path,
    pub channels: u16,
    /// The rate of the PCM handed to the sink (already resolved with
    /// [`OutputFormat::resolve_rate`]).
    pub sample_rate: u32,
    /// The rate of the original source (informational: Opus records it).
    pub input_rate: u32,
    /// The source's bit depth, for [`FlacBitDepth::Auto`].
    pub source_bits: Option<u32>,
    pub flac: FlacOptions,
    pub lossy: LossyOptions,
    /// Add TPDF dither when quantizing to a fixed-point depth.
    pub dither: bool,
    /// The ffmpeg binary the user configured (`None`: search for one).
    pub ffmpeg: Option<&'a Path>,
}

/// Creates the [`SampleSink`] for `spec.format` at `spec.path`.
pub fn create_sink(spec: &SinkSpec<'_>) -> Result<Box<dyn SampleSink>, ConvertError> {
    let SinkSpec {
        format,
        path,
        channels,
        sample_rate,
        ..
    } = *spec;
    if format.requires_ffmpeg() {
        let sink = super::ffmpeg::spawn_encoder(spec)?;
        return Ok(Box::new(sink));
    }

    match format {
        OutputFormat::Flac => Ok(Box::new(FlacSink::create(
            path,
            channels,
            sample_rate,
            spec.flac.bit_depth.resolve(spec.source_bits),
            spec.flac.compression_level,
            spec.dither,
        )?)),
        OutputFormat::Wav16 | OutputFormat::Wav24 | OutputFormat::Wav32Float => {
            let depth = match format {
                OutputFormat::Wav16 => WavDepth::I16,
                OutputFormat::Wav24 => WavDepth::I24,
                _ => WavDepth::F32,
            };
            let bits = match depth {
                WavDepth::I16 => 16,
                WavDepth::I24 => 24,
                WavDepth::F32 => 32,
            };
            let wav_spec = hound::WavSpec {
                channels,
                sample_rate,
                bits_per_sample: bits,
                sample_format: match depth {
                    WavDepth::F32 => hound::SampleFormat::Float,
                    WavDepth::I16 | WavDepth::I24 => hound::SampleFormat::Int,
                },
            };
            let writer = hound::WavWriter::new(BufWriter::new(fs::create(path)?), wav_spec)
                .map_err(|e| ConvertError::Encode(format!("cannot create WAV file: {e}")))?;
            Ok(Box::new(WavSink {
                writer,
                depth,
                quantizer: Quantizer::new(u32::from(bits), spec.dither),
                bytes: 0,
            }))
        }
        OutputFormat::Aiff16 | OutputFormat::Aiff24 => {
            let bits = if format == OutputFormat::Aiff16 {
                16
            } else {
                24
            };
            Ok(Box::new(AiffSink::create(
                path,
                channels,
                sample_rate,
                bits,
                spec.dither,
            )?))
        }
        OutputFormat::Opus => Ok(Box::new(OpusSink::create(
            path,
            channels,
            sample_rate,
            spec.input_rate,
            spec.lossy,
        )?)),
        OutputFormat::Mp3 | OutputFormat::Aac | OutputFormat::OggVorbis | OutputFormat::Alac => {
            unreachable!("requires_ffmpeg formats are handled above")
        }
    }
}

/// Ogg Opus through the Symphonia fork's encoder (at the chosen bitrate and
/// rate-control mode, default complexity). Takes 48 kHz mono or stereo PCM — the
/// pipeline resamples and downmixes to that (see
/// [`OutputFormat::fixed_rate`]).
struct OpusSink {
    writer: OggOpusWriter<BufWriter<File>>,
}

impl OpusSink {
    fn create(
        path: &Path,
        channels: u16,
        sample_rate: u32,
        input_rate: u32,
        options: LossyOptions,
    ) -> Result<Self, ConvertError> {
        use symphonia_codec_opus::encoder::{BitrateMode, EncoderConfig, MAX_BITRATE, MIN_BITRATE};

        if sample_rate != OPUS_RATE {
            return Err(ConvertError::Encode(format!(
                "Opus needs {OPUS_RATE} Hz input, got {sample_rate} Hz"
            )));
        }
        let channels = u8::try_from(channels)
            .ok()
            .filter(|c| (1..=2).contains(c))
            .ok_or_else(|| {
                ConvertError::Encode(format!("Opus takes 1 or 2 channels, got {channels}"))
            })?;
        let bitrate = options
            .opus_bitrate_kbps
            .saturating_mul(1000)
            .clamp(MIN_BITRATE, MAX_BITRATE);
        let mut config = EncoderConfig::new(channels, bitrate);
        config.mode = match options.opus_mode {
            OpusMode::Vbr => BitrateMode::Vbr,
            OpusMode::ConstrainedVbr => BitrateMode::ConstrainedVbr,
            OpusMode::Cbr => BitrateMode::Cbr,
        };
        // `OpusHead` records the original rate (informational; players
        // always decode at 48 kHz).
        let writer = OggOpusWriter::new(
            BufWriter::new(fs::create(path)?),
            ogg_serial(path),
            config,
            input_rate,
            &[],
        )?;
        Ok(Self { writer })
    }
}

/// The Ogg stream serial number for `path`: any value is valid for a
/// single-stream file, but distinct files get distinct ones so they can be
/// chained.
fn ogg_serial(path: &Path) -> u32 {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    hasher.finish() as u32
}

impl SampleSink for OpusSink {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError> {
        Ok(self.writer.write_samples(interleaved)?)
    }

    fn finish(self: Box<Self>) -> Result<(), ConvertError> {
        Ok(self.writer.finish()?.flush()?)
    }
}

#[derive(Clone, Copy)]
enum WavDepth {
    I16,
    I24,
    F32,
}

struct WavSink {
    writer: hound::WavWriter<BufWriter<File>>,
    depth: WavDepth,
    quantizer: Quantizer,
    /// Sample bytes written so far (the RIFF sizes are 32-bit).
    bytes: u64,
}

/// The most sample bytes a WAV holds with 32-bit RIFF sizes, less headers.
const WAV_MAX_DATA_BYTES: u64 = u32::MAX as u64 - 1024;

impl SampleSink for WavSink {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError> {
        let width = match self.depth {
            WavDepth::I16 => 2,
            WavDepth::I24 => 3,
            WavDepth::F32 => 4,
        };
        self.bytes += interleaved.len() as u64 * width;
        // Refuse rather than let the RIFF sizes wrap into a corrupt file.
        if self.bytes > WAV_MAX_DATA_BYTES {
            return Err(ConvertError::Encode(
                "WAV files cannot exceed 4 GiB; use FLAC for this much audio".to_owned(),
            ));
        }
        for &sample in interleaved {
            let result = match self.depth {
                WavDepth::I16 => self
                    .writer
                    .write_sample(self.quantizer.quantize(sample) as i16),
                WavDepth::I24 => self.writer.write_sample(self.quantizer.quantize(sample)),
                WavDepth::F32 => self.writer.write_sample(sample),
            };
            result.map_err(|e| ConvertError::Encode(format!("WAV write failed: {e}")))?;
        }
        Ok(())
    }

    fn finish(self: Box<Self>) -> Result<(), ConvertError> {
        self.writer
            .finalize()
            .map_err(|e| ConvertError::Encode(format!("WAV finalize failed: {e}")))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// One second of 440 Hz sine at 44.1 kHz mono, as interleaved `f32`.
    fn sine_1s() -> Vec<f32> {
        sine(44_100, 1.0)
    }

    fn sine(rate: u32, seconds: f32) -> Vec<f32> {
        (0..(rate as f32 * seconds) as u32)
            .map(|i| (TAU * 440.0 * i as f32 / rate as f32).sin() * 0.5)
            .collect()
    }

    fn spec<'a>(format: OutputFormat, path: &'a Path, channels: u16, rate: u32) -> SinkSpec<'a> {
        SinkSpec {
            format,
            path,
            channels,
            sample_rate: rate,
            input_rate: rate,
            source_bits: Some(16),
            flac: FlacOptions::default(),
            lossy: LossyOptions::default(),
            dither: false,
            ffmpeg: None,
        }
    }

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("aulos-convert-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Decodes `path` with symphonia: `(rate, channels, interleaved samples)`.
    fn decode_pcm(path: &Path) -> (u32, usize, Vec<f32>) {
        use symphonia::core::codecs::audio::AudioDecoderOptions;
        use symphonia::core::formats::{FormatOptions, TrackType};
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;

        let file = File::open(path).expect("reopen encoded file");
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut reader = playcore::format::probe()
            .probe(
                &Default::default(),
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .expect("probe encoded file");
        let track = reader
            .default_track(TrackType::Audio)
            .expect("audio track in encoded file");
        let track_id = track.id;
        let symphonia::core::codecs::CodecParameters::Audio(audio) =
            track.codec_params.as_ref().expect("audio codec params")
        else {
            panic!("expected audio codec params");
        };
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(audio, &AudioDecoderOptions::default())
            .expect("make decoder");

        let (mut rate, mut channels) = (0, 0);
        let mut samples = Vec::new();
        while let Ok(Some(packet)) = reader.next_packet() {
            if packet.track_id != track_id {
                continue;
            }
            if let Ok(decoded) = decoder.decode(&packet) {
                rate = decoded.spec().rate();
                channels = decoded.spec().channels().count();
                let mut block = Vec::new();
                decoded.copy_to_vec_interleaved::<f32>(&mut block);
                samples.extend_from_slice(&block);
            }
        }
        (rate, channels, samples)
    }

    fn encode(spec: &SinkSpec<'_>, samples: &[f32], chunk: usize) {
        let mut sink = create_sink(spec).unwrap();
        for piece in samples.chunks(chunk) {
            sink.write(piece).unwrap();
        }
        sink.finish().unwrap();
    }

    #[test]
    fn wav16_roundtrip_preserves_frame_count() {
        let dir = scratch_dir("wav16");
        let path = dir.join("sine.wav");
        let samples = sine_1s();
        encode(&spec(OutputFormat::Wav16, &path, 1, 44_100), &samples, 4096);
        let (rate, channels, decoded) = decode_pcm(&path);
        assert_eq!((rate, channels, decoded.len()), (44_100, 1, samples.len()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flac_roundtrip_is_bit_exact_for_16_bit() {
        let dir = scratch_dir("flac16");
        let path = dir.join("sine.flac");
        let samples = sine_1s();
        encode(&spec(OutputFormat::Flac, &path, 1, 44_100), &samples, 4096);
        let (rate, channels, decoded) = decode_pcm(&path);
        assert_eq!((rate, channels, decoded.len()), (44_100, 1, samples.len()));
        // 16-bit quantization of the source, undone by the decoder's scaling.
        let mut q = Quantizer::new(16, false);
        for (src, out) in samples.iter().zip(&decoded) {
            assert_eq!(q.quantize(*src), (out * 32768.0).round() as i32);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flac_above_96khz_round_trips_with_the_real_rate() {
        // `flacenc` itself rejects these rates; the sink must still write a
        // valid stream whose STREAMINFO and frame headers name the real one.
        for rate in [176_400u32, 192_000, 352_800] {
            let dir = scratch_dir(&format!("flac-hires-{rate}"));
            let path = dir.join("hires.flac");
            let samples: Vec<f32> = sine(rate, 0.5).into_iter().flat_map(|s| [s, -s]).collect();
            let mut sp = spec(OutputFormat::Flac, &path, 2, rate);
            sp.source_bits = Some(24);
            encode(&sp, &samples, 5000);
            let (got_rate, channels, decoded) = decode_pcm(&path);
            assert_eq!(got_rate, rate);
            assert_eq!(channels, 2);
            assert_eq!(decoded.len(), samples.len());
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn flac_output_is_independent_of_write_chunking() {
        // The sink encodes block by block as samples arrive; chunk sizes
        // that straddle block boundaries (and a short final block) must
        // produce exactly the bytes a single write does.
        let dir = scratch_dir("flacchunk");
        let samples: Vec<f32> = sine_1s().into_iter().chain(sine_1s()).collect();
        let whole = dir.join("whole.flac");
        let chunked = dir.join("chunked.flac");
        encode(
            &spec(OutputFormat::Flac, &whole, 2, 44_100),
            &samples,
            samples.len(),
        );
        encode(
            &spec(OutputFormat::Flac, &chunked, 2, 44_100),
            &samples,
            1234,
        );
        assert_eq!(
            std::fs::read(&whole).unwrap(),
            std::fs::read(&chunked).unwrap()
        );
        assert_eq!(decode_pcm(&chunked).2.len(), samples.len());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flac_compression_levels_all_round_trip_and_higher_is_not_larger() {
        let dir = scratch_dir("flaclevels");
        // Noise-over-tones: compressible, but not trivially so.
        let mut seed = 1u32;
        let samples: Vec<f32> = sine(44_100, 1.0)
            .into_iter()
            .flat_map(|s| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 16) as f32 / 65_536.0 - 0.5;
                [s + noise * 0.01, s * 0.7 - noise * 0.01]
            })
            .collect();
        let mut sizes = Vec::new();
        for level in 0..=8u8 {
            let path = dir.join(format!("level{level}.flac"));
            let mut sp = spec(OutputFormat::Flac, &path, 2, 44_100);
            sp.flac.compression_level = level;
            encode(&sp, &samples, 4096);
            assert_eq!(decode_pcm(&path).2.len(), samples.len(), "level {level}");
            sizes.push(std::fs::metadata(&path).unwrap().len());
        }
        assert!(
            sizes[8] < sizes[0],
            "level 8 should beat level 0, got {sizes:?}"
        );
        assert!(
            sizes[5] < sizes[0],
            "level 5 should beat level 0, got {sizes:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn flac_bit_depth_forced_24_ignores_16_bit_source_hint() {
        let dir = scratch_dir("flac24");
        let path = dir.join("sine.flac");
        let mut sp = spec(OutputFormat::Flac, &path, 1, 44_100);
        sp.source_bits = Some(16);
        sp.flac.bit_depth = FlacBitDepth::Bits24;
        encode(&sp, &sine_1s(), 4096);
        // STREAMINFO: bits per sample - 1 spans the low bit of byte 20 and
        // the top four bits of byte 21.
        let bytes = std::fs::read(&path).unwrap();
        let bits = (((bytes[20] & 1) << 4) | (bytes[21] >> 4)) + 1;
        assert_eq!(bits, 24);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dither_changes_the_low_bits_but_not_the_level() {
        let dir = scratch_dir("dither");
        let samples: Vec<f32> = vec![0.25; 8192];
        let plain = dir.join("plain.wav");
        let dithered = dir.join("dithered.wav");
        encode(
            &spec(OutputFormat::Wav16, &plain, 1, 44_100),
            &samples,
            4096,
        );
        let mut sp = spec(OutputFormat::Wav16, &dithered, 1, 44_100);
        sp.dither = true;
        encode(&sp, &samples, 4096);
        let a = decode_pcm(&plain).2;
        let b = decode_pcm(&dithered).2;
        assert!(a.iter().all(|s| *s == a[0]));
        assert!(b.iter().any(|s| *s != b[0]));
        let mean = b.iter().sum::<f32>() / b.len() as f32;
        assert!(
            (mean - 0.25).abs() < 1e-3,
            "dither must not bias the signal: {mean}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn aiff16_roundtrip_preserves_frame_count_and_header() {
        let dir = scratch_dir("aiff16");
        let path = dir.join("sine.aiff");
        let samples = sine_1s();
        encode(
            &spec(OutputFormat::Aiff16, &path, 1, 44_100),
            &samples,
            4096,
        );

        // Header correctness read directly off the bytes we wrote.
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 18);
        assert_eq!(u16::from_be_bytes(bytes[20..22].try_into().unwrap()), 1);
        assert_eq!(
            u32::from_be_bytes(bytes[22..26].try_into().unwrap()),
            samples.len() as u32
        );
        assert_eq!(u16::from_be_bytes(bytes[26..28].try_into().unwrap()), 16);
        assert_eq!(&bytes[38..42], b"SSND");
        assert_eq!(
            u32::from_be_bytes(bytes[42..46].try_into().unwrap()) as u64,
            8 + samples.len() as u64 * 2
        );
        assert_eq!(
            u32::from_be_bytes(bytes[4..8].try_into().unwrap()) as u64,
            bytes.len() as u64 - 8
        );

        let (rate, channels, decoded) = decode_pcm(&path);
        assert_eq!((rate, channels), (44_100, 1));
        assert!(decoded.len().abs_diff(samples.len()) <= 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn aiff24_odd_data_length_is_padded_and_counted_in_form_size() {
        // Mono 24-bit => 3 bytes/frame, so an odd frame count makes the
        // SSND payload odd-length and exercises the pad-byte path.
        let dir = scratch_dir("aiff24");
        let path = dir.join("sine24.aiff");
        let samples: Vec<f32> = sine_1s().into_iter().take(4_001).collect();
        encode(
            &spec(OutputFormat::Aiff24, &path, 1, 44_100),
            &samples,
            4096,
        );

        let bytes = std::fs::read(&path).unwrap();
        let ssnd_size = u32::from_be_bytes(bytes[42..46].try_into().unwrap());
        assert_eq!(ssnd_size as u64, 8 + 4_001 * 3);
        assert_eq!(ssnd_size % 2, 1, "test needs an odd SSND payload");
        // The pad byte is physically there and FORM's size covers it.
        assert_eq!(bytes.len() % 2, 0);
        let form_size = u32::from_be_bytes(bytes[4..8].try_into().unwrap());
        assert_eq!(form_size as u64, bytes.len() as u64 - 8);

        let (_, _, decoded) = decode_pcm(&path);
        assert!(decoded.len().abs_diff(samples.len()) <= 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rates_are_resolved_to_what_the_encoder_can_write() {
        // MP3 tops out at 48 kHz and keeps the 44.1/48 family.
        assert_eq!(OutputFormat::Mp3.resolve_rate(96_000), 48_000);
        assert_eq!(OutputFormat::Mp3.resolve_rate(88_200), 44_100);
        assert_eq!(OutputFormat::Mp3.resolve_rate(44_100), 44_100);
        assert_eq!(OutputFormat::Mp3.resolve_rate(192_000), 48_000);
        assert_eq!(OutputFormat::Mp3.resolve_rate(100), 8_000);
        assert_eq!(OutputFormat::Aac.resolve_rate(192_000), 96_000);
        assert_eq!(OutputFormat::Aac.resolve_rate(88_200), 88_200);
        assert_eq!(OutputFormat::Opus.resolve_rate(44_100), 48_000);
        assert_eq!(OutputFormat::Flac.resolve_rate(352_800), 352_800);
        assert_eq!(OutputFormat::Flac.resolve_rate(1_000_000), 655_350);
        assert!(OutputFormat::Flac.supports_rate(192_000));
        assert!(!OutputFormat::Mp3.supports_rate(96_000));
    }

    #[test]
    fn opus_record_the_input_rate_and_decode_at_48k() {
        let dir = scratch_dir("opus");
        let path = dir.join("sine.opus");
        let samples = sine(48_000, 1.0);
        let mut sp = spec(OutputFormat::Opus, &path, 1, 48_000);
        sp.input_rate = 96_000;
        encode(&sp, &samples, 4096);
        let bytes = std::fs::read(&path).unwrap();
        let head = bytes
            .windows(8)
            .position(|w| w == b"OpusHead")
            .expect("OpusHead packet");
        let input_rate = u32::from_le_bytes(bytes[head + 12..head + 16].try_into().unwrap());
        assert_eq!(input_rate, 96_000);
        assert_eq!(decode_pcm(&path).0, 48_000);
        std::fs::remove_dir_all(&dir).ok();
    }
}
