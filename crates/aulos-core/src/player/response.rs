// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Frequency responses of the equalizer: what its graph shows, and the ten
//! bands that come closest to a parametric headphone profile.

use super::eq_source::{BAND_GAIN_LIMIT_DB, EqController, NUM_BANDS, clamp_band_db};
use super::equalizer::BAND_FREQUENCIES;
use super::parametric::HeadphoneProfile;
use playcore::dsp::BiquadCoeffs;

/// Sample rate the responses are computed for; other rates differ from it
/// only near the top of the audible range.
const RATE: f64 = 48_000.0;

/// Points of the logarithmic grid a profile is fitted on, and its ends.
const FIT_POINTS: usize = 96;
const FIT_RANGE_HZ: (f64, f64) = (20.0, 18_000.0);
/// Rounds over the bands; a fit settles in about ten.
const FIT_ROUNDS: usize = 40;
/// A fit is done once a round moves no band by more than this.
const FIT_SETTLED_DB: f64 = 0.01;

/// A chain of filters whose response can be read at any frequency.
pub struct Response(Vec<BiquadCoeffs>);

impl Response {
    /// The ten graphic bands at `gains` dB, without the preamp.
    #[must_use]
    pub fn of_bands(gains: &[f32]) -> Self {
        Self(
            gains
                .iter()
                .take(NUM_BANDS)
                .enumerate()
                .map(|(i, &gain)| band(i, f64::from(gain)))
                .filter(|c| !c.is_identity())
                .collect(),
        )
    }

    /// The filters of a headphone profile, without its preamp.
    #[must_use]
    pub fn of_profile(profile: &HeadphoneProfile) -> Self {
        Self(
            profile
                .filters
                .iter()
                .map(|f| f.coefficients(RATE))
                .filter(|c| !c.is_identity())
                .collect(),
        )
    }

    /// The gain in dB at `freq` Hz.
    #[must_use]
    pub fn db_at(&self, freq: f64) -> f64 {
        self.0.iter().map(|c| db(c, freq)).sum()
    }
}

fn band(index: usize, gain_db: f64) -> BiquadCoeffs {
    let q = EqController::band_q(index, RATE as f32);
    BiquadCoeffs::peaking(
        RATE,
        f64::from(BAND_FREQUENCIES[index]),
        gain_db,
        f64::from(q),
    )
}

fn db(coeffs: &BiquadCoeffs, freq: f64) -> f64 {
    // The floor keeps the notch of a band-stop filter finite.
    20.0 * coeffs.magnitude_at(RATE, freq).max(1e-6).log10()
}

/// The band gains that come closest to `profile`, in tenths of a dB, and the
/// preamp that keeps their boosts from clipping.
#[must_use]
pub fn fit_bands(profile: &HeadphoneProfile) -> ([f32; NUM_BANDS], f32) {
    let limit = f64::from(BAND_GAIN_LIMIT_DB);
    let (low, high) = FIT_RANGE_HZ;
    let grid: Vec<f64> = (0..FIT_POINTS)
        .map(|i| low * (high / low).powf(i as f64 / (FIT_POINTS - 1) as f64))
        .collect();
    let curve =
        |coeffs: &BiquadCoeffs| -> Vec<f64> { grid.iter().map(|&f| db(coeffs, f)).collect() };

    let wanted = Response::of_profile(profile);
    // What is still missing at every point. A pass filter falls without end:
    // past twice a band's reach there is nothing to follow.
    let mut missing: Vec<f64> = grid
        .iter()
        .map(|&f| wanted.db_at(f).clamp(-2.0 * limit, 2.0 * limit))
        .collect();
    // In dB a band's curve scales almost exactly with its gain, so each one is
    // set by least squares against what the others leave, in turns.
    let mut gains = [0.0_f64; NUM_BANDS];
    let mut curves: Vec<Vec<f64>> = vec![vec![0.0; FIT_POINTS]; NUM_BANDS];
    for _ in 0..FIT_ROUNDS {
        let mut moved = 0.0_f64;
        for (i, (gain, own)) in gains.iter_mut().zip(&mut curves).enumerate() {
            let shape: Vec<f64> = if gain.abs() > 0.1 {
                own.iter().map(|v| v / *gain).collect()
            } else {
                curve(&band(i, 1.0))
            };
            let overlap: f64 = missing.iter().zip(&shape).map(|(m, s)| m * s).sum();
            let energy: f64 = shape.iter().map(|s| s * s).sum();
            let better = (*gain + overlap / energy).clamp(-limit, limit);
            moved = moved.max((better - *gain).abs());
            *gain = better;
            let next = curve(&band(i, better));
            for ((m, old), new) in missing.iter_mut().zip(own.iter()).zip(&next) {
                *m += old - new;
            }
            *own = next;
        }
        if moved < FIT_SETTLED_DB {
            break;
        }
    }

    let gains = gains.map(|g| clamp_band_db(((g * 10.0).round() / 10.0) as f32));
    let fitted = Response::of_bands(&gains);
    let peak = grid.iter().map(|&f| fitted.db_at(f)).fold(0.0, f64::max);
    let preamp = if peak > 0.0 {
        -(peak * 10.0).ceil() / 10.0
    } else {
        0.0
    };
    (gains, preamp as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::parametric::{FilterKind, ParametricFilter};

    fn profile(filters: &[(FilterKind, f32, f32, f32)]) -> HeadphoneProfile {
        HeadphoneProfile {
            name: "Test".into(),
            author: String::new(),
            details: String::new(),
            preamp_db: -6.0,
            filters: filters
                .iter()
                .map(|&(kind, freq, gain_db, q)| ParametricFilter {
                    kind,
                    freq,
                    gain_db,
                    q,
                })
                .collect(),
        }
    }

    #[test]
    fn a_profile_shaped_like_a_band_comes_back_as_that_band() {
        let q = EqController::band_q(5, RATE as f32);
        let (gains, preamp) = fit_bands(&profile(&[(FilterKind::Peaking, 1000.0, 5.0, q)]));
        for (i, gain) in gains.iter().enumerate() {
            let want = if i == 5 { 5.0 } else { 0.0 };
            assert!((gain - want).abs() < 0.15, "band {i}: {gain}");
        }
        assert!((preamp + 5.0).abs() < 0.2, "{preamp}");
    }

    #[test]
    fn the_fitted_bands_follow_a_real_curve_without_clipping() {
        let profile = profile(&[
            (FilterKind::LowShelf, 105.0, 6.0, 0.7),
            (FilterKind::Peaking, 200.0, -3.0, 0.8),
            (FilterKind::Peaking, 1300.0, -2.0, 2.0),
            (FilterKind::Peaking, 3000.0, 4.0, 2.0),
            (FilterKind::Peaking, 5500.0, -3.0, 4.0),
            (FilterKind::HighShelf, 10_000.0, -3.0, 0.7),
        ]);
        let (gains, preamp) = fit_bands(&profile);
        let (want, got) = (Response::of_profile(&profile), Response::of_bands(&gains));
        let points: Vec<f64> = (0..64)
            .map(|i| 25.0 * 600f64.powf(f64::from(i) / 63.0))
            .collect();
        let mean_square = points
            .iter()
            .map(|&f| (want.db_at(f) - got.db_at(f)).powi(2))
            .sum::<f64>()
            / points.len() as f64;
        assert!(mean_square.sqrt() < 1.2, "{} dB off", mean_square.sqrt());
        for f in points {
            assert!(got.db_at(f) + f64::from(preamp) < 0.05, "clips at {f} Hz");
        }
    }

    #[test]
    fn a_profile_beyond_the_bands_stays_within_their_limits() {
        let (gains, preamp) = fit_bands(&profile(&[
            (FilterKind::LowShelf, 105.0, 30.0, 0.7),
            (FilterKind::BandStop, 1000.0, 0.0, 1.0),
            (FilterKind::LowPass, 5000.0, 0.0, 0.7),
        ]));
        assert!(
            gains.iter().all(|g| g.abs() <= BAND_GAIN_LIMIT_DB),
            "{gains:?}"
        );
        assert!(preamp.is_finite() && preamp < 0.0, "{preamp}");
    }
}
