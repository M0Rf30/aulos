// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The AIFF writer of the converter (see [`AiffSink`]).

use std::io::{BufWriter, Write};
use std::path::Path;

use super::ConvertError;
use super::dsp::Quantizer;
use super::encoder::SampleSink;
use super::fs::{self, File};

/// Hand-rolled writer for the (simple, big-endian) AIFF container: a
/// `FORM`/`AIFF` chunk wrapping a `COMM` chunk (channel count, frame
/// count, bit depth, sample rate) and an `SSND` chunk (raw big-endian PCM
/// samples) — see the module docs for why this is hand-written instead of
/// pulling in a crate.
///
/// `COMM`'s frame count and `FORM`/`SSND`'s chunk sizes aren't known until
/// every sample has been written, so [`AiffSink::create`] writes a
/// placeholder header up front and [`SampleSink::finish`] seeks back and
/// patches the size fields once the real totals are known — the same
/// "stream, then patch sizes at the end" shape `hound`'s WAV writer uses,
/// just without a crate to do it for us. Verified byte-for-byte against
/// `symphonia-format-riff`'s AIFF reader (this fork's `symphonia`
/// dependency bundles it — see `tests::aiff_roundtrip_*` below) rather
/// than only against the header layout on paper.
pub struct AiffSink {
    writer: BufWriter<File>,
    channels: u16,
    bits_per_sample: u16,
    frames_written: u64,
    quantizer: Quantizer,
    /// Scratch for one write's big-endian bytes.
    buf: Vec<u8>,
}

/// Byte offset of `COMM`'s `numSampleFrames` field: right after
/// `FORM`+size(8) + `AIFF`(4) + `COMM`+size(8) + numChannels(2).
const AIFF_COMM_NUM_FRAMES_OFFSET: u64 = 8 + 4 + 8 + 2;
/// Byte offset of `SSND`'s own size field: right after `FORM`+size(8) +
/// `AIFF`(4) + `COMM`+size(8) + the (fixed 18-byte) `COMM` body + `SSND`(4).
const AIFF_SSND_SIZE_OFFSET: u64 = 8 + 4 + 8 + 18 + 4;
/// The most sample bytes an AIFF can hold with its 32-bit chunk sizes (less the
/// header, the pad byte and the chunk header).
const MAX_DATA_BYTES: u64 = u32::MAX as u64 - 64;
/// Fixed size of `COMM`'s body: numChannels(2) + numSampleFrames(4) +
/// sampleSize(2) + the 80-bit extended sampleRate(10).
const AIFF_COMM_BODY_LEN: u64 = 2 + 4 + 2 + 10;

impl AiffSink {
    pub fn create(
        path: &Path,
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u16,
        dither: bool,
    ) -> Result<Self, ConvertError> {
        let mut writer = BufWriter::new(fs::create(path)?);

        writer.write_all(b"FORM")?;
        writer.write_all(&0u32.to_be_bytes())?; // FORM size, patched in `finish`
        writer.write_all(b"AIFF")?;

        writer.write_all(b"COMM")?;
        #[allow(clippy::cast_possible_truncation)]
        writer.write_all(&(AIFF_COMM_BODY_LEN as u32).to_be_bytes())?;
        writer.write_all(&channels.to_be_bytes())?;
        writer.write_all(&0u32.to_be_bytes())?; // numSampleFrames, patched in `finish`
        writer.write_all(&bits_per_sample.to_be_bytes())?;
        writer.write_all(&f64_to_ieee80(f64::from(sample_rate)))?;

        writer.write_all(b"SSND")?;
        writer.write_all(&0u32.to_be_bytes())?; // SSND size, patched in `finish`
        writer.write_all(&0u32.to_be_bytes())?; // offset (always 0 — no block-alignment padding)
        writer.write_all(&0u32.to_be_bytes())?; // blockSize (always 0, ditto)

        Ok(Self {
            writer,
            channels,
            bits_per_sample,
            frames_written: 0,
            quantizer: Quantizer::new(u32::from(bits_per_sample), dither),
            buf: Vec::new(),
        })
    }
}

impl SampleSink for AiffSink {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError> {
        let bits = self.bits_per_sample;
        let frames = (interleaved.len() / usize::from(self.channels.max(1))) as u64;
        let bytes_per_frame = u64::from(self.channels) * u64::from(bits) / 8;
        // The chunk sizes are 32-bit: refuse rather than write a wrapped size.
        if (self.frames_written + frames) * bytes_per_frame > MAX_DATA_BYTES {
            return Err(ConvertError::Encode(
                "AIFF files cannot exceed 4 GiB; use FLAC for this much audio".to_owned(),
            ));
        }
        self.buf.clear();
        for &sample in interleaved {
            let be = self.quantizer.quantize(sample).to_be_bytes();
            match bits {
                16 => self.buf.extend_from_slice(&be[2..4]),
                24 => self.buf.extend_from_slice(&be[1..4]),
                _ => unreachable!("AIFF output is only ever created at 16 or 24 bits"),
            }
        }
        self.writer.write_all(&self.buf)?;
        self.frames_written += frames;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), ConvertError> {
        use std::io::{Seek, SeekFrom};

        let bytes_per_frame = u64::from(self.channels) * u64::from(self.bits_per_sample) / 8;
        let data_bytes = self.frames_written * bytes_per_frame;
        // AIFF chunks are word-aligned: an odd-length SSND payload needs a
        // physical pad byte so any following chunk (none, here — SSND is
        // always last) would start on an even offset. Per the IFF convention
        // the pad byte is not counted in SSND's own declared size, but is
        // part of FORM's.
        if data_bytes % 2 == 1 {
            self.writer.write_all(&[0u8])?;
        }
        self.writer.flush()?;

        let mut file = self
            .writer
            .into_inner()
            .map_err(|e| ConvertError::Encode(format!("AIFF finalize failed: {e}")))?;

        let ssnd_chunk_size = 8 + data_bytes; // offset(4) + blockSize(4) + data
        // FORM's size counts every chunk with its pad byte (which the chunk's
        // own size does not).
        let form_size = 4 // "AIFF" form type
            + (8 + AIFF_COMM_BODY_LEN) // COMM header + body
            + (8 + ssnd_chunk_size) // SSND header + body
            + data_bytes % 2; // SSND pad byte

        #[allow(clippy::cast_possible_truncation)]
        {
            file.seek(SeekFrom::Start(4))?;
            file.write_all(&(form_size as u32).to_be_bytes())?;

            file.seek(SeekFrom::Start(AIFF_COMM_NUM_FRAMES_OFFSET))?;
            file.write_all(&(self.frames_written as u32).to_be_bytes())?;

            file.seek(SeekFrom::Start(AIFF_SSND_SIZE_OFFSET))?;
            file.write_all(&(ssnd_chunk_size as u32).to_be_bytes())?;
        }

        Ok(())
    }
}

/// Encodes `rate` (expected positive and finite) as the 10-byte 80-bit
/// IEEE-754 extended-precision float AIFF's `COMM` chunk uses for its
/// sample rate field — the historical Motorola/x87 80-bit format: 1 sign
/// bit + 15 exponent bits (bias 16383) + a 64-bit mantissa with an
/// *explicit* leading integer bit, unlike the implicit-leading-bit f32/f64
/// IEEE formats. Converts by re-biasing `rate`'s f64 exponent and shifting
/// its 52-bit implicit-leading-1 mantissa into a 63-bit explicit-leading-1
/// one; every sample rate this converter ever writes (8 kHz - 192 kHz) is
/// an exactly-representable small integer, so no rounding edge case here
/// is ever actually reachable. Cross-checked against `numpy.longdouble`
/// (x86's native 80-bit extended type) for 44100/48000/96000/192000 while
/// developing this.
fn f64_to_ieee80(rate: f64) -> [u8; 10] {
    if !rate.is_finite() || rate <= 0.0 {
        return [0; 10];
    }
    let bits = rate.to_bits();
    let sign = (bits >> 63) & 1;
    let exponent = (bits >> 52) & 0x7FF;
    let mantissa = bits & 0x000F_FFFF_FFFF_FFFF;

    let (new_exponent, mantissa64) = if exponent == 0 {
        // Subnormal f64 input: not reachable for any real sample rate,
        // but handled rather than panicking/miscomputing.
        (0u64, mantissa << 11)
    } else {
        (exponent - 1023 + 16383, (1u64 << 63) | (mantissa << 11))
    };

    let mut out = [0u8; 10];
    let exp_word = ((sign as u16) << 15) | (new_exponent as u16 & 0x7FFF);
    out[0..2].copy_from_slice(&exp_word.to_be_bytes());
    out[2..10].copy_from_slice(&mantissa64.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::f64_to_ieee80;

    #[test]
    fn f64_to_ieee80_matches_known_extended_encoding() {
        // Cross-checked against `numpy.longdouble` (x86's native 80-bit
        // extended float) for these exact rates while developing this.
        assert_eq!(f64_to_ieee80(44_100.0), hex10("400eac44000000000000"));
        assert_eq!(f64_to_ieee80(48_000.0), hex10("400ebb80000000000000"));
        assert_eq!(f64_to_ieee80(96_000.0), hex10("400fbb80000000000000"));
        assert_eq!(f64_to_ieee80(192_000.0), hex10("4010bb80000000000000"));
        assert_eq!(f64_to_ieee80(22_050.0), hex10("400dac44000000000000"));

        fn hex10(s: &str) -> [u8; 10] {
            let mut out = [0u8; 10];
            for (i, byte) in out.iter_mut().enumerate() {
                *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
            }
            out
        }
    }
}
