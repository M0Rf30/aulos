// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The converter's decoder: the playback decoder (`playcore`), so a file
//! converts exactly as it plays — every container and codec, DSD decimated to
//! PCM, WavPack hybrid correction files, gapless trimming — behind the small
//! interface the transcode loop needs.
//!
//! Positions are integer frames of the decoded stream's own rate. The decoder
//! seeks by seconds and truncates, so a frame is asked for by its middle:
//! that lands on exactly that frame whatever the rate.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use playcore::decoder::{DecoderOptions, SymphoniaDecoder};

use super::fs;
use super::{ConvertError, JobKind, SourceInfo};

/// How to open a source.
#[derive(Debug, Clone, Copy)]
pub struct OpenOptions {
    /// Trim the encoder delay/padding the source flags.
    pub gapless: bool,
    /// The PCM rate wanted for DSD in the 44.1 kHz family.
    pub dsd_rate: u32,
    /// The rate the job will write, when it asked for one: a DSD source is
    /// decimated straight to it when it can be.
    pub target_rate: Option<u32>,
}

/// What a probe says about the source's samples.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Facts {
    /// Bits per sample; `None` for lossy codecs and DSD.
    pub bits: Option<u32>,
    /// A lossless source decodes to exactly as many frames as it says.
    pub lossless: bool,
    /// Length in seconds, when known.
    pub seconds: Option<f64>,
}

impl Facts {
    #[must_use]
    pub fn probe(path: &Path) -> Self {
        SourceInfo::probe(path, JobKind::Convert).map_or_else(Self::default, |info| Self {
            bits: info.bit_depth,
            lossless: info.lossless,
            seconds: info.duration.map(|d| d.as_secs_f64()),
        })
    }
}

/// The decoder, positioned by frames.
pub struct SourceAudio {
    decoder: SymphoniaDecoder,
    rate: u32,
    channels: u16,
    generation: u64,
    is_dsd: bool,
    /// Bytes of the file consumed so far and its length, for sources whose
    /// duration is unknown.
    bytes: Option<(Arc<AtomicU64>, u64)>,
}

/// What [`SourceAudio::read`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadResult {
    /// The end of the stream.
    End,
    /// `samples` interleaved samples; `new_format` when the stream's rate or
    /// channel count changed with them (see [`SourceAudio::rate`]).
    Samples { samples: usize, new_format: bool },
}

impl SourceAudio {
    /// Opens `path`.
    ///
    /// # Errors
    /// The file cannot be opened or holds no audio this build can decode.
    pub fn open(path: &Path, options: &OpenOptions) -> Result<Self, ConvertError> {
        let decoder_options = DecoderOptions {
            gapless: options.gapless,
        };
        #[cfg(not(target_arch = "wasm32"))]
        let (mut decoder, bytes) = {
            let is_wavpack = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wv"));
            if is_wavpack {
                // Picks up a `.wvc` correction file next to it.
                (
                    SymphoniaDecoder::open(path, decoder_options).map_err(decode_error)?,
                    None,
                )
            } else {
                open_counted(path, decoder_options)?
            }
        };
        #[cfg(target_arch = "wasm32")]
        let (mut decoder, bytes) = open_counted(path, decoder_options)?;

        let is_dsd = decoder.is_dsd();
        if is_dsd {
            let wanted = options
                .target_rate
                .unwrap_or_else(|| family_rate(decoder.sample_rate(), options.dsd_rate));
            let rate = pick_dsd_rate(decoder.sample_rate(), wanted).ok_or_else(|| {
                ConvertError::Decode(format!(
                    "unsupported DSD sample rate {} Hz",
                    decoder.sample_rate()
                ))
            })?;
            decoder.enable_pcm_conversion(rate).map_err(decode_error)?;
        }
        Ok(Self {
            rate: decoder.sample_rate(),
            channels: u16::from(decoder.channels()),
            generation: decoder.format_generation(),
            decoder,
            is_dsd,
            bytes,
        })
    }

    /// The decoded stream's sample rate (for DSD, the PCM rate it was
    /// decimated to).
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }

    #[must_use]
    pub fn is_dsd(&self) -> bool {
        self.is_dsd
    }

    /// The stream's length in frames, when the container says.
    #[must_use]
    pub fn total_frames(&self) -> Option<u64> {
        self.decoder
            .duration()
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| (d * f64::from(self.rate)).round() as u64)
    }

    /// How far through the file's bytes decoding is, as `(done, length)`.
    #[must_use]
    pub fn byte_progress(&self) -> Option<(u64, u64)> {
        self.bytes
            .as_ref()
            .map(|(done, len)| (done.load(Ordering::Relaxed), *len))
    }

    /// Whether the file ended in the middle of its data.
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.decoder.truncated()
    }

    /// Positions the next [`Self::read`] at exactly `frame`.
    ///
    /// # Errors
    /// The source cannot seek there.
    pub fn seek_to_frame(&mut self, frame: u64) -> Result<(), ConvertError> {
        let middle = (frame as f64 + 0.5) / f64::from(self.rate);
        self.decoder.seek(middle).map_err(decode_error)
    }

    /// Fills `buf` with interleaved samples.
    ///
    /// # Errors
    /// The decoder failed beyond recovery (single corrupt packets are skipped
    /// by the decoder: count the frames to notice).
    pub fn read(&mut self, buf: &mut [f32]) -> Result<ReadResult, ConvertError> {
        let samples = self.decoder.read(buf).map_err(decode_error)?;
        let generation = self.decoder.format_generation();
        let new_format = generation != self.generation;
        if new_format {
            self.generation = generation;
            self.rate = self.decoder.sample_rate();
            self.channels = u16::from(self.decoder.channels());
        }
        if samples == 0 && !new_format {
            Ok(ReadResult::End)
        } else {
            Ok(ReadResult::Samples {
                samples,
                new_format,
            })
        }
    }
}

fn decode_error(e: playcore::error::Error) -> ConvertError {
    ConvertError::Decode(e.to_string())
}

/// Bytes read so far and the file's length.
type ByteCounter = (Arc<AtomicU64>, u64);

/// Opens `path` through a reader that counts the bytes it hands out.
fn open_counted(
    path: &Path,
    options: DecoderOptions,
) -> Result<(SymphoniaDecoder, Option<ByteCounter>), ConvertError> {
    let file = fs::open(path)?;
    let len = fs::len(path)?;
    let done = Arc::new(AtomicU64::new(0));
    let reader = CountingFile {
        inner: file,
        done: Arc::clone(&done),
    };
    let ext = path.extension().and_then(|e| e.to_str());
    let decoder =
        SymphoniaDecoder::open_reader(reader, Some(len), ext, options).map_err(decode_error)?;
    Ok((decoder, Some((done, len))))
}

/// A reader that tracks its position in a shared counter.
struct CountingFile {
    inner: fs::File,
    done: Arc<AtomicU64>,
}

impl Read for CountingFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl Seek for CountingFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let at = self.inner.seek(pos)?;
        self.done.store(at, Ordering::Relaxed);
        Ok(at)
    }
}

/// `preferred` (given for the 44.1 kHz family) scaled to the family of a DSD
/// stream at `dsd_rate`.
fn family_rate(dsd_rate: u32, preferred: u32) -> u32 {
    if dsd_rate.is_multiple_of(44_100) {
        preferred
    } else {
        (u64::from(preferred) * 48_000 / 44_100) as u32
    }
}

/// The PCM rate to decimate a DSD stream at `dsd_rate` to: the decimator takes
/// `dsd_rate / n` for an even `n` of at least 8; this is the one closest to
/// `wanted` (a tie goes to the higher rate).
#[must_use]
pub fn pick_dsd_rate(dsd_rate: u32, wanted: u32) -> Option<u32> {
    let wanted = f64::from(wanted.max(1));
    (4..=(dsd_rate / 16))
        .map(|half| half * 2)
        .filter(|n| dsd_rate.is_multiple_of(*n))
        .map(|n| dsd_rate / n)
        .min_by(|a, b| {
            let distance = |r: &u32| (f64::from(*r) / wanted).ln().abs();
            distance(a)
                .partial_cmp(&distance(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.cmp(a))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ALAC states its depth only in the codec's magic cookie; FLAC "Auto"
    /// needs it to keep a 16-bit source at 16 bits instead of padding to 24.
    #[test]
    fn alac_sources_report_their_bit_depth() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/probe");
        for (name, depth) in [("alac16.m4a", 16), ("alac24.m4a", 24)] {
            assert_eq!(Facts::probe(&dir.join(name)).bits, Some(depth), "{name}");
        }
    }

    #[test]
    fn dsd_rates_are_even_divisors_of_at_least_eight() {
        // DSD64 → the usual PCM rates.
        assert_eq!(pick_dsd_rate(2_822_400, 176_400), Some(176_400));
        assert_eq!(pick_dsd_rate(2_822_400, 44_100), Some(44_100));
        assert_eq!(pick_dsd_rate(2_822_400, 352_800), Some(352_800));
        // 48 kHz does not divide the 44.1 family: the nearest rate that does.
        let rate = pick_dsd_rate(2_822_400, 48_000).unwrap();
        assert!((rate as i64 - 48_000).abs() < 5_000, "{rate}");
        assert_eq!(2_822_400 % rate, 0);
        // DSD128 at 176.4 kHz is a ratio of 32.
        assert_eq!(pick_dsd_rate(5_644_800, 176_400), Some(176_400));
        // 48 kHz family.
        assert_eq!(pick_dsd_rate(3_072_000, 192_000), Some(192_000));
    }

    #[test]
    fn the_preferred_dsd_rate_follows_the_stream_family() {
        assert_eq!(family_rate(2_822_400, 176_400), 176_400);
        assert_eq!(family_rate(3_072_000, 176_400), 192_000);
    }
}
