// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The FLAC encoder of the converter, on top of `flacenc`.
//!
//! Beyond what `flacenc` offers directly:
//!
//! - **Rates above 96 kHz.** `flacenc` refuses to build a STREAMINFO for them
//!   although the format allows up to 655 350 Hz (and FLAC is what hi-res
//!   libraries are stored in). The sink encodes with a legal stand-in rate,
//!   then rewrites the sample-rate field of STREAMINFO and of every frame
//!   header (the latter before the frame's CRCs are computed).
//! - **Compression levels** that mean something: [`tune`] maps `0..=8` to block
//!   size, stereo decorrelation and predictor settings, the same trade-off
//!   as the reference encoder's `-0`..`-8`.

use std::io::{BufWriter, Write};
use std::path::Path;

use flacenc::component::{BitRepr, Frame, FrameHeader, FrameOffset};

use super::ConvertError;
use super::dsp::Quantizer;
use super::encoder::SampleSink;
use super::fs::{self, File};

/// The highest sample rate `flacenc` itself accepts in a STREAMINFO.
const FLACENC_MAX_RATE: u32 = 96_000;
/// The highest sample rate the 20-bit STREAMINFO field holds.
pub const MAX_RATE: u32 = 655_350;
/// Byte offset of STREAMINFO's 20-bit sample-rate field in the stream header:
/// `fLaC` (4) + block header (4) + min/max block size (4) + min/max frame size (6).
const STREAMINFO_RATE_OFFSET: usize = 4 + 4 + 4 + 6;

/// Applies `level` (0..=8) to `config`: block size, stereo modes and
/// predictor search, from fastest/largest (0) to slowest/smallest (8).
///
/// The table was tuned by encoding a 3.5-minute 16-bit/44.1 kHz stereo track
/// at each setting: 0-2 use only fixed predictors (about 6% larger than the
/// best), 3-5 add LPC, 6-8 raise the LPC order, coefficient precision (12
/// bits beat the library default of 15 by 0.06%) and block size, and 8 also
/// picks fixed-predictor orders by actually counting bits (slower, only
/// marginally smaller).
pub fn tune(config: &mut flacenc::config::Encoder, level: u8) {
    use flacenc::config::{OrderSel, Window};

    // (block size, left/right-side stereo too, fixed-predictor order cap,
    // LPC order or 0)
    let (block, all_stereo, fixed_order, lpc_order) = match level.min(8) {
        0 => (1152, false, 2, 0),
        1 => (1152, false, 4, 0),
        2 => (1152, true, 4, 0),
        3 => (4096, false, 4, 6),
        4 => (4096, false, 4, 8),
        5 => (4096, true, 4, 8),
        6 => (4096, true, 4, 10),
        _ => (4608, true, 4, 12),
    };
    config.block_size = block;
    config.stereo_coding.use_leftside = all_stereo;
    config.stereo_coding.use_rightside = all_stereo;
    config.subframe_coding.fixed.max_order = fixed_order;
    config.subframe_coding.use_lpc = lpc_order > 0;
    if lpc_order > 0 {
        let qlpc = &mut config.subframe_coding.qlpc;
        qlpc.lpc_order = lpc_order;
        qlpc.quant_precision = 12;
        if level >= 7 {
            qlpc.window = Window::Tukey { alpha: 0.3 };
        }
    }
    if level >= 8 {
        config.subframe_coding.fixed.order_sel = OrderSel::BitCount;
    }
}

/// Streaming FLAC writer: PCM is buffered only up to one block, each full
/// block is encoded and written to the output file immediately, and the
/// header (`fLaC` + STREAMINFO, whose totals / MD5 / frame sizes are unknown
/// until the last block) is a placeholder that [`SampleSink::finish`] seeks
/// back and overwrites. Memory stays at one block of samples regardless of
/// track length.
pub struct FlacSink {
    writer: BufWriter<File>,
    config: flacenc::error::Verified<flacenc::config::Encoder>,
    /// Header-only stream; accumulates STREAMINFO totals via `update_frame_info`.
    stream: flacenc::component::Stream,
    /// The block being encoded and the running MD5 / frame counter.
    block: (flacenc::source::FrameBuf, flacenc::source::Context),
    /// Interleaved samples not yet forming a whole block.
    pending: Vec<i32>,
    scratch: flacenc::bitsink::ByteSink,
    block_size: usize,
    channels: usize,
    bits_per_sample: u32,
    /// The real sample rate when it is above what `flacenc` takes (the stream
    /// was built with [`FLACENC_MAX_RATE`] instead).
    high_rate: Option<u32>,
    quantizer: Quantizer,
    /// Byte length of the placeholder header written at the file's start.
    header_len: usize,
}

impl FlacSink {
    pub fn create(
        path: &Path,
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u32,
        compression_level: u8,
        dither: bool,
    ) -> Result<Self, ConvertError> {
        // `multithread` defaults to on (the `par` feature): its worker
        // split appears to mis-number frames on some inputs (the reference
        // `flac` decoder tolerates it with a warning, but symphonia's
        // stricter demuxer rejects the stream outright). Jobs run in parallel
        // with each other (and CUE tracks with each other) already, so
        // single-threaded encoding costs nothing and sidesteps the bug.
        let mut encoder_config = flacenc::config::Encoder::default();
        encoder_config.multithread = false;
        tune(&mut encoder_config, compression_level);
        use flacenc::error::Verify;

        let enc_err =
            |what: &str, e: &dyn std::fmt::Display| ConvertError::Encode(format!("{what}: {e}"));
        if sample_rate > MAX_RATE {
            return Err(ConvertError::Encode(format!(
                "FLAC holds at most {MAX_RATE} Hz, got {sample_rate} Hz"
            )));
        }
        let config = encoder_config
            .into_verified()
            .map_err(|(_, e)| enc_err("invalid FLAC encoder config", &e))?;
        let block_size = config.block_size;
        let channels = usize::from(channels);
        let bits = bits_per_sample as usize;

        let high_rate = (sample_rate > FLACENC_MAX_RATE).then_some(sample_rate);
        let stream = flacenc::component::Stream::new(
            sample_rate.min(FLACENC_MAX_RATE) as usize,
            channels,
            bits,
        )
        .map_err(|e| enc_err("invalid FLAC stream parameters", &e))?;
        let block = (
            flacenc::source::FrameBuf::with_size(channels, block_size)
                .map_err(|e| enc_err("invalid FLAC block parameters", &e))?,
            flacenc::source::Context::new(bits, channels),
        );
        let mut sink = Self {
            writer: BufWriter::new(fs::create(path)?),
            config,
            stream,
            block,
            pending: Vec::with_capacity(block_size * channels),
            scratch: flacenc::bitsink::ByteSink::new(),
            block_size,
            channels,
            bits_per_sample,
            high_rate,
            quantizer: Quantizer::new(bits_per_sample, dither),
            header_len: 0,
        };
        sink.header_len = sink.write_header()?;
        Ok(sink)
    }

    /// Writes `fLaC` + the current STREAMINFO at the writer's position and
    /// returns its length in bytes (constant for any STREAMINFO values).
    fn write_header(&mut self) -> Result<usize, ConvertError> {
        self.scratch.clear();
        self.stream
            .write(&mut self.scratch)
            .map_err(|e| ConvertError::Encode(format!("FLAC header write failed: {e}")))?;
        let mut header = self.scratch.as_slice().to_vec();
        if let Some(rate) = self.high_rate {
            patch_streaminfo_rate(&mut header, rate);
        }
        self.writer.write_all(&header)?;
        Ok(header.len())
    }

    /// Encodes the first `samples` interleaved values of `pending` as one
    /// (possibly short, for the last) block and writes it out.
    fn encode_block(&mut self, samples: usize) -> Result<(), ConvertError> {
        use flacenc::source::Fill;

        self.block
            .fill_interleaved(&self.pending[..samples])
            .map_err(|e| ConvertError::Encode(format!("FLAC source failed: {e}")))?;
        let frame_number = self.block.1.current_frame_number().unwrap_or(0);
        let mut frame = flacenc::encode_fixed_size_frame(
            &self.config,
            &self.block.0,
            frame_number,
            self.stream.stream_info(),
        )
        .map_err(|e| ConvertError::Encode(format!("FLAC encode failed: {e}")))?;
        if let Some(rate) = self.high_rate {
            frame = restamp_rate(frame, rate, self.bits_per_sample, frame_number as u32)?;
        }
        self.stream.stream_info_mut().update_frame_info(&frame);
        self.scratch.clear();
        frame
            .write(&mut self.scratch)
            .map_err(|e| ConvertError::Encode(format!("FLAC bitstream write failed: {e}")))?;
        self.writer.write_all(self.scratch.as_slice())?;
        Ok(())
    }
}

/// Sets the 20-bit sample-rate field of an encoded `fLaC` + STREAMINFO header.
fn patch_streaminfo_rate(header: &mut [u8], rate: u32) {
    let at = STREAMINFO_RATE_OFFSET;
    header[at] = (rate >> 12) as u8;
    header[at + 1] = (rate >> 4) as u8;
    header[at + 2] = (header[at + 2] & 0x0F) | ((rate & 0x0F) << 4) as u8;
}

/// Rebuilds `frame` with a header that names `rate` (the frame was encoded
/// under the stand-in rate of the stream).
fn restamp_rate(
    frame: Frame,
    rate: u32,
    bits_per_sample: u32,
    frame_number: u32,
) -> Result<Frame, ConvertError> {
    let (old, subframes) = frame.into_parts();
    let header = FrameHeader::new(
        old.block_size(),
        old.channel_assignment().clone(),
        bits_per_sample as usize,
        rate as usize,
        FrameOffset::Frame(frame_number),
    )
    .map_err(|e| ConvertError::Encode(format!("FLAC frame header: {e}")))?;
    Frame::new(header, subframes.into_iter())
        .map_err(|e| ConvertError::Encode(format!("FLAC frame header: {e}")))
}

impl SampleSink for FlacSink {
    fn write(&mut self, interleaved: &[f32]) -> Result<(), ConvertError> {
        let block_len = self.block_size * self.channels;
        for &sample in interleaved {
            let value = self.quantizer.quantize(sample);
            self.pending.push(value);
            if self.pending.len() == block_len {
                self.encode_block(block_len)?;
                self.pending.clear();
            }
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<(), ConvertError> {
        use std::io::{Seek, SeekFrom};

        // A trailing partial block (whole frames only) is a short last frame.
        let tail = self.pending.len() - self.pending.len() % self.channels;
        if tail > 0 {
            self.encode_block(tail)?;
        }

        // `Stream::add_frame` lets a shorter last block lower
        // `StreamInfo::min_block_size` below `block_size`. The reference
        // `flac` encoder never does this (it always reports
        // `min_block_size == max_block_size == block_size`), and at least
        // one symphonia decoder infers "variable blocksize stream" from
        // `min != max` — misreading every frame's fixed-blocksize frame
        // number as a sample offset and failing to sync. Restoring the
        // libFLAC-style min/max keeps the (fully spec-legal) short last
        // frame decodable everywhere; per-frame headers already encode
        // each frame's true size independently, so this touches only
        // informational metadata, never the audio data.
        let digest = self.block.1.md5_digest();
        let total = self.block.1.total_samples();
        let block_size = self.block_size;
        let info = self.stream.stream_info_mut();
        info.set_block_sizes(block_size, block_size).ok();
        info.set_md5_digest(&digest);
        info.set_total_samples(total);

        self.writer.seek(SeekFrom::Start(0))?;
        let written = self.write_header()?;
        debug_assert_eq!(written, self.header_len);
        self.writer.flush()?;
        Ok(())
    }
}
