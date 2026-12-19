// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Gain staging shared by the native engine and the browser backend:
//! ReplayGain conversion and the soft limiter that keeps boosted audio from
//! clipping.

use playcore::convert::db_to_linear;

/// The largest ReplayGain adjustment (either way, dB) a backend applies.
/// Tags are untrusted input: without a bound a malformed value would be a
/// full-scale blast.
pub(crate) const MAX_REPLAY_GAIN_DB: f32 = 30.0;

/// The linear multiplier for a ReplayGain adjustment in dB: none or a
/// non-finite value (a `nan`/`inf` tag) means 0 dB, anything else is clamped
/// to ±[`MAX_REPLAY_GAIN_DB`].
pub(crate) fn replay_gain_linear(db: Option<f32>) -> f32 {
    match db {
        Some(db) if db.is_finite() => {
            db_to_linear(db.clamp(-MAX_REPLAY_GAIN_DB, MAX_REPLAY_GAIN_DB))
        }
        _ => 1.0,
    }
}

/// Where the limiter's knee starts (linear): below it a sample passes
/// unchanged.
const LIMITER_KNEE: f32 = 0.95;

/// Soft-limits one sample: unchanged up to [`LIMITER_KNEE`], then a tanh
/// curve that is continuous there (same slope) and approaches full scale
/// without passing it. A ReplayGain boost or an EQ boost would otherwise
/// hard-clip in the device. This works on sample values, not on the
/// reconstructed waveform: an inter-sample peak can still exceed full scale
/// by a fraction of a dB.
pub(crate) fn soft_limit(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= LIMITER_KNEE {
        return sample;
    }
    let room = 1.0 - LIMITER_KNEE;
    let limited = LIMITER_KNEE + room * ((magnitude - LIMITER_KNEE) / room).tanh();
    limited.copysign(sample)
}

/// [`soft_limit`] over a buffer.
pub(crate) fn soft_limit_buffer(buf: &mut [f32]) {
    for sample in buf {
        *sample = soft_limit(*sample);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_samples_pass_unchanged() {
        for s in [0.0, 0.3, -0.7, LIMITER_KNEE, -LIMITER_KNEE] {
            assert_eq!(soft_limit(s), s);
        }
    }

    #[test]
    fn loud_samples_stay_below_full_scale_and_keep_their_order() {
        let mut last = soft_limit(LIMITER_KNEE);
        for i in 1..200 {
            let x = LIMITER_KNEE + i as f32 * 0.05;
            let y = soft_limit(x);
            assert!(y <= 1.0 && y >= last, "{x} -> {y}");
            assert_eq!(soft_limit(-x), -y, "symmetric");
            last = y;
        }
        assert!(soft_limit(f32::MAX) <= 1.0);
    }

    #[test]
    fn the_curve_has_no_step_at_the_knee() {
        let just_above = soft_limit(LIMITER_KNEE + 1e-4);
        assert!((just_above - LIMITER_KNEE - 1e-4).abs() < 1e-5);
    }
}
