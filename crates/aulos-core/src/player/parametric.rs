// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Parametric headphone correction: a chain of free-standing filters that
//! runs ahead of the ten graphic bands.

use playcore::dsp::BiquadCoeffs;
use serde::{Deserialize, Serialize};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// Most filters one profile may have.
pub const MAX_FILTERS: usize = 32;

/// The Q of a second-order Butterworth section: a shelf or a 12 dB/octave
/// pass filter given without one.
pub const BUTTERWORTH_Q: f32 = FRAC_1_SQRT_2 as f32;

/// Bounds of a usable filter, well outside any real profile: they only
/// reject corrupt data.
const FREQ_RANGE_HZ: std::ops::RangeInclusive<f32> = 1.0..=100_000.0;
const Q_RANGE: std::ops::RangeInclusive<f32> = 0.01..=100.0;
const MAX_GAIN_DB: f32 = 40.0;

/// The shape of a [`ParametricFilter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    BandPass,
    BandStop,
}

/// One filter of a [`HeadphoneProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ParametricFilter {
    pub kind: FilterKind,
    /// Centre (or corner) frequency in Hz.
    pub freq: f32,
    /// Boost or cut in dB; only the peaking and shelf filters have one.
    pub gain_db: f32,
    pub q: f32,
}

impl ParametricFilter {
    /// Whether every parameter is finite and plausible.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        FREQ_RANGE_HZ.contains(&self.freq)
            && Q_RANGE.contains(&self.q)
            && self.gain_db.abs() <= MAX_GAIN_DB
    }

    /// Biquad coefficients at `sample_rate` (Audio EQ Cookbook, Robert
    /// Bristow-Johnson). An invalid filter, and one at or above Nyquist, is
    /// the identity.
    #[must_use]
    pub fn coefficients(&self, sample_rate: f64) -> BiquadCoeffs {
        let (freq, gain_db, q) = (
            f64::from(self.freq),
            f64::from(self.gain_db),
            f64::from(self.q),
        );
        if !self.is_valid() || freq >= sample_rate * 0.5 {
            return BiquadCoeffs::IDENTITY;
        }
        let (sin, cos) = (2.0 * PI * freq / sample_rate).sin_cos();
        let alpha = sin / (2.0 * q);
        let shelf = |sign: f64| {
            let a = 10f64.powf(gain_db / 40.0);
            // The high shelf is the low one mirrored: `cos` changes sign,
            // and so do the odd coefficients.
            let cos = sign * cos;
            let (up, down) = (a + 1.0, a - 1.0);
            let slope = 2.0 * a.sqrt() * alpha;
            normalized(
                [
                    a * (up - down * cos + slope),
                    sign * 2.0 * a * (down - up * cos),
                    a * (up - down * cos - slope),
                ],
                [
                    up + down * cos + slope,
                    sign * -2.0 * (down + up * cos),
                    up + down * cos - slope,
                ],
            )
        };
        let pole = [1.0 + alpha, -2.0 * cos, 1.0 - alpha];
        match self.kind {
            FilterKind::Peaking => BiquadCoeffs::peaking(sample_rate, freq, gain_db, q),
            FilterKind::LowShelf | FilterKind::HighShelf if gain_db == 0.0 => {
                BiquadCoeffs::IDENTITY
            }
            FilterKind::LowShelf => shelf(1.0),
            FilterKind::HighShelf => shelf(-1.0),
            FilterKind::LowPass => {
                let b = (1.0 - cos) / 2.0;
                normalized([b, 2.0 * b, b], pole)
            }
            FilterKind::HighPass => {
                let b = (1.0 + cos) / 2.0;
                normalized([b, -2.0 * b, b], pole)
            }
            FilterKind::BandPass => normalized([alpha, 0.0, -alpha], pole),
            FilterKind::BandStop => normalized([1.0, -2.0 * cos, 1.0], pole),
        }
    }
}

fn normalized(b: [f64; 3], a: [f64; 3]) -> BiquadCoeffs {
    BiquadCoeffs {
        b0: b[0] / a[0],
        b1: b[1] / a[0],
        b2: b[2] / a[0],
        a1: a[1] / a[0],
        a2: a[2] / a[0],
    }
}

/// A correction curve for one headphone model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadphoneProfile {
    /// The headphones, e.g. "Sennheiser HD 650".
    pub name: String,
    /// Who made the curve; empty when unknown (an imported file).
    pub author: String,
    /// Target or measurement the curve was made for; may be empty.
    pub details: String,
    /// Gain in dB applied ahead of the filters, normally negative to leave
    /// room for their boosts.
    pub preamp_db: f32,
    pub filters: Vec<ParametricFilter>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// Gain in dB of `kind` at `freq`, for a 1 kHz filter of +6 dB.
    fn response(kind: FilterKind, freq: f64) -> f64 {
        let filter = ParametricFilter {
            kind,
            freq: 1000.0,
            gain_db: 6.0,
            q: BUTTERWORTH_Q,
        };
        20.0 * filter.coefficients(RATE).magnitude_at(RATE, freq).log10()
    }

    fn assert_db(kind: FilterKind, freq: f64, want: f64) {
        let got = response(kind, freq);
        assert!((got - want).abs() < 0.05, "{kind:?} at {freq} Hz: {got} dB");
    }

    #[test]
    fn every_kind_has_its_shape() {
        assert_db(FilterKind::Peaking, 1000.0, 6.0);
        assert_db(FilterKind::Peaking, 10.0, 0.0);

        assert_db(FilterKind::LowShelf, 10.0, 6.0);
        assert_db(FilterKind::LowShelf, 1000.0, 3.0);
        assert_db(FilterKind::LowShelf, 20_000.0, 0.0);

        assert_db(FilterKind::HighShelf, 10.0, 0.0);
        assert_db(FilterKind::HighShelf, 1000.0, 3.0);
        assert_db(FilterKind::HighShelf, 20_000.0, 6.0);

        assert_db(FilterKind::LowPass, 10.0, 0.0);
        assert_db(FilterKind::LowPass, 1000.0, -3.01);
        assert_db(FilterKind::HighPass, 20_000.0, 0.0);
        assert_db(FilterKind::HighPass, 1000.0, -3.01);

        assert_db(FilterKind::BandPass, 1000.0, 0.0);
        assert!(response(FilterKind::BandPass, 10.0) < -30.0);
        assert!(response(FilterKind::BandStop, 1000.0) < -60.0);
        assert_db(FilterKind::BandStop, 10.0, 0.0);
    }

    #[test]
    fn a_filter_that_cannot_act_is_the_identity() {
        let filter = |freq, gain_db, q| ParametricFilter {
            kind: FilterKind::HighShelf,
            freq,
            gain_db,
            q,
        };
        for bad in [
            filter(24_000.0, 6.0, 0.7),
            filter(1000.0, 0.0, 0.7),
            filter(1000.0, 6.0, 0.0),
            filter(1000.0, f32::NAN, 0.7),
            filter(f32::INFINITY, 6.0, 0.7),
        ] {
            assert!(bad.coefficients(RATE).is_identity(), "{bad:?}");
        }
    }
}
