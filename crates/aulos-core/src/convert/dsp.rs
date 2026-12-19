// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Sample-level processing of the converter: reduction to integer samples with
//! optional TPDF dither, gain, a peak limiter, and EBU R128 loudness.

use ebur128::{EbuR128, Mode};

/// ReplayGain 2.0's reference loudness, in LUFS.
pub const REPLAYGAIN_REFERENCE_LUFS: f64 = -18.0;
/// The EBU R128 reference loudness Opus gains are relative to, in LUFS.
pub const R128_REFERENCE_LUFS: f64 = -23.0;

/// Converts `[-1.0, 1.0]` samples to signed `bits`-wide integers, clamping what
/// lies outside and optionally adding TPDF dither first.
///
/// TPDF (triangular) dither of one LSB peak-to-peak-twice decorrelates the
/// rounding error from the signal: quiet passages and fade-outs get a flat
/// noise floor instead of audible quantisation distortion. It is deterministic
/// (fixed seed) so converting a file twice gives the same bytes.
pub struct Quantizer {
    scale: f64,
    max: f64,
    min: f64,
    dither: bool,
    rng: u64,
}

impl Quantizer {
    #[must_use]
    pub fn new(bits: u32, dither: bool) -> Self {
        let scale = (1i64 << (bits - 1)) as f64;
        Self {
            scale,
            max: scale - 1.0,
            min: -scale,
            dither,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// A uniform value in `[0, 1)` (xorshift64*).
    #[inline]
    fn uniform(&mut self) -> f64 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let bits = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        bits as f64 / (1u64 << 53) as f64
    }

    #[inline]
    pub fn quantize(&mut self, sample: f32) -> i32 {
        let mut value = f64::from(sample) * self.scale;
        if self.dither {
            value += self.uniform() - self.uniform();
        }
        value.round().clamp(self.min, self.max) as i32
    }
}

/// Whether reducing to `out_bits` of integer samples needs dither: only when
/// the samples are not an exact copy of the source's, i.e. the source has
/// more bits (or none: lossy/float) or was processed on the way.
#[must_use]
pub fn needs_dither(out_bits: u32, source_bits: Option<u32>, processed: bool) -> bool {
    out_bits < 24 && (processed || source_bits.is_none_or(|bits| bits > out_bits))
}

/// Peak and clip statistics of what is handed to an encoder.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PeakStats {
    /// Largest absolute sample value seen (1.0 = full scale).
    pub peak: f32,
    /// Samples beyond full scale, which an integer or lossy encoder clips.
    pub clipped: u64,
}

impl PeakStats {
    pub fn observe(&mut self, samples: &[f32]) {
        let mut peak = self.peak;
        let mut clipped = 0u64;
        for &s in samples {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            clipped += u64::from(a > 1.0);
        }
        self.peak = peak;
        self.clipped += clipped;
    }
}

/// A look-ahead peak limiter: keeps the output at or below `ceiling` by
/// lowering the gain in a smooth ramp that reaches its target just as the peak
/// arrives (so it does not click), and letting it recover afterwards. The
/// signal is delayed by the look-ahead internally; [`Self::process`] hides the
/// delay (the output has the length of the input once [`Self::flush`] has
/// given back the tail).
pub struct Limiter {
    channels: usize,
    ceiling: f32,
    /// Interleaved delay line of `look` frames.
    delay: Vec<f32>,
    /// Per-frame gain each frame of `delay` needs to stay under the ceiling.
    need: Vec<f32>,
    /// Frame slot written next (and read: the oldest frame).
    pos: usize,
    look: usize,
    gain: f32,
    /// Steepest gain drop per frame.
    slope: f32,
    release: f32,
    /// Frames of priming silence not yet swallowed from the output.
    priming: usize,
}

impl Limiter {
    /// A 1.5 ms look-ahead and a 50 ms release.
    #[must_use]
    pub fn new(channels: usize, rate: u32, ceiling: f32) -> Self {
        let channels = channels.max(1);
        let look = ((f64::from(rate) * 0.0015) as usize).max(2);
        Self {
            channels,
            ceiling,
            delay: vec![0.0; look * channels],
            need: vec![1.0; look],
            pos: 0,
            look,
            gain: 1.0,
            slope: 1.0 / look as f32,
            release: (-1.0 / (f64::from(rate) * 0.05)).exp() as f32,
            priming: look,
        }
    }

    /// Appends the limited version of `input` (a whole number of frames) to
    /// `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        for frame in input.chunks_exact(ch) {
            // The highest gain that still lets every frame in the window reach
            // its need within the slope (the oldest is `d = 0` frames from the
            // output, so it must already be there).
            let mut bound = 1.0f32;
            for d in 0..self.look {
                let n = self.need[(self.pos + d) % self.look];
                if n < 1.0 {
                    bound = bound.min(n + d as f32 * self.slope);
                }
            }
            let recovered = self.gain + (1.0 - self.gain) * (1.0 - self.release) + 1e-6;
            self.gain = bound.min(recovered);

            let slot = self.pos * ch;
            if self.priming > 0 {
                self.priming -= 1;
            } else {
                out.extend(self.delay[slot..slot + ch].iter().map(|s| s * self.gain));
            }
            let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            self.delay[slot..slot + ch].copy_from_slice(frame);
            self.need[self.pos] = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            self.pos = (self.pos + 1) % self.look;
        }
    }

    /// Appends the frames still delayed, limited.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        let silence = vec![0.0; self.look * self.channels];
        self.process(&silence, out);
        self.priming = self.look;
        self.delay.fill(0.0);
        self.need.fill(1.0);
        self.gain = 1.0;
    }
}

/// An EBU R128 loudness meter over interleaved `f32` frames.
pub struct LoudnessMeter {
    meter: EbuR128,
}

impl LoudnessMeter {
    #[must_use]
    pub fn new(channels: u16, rate: u32) -> Option<Self> {
        let mode = Mode::I | Mode::TRUE_PEAK;
        EbuR128::new(u32::from(channels), rate, mode)
            .ok()
            .map(|meter| Self { meter })
    }

    pub fn add(&mut self, interleaved: &[f32]) {
        // A failure here only means an empty or misaligned slice: nothing to measure.
        let _ = self.meter.add_frames_f32(interleaved);
    }

    /// Integrated loudness in LUFS; `None` for silence or too short a signal.
    #[must_use]
    pub fn integrated_lufs(&self) -> Option<f64> {
        self.meter.loudness_global().ok().filter(|l| l.is_finite())
    }

    /// Highest true peak over all channels, linear (1.0 = full scale).
    #[must_use]
    pub fn true_peak(&self) -> f64 {
        (0..self.meter.channels())
            .filter_map(|c| self.meter.true_peak(c).ok())
            .fold(0.0, f64::max)
    }

    /// Integrated loudness of several meters taken together (an album).
    #[must_use]
    pub fn combined_lufs(meters: &[&LoudnessMeter]) -> Option<f64> {
        EbuR128::loudness_global_multiple(meters.iter().map(|m| &m.meter))
            .ok()
            .filter(|l| l.is_finite())
    }
}

/// ReplayGain 2.0 gain (dB) for a loudness measured in LUFS.
#[must_use]
pub fn replaygain_db(lufs: f64) -> f64 {
    REPLAYGAIN_REFERENCE_LUFS - lufs
}

/// `20 * log10(x)`.
#[must_use]
pub fn to_db(linear: f64) -> f64 {
    20.0 * linear.log10()
}

#[must_use]
pub fn from_db(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undithered_quantizer_rounds_and_clamps() {
        let mut q = Quantizer::new(16, false);
        assert_eq!(q.quantize(0.0), 0);
        assert_eq!(q.quantize(1.0), 32767);
        assert_eq!(q.quantize(-1.0), -32768);
        assert_eq!(q.quantize(2.0), 32767);
        assert_eq!(q.quantize(1.0 / 32768.0), 1);
    }

    #[test]
    fn tpdf_dither_is_unbiased_and_decorrelates_a_constant() {
        // A constant at a third of an LSB: plain rounding gives 0 forever,
        // dithered output averages to the true value.
        let value = 1.0 / 3.0 / 32768.0;
        let mut plain = Quantizer::new(16, false);
        assert!((0..1000).all(|_| plain.quantize(value as f32) == 0));

        let mut dithered = Quantizer::new(16, true);
        let n = 200_000;
        let sum: i64 = (0..n)
            .map(|_| i64::from(dithered.quantize(value as f32)))
            .sum();
        let mean = sum as f64 / f64::from(n);
        assert!((mean - 1.0 / 3.0).abs() < 0.01, "mean {mean}");
    }

    #[test]
    fn dither_is_only_needed_when_the_samples_change() {
        // Bit-transparent 16 -> 16 must stay exact.
        assert!(!needs_dither(16, Some(16), false));
        assert!(needs_dither(16, Some(24), false));
        assert!(needs_dither(16, None, false));
        assert!(needs_dither(16, Some(16), true));
        assert!(!needs_dither(24, Some(24), true));
    }

    #[test]
    fn limiter_keeps_a_loud_burst_under_the_ceiling_without_losing_frames() {
        let rate = 44_100;
        let mut lim = Limiter::new(2, rate, 0.9);
        let signal: Vec<f32> = (0..rate as usize)
            .flat_map(|i| {
                let a = if (20_000..20_500).contains(&i) {
                    1.8
                } else {
                    0.3
                };
                let s = (i as f32 * 0.05).sin() * a;
                [s, s]
            })
            .collect();
        let mut out = Vec::new();
        for chunk in signal.chunks(2 * 1000) {
            lim.process(chunk, &mut out);
        }
        lim.flush(&mut out);
        assert_eq!(out.len(), signal.len(), "same length in and out");
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak <= 0.9 + 1e-4, "peak {peak}");
        // Quiet parts away from the burst are untouched.
        assert!((out[2 * 1000] - signal[2 * 1000]).abs() < 1e-6);
        assert!((out[signal.len() - 2] - signal[signal.len() - 2]).abs() < 1e-3);
    }

    #[test]
    fn loudness_of_a_full_scale_sine_is_near_minus_three_lufs() {
        let rate = 48_000;
        let mut meter = LoudnessMeter::new(1, rate).unwrap();
        let samples: Vec<f32> = (0..rate * 3)
            .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / rate as f32).sin())
            .collect();
        meter.add(&samples);
        let lufs = meter.integrated_lufs().unwrap();
        assert!((lufs - -3.0).abs() < 0.3, "{lufs}");
        assert!((meter.true_peak() - 1.0).abs() < 0.05);
        assert!((replaygain_db(lufs) - -15.0).abs() < 0.3);
    }
}
