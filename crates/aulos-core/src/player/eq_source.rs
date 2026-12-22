// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Equalizer DSP implemented as an [`AudioFilter`]: the optional headphone
//! correction ([`HeadphoneProfile`]) followed by the 10 graphic bands.
//!
//! Uses cascaded second-order IIR (biquad) filters, one per band.
//! Coefficients and bypass state are shared via atomics so the audio thread
//! never blocks on a mutex when the UI adjusts a slider.
//!
//! [`AudioFilter`]: playcore::filter::AudioFilter

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::equalizer::BAND_FREQUENCIES;
use super::parametric::{HeadphoneProfile, MAX_FILTERS, ParametricFilter};

/// Number of EQ bands (fixed at 10).
pub const NUM_BANDS: usize = 10;

/// A band gain below this (dB) is the identity filter ([`compute_peaking_eq`]).
const FLAT_BAND_DB: f32 = 0.001;

/// Bandwidth of each peaking EQ filter in octaves.
const BANDWIDTH_OCTAVES: f32 = 1.0;

// ---------------------------------------------------------------------------
// Biquad coefficients
// ---------------------------------------------------------------------------

/// Second-order IIR (biquad) filter coefficients in Direct Form I.
///
/// Transfer function:
///   H(z) = (b0 + b1·z⁻¹ + b2·z⁻²) / (a0 + a1·z⁻¹ + a2·z⁻²)
///
/// Stored pre-normalized (divided by a0).
#[derive(Debug, Clone, Copy)]
pub struct BiquadCoeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoeffs {
    /// Identity (pass-through) coefficients.
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };
}

/// `alpha = sin(w0) * sinh(ln(2)/2 * BW * w0/sin(w0))` of the cookbook's
/// peaking filter, `w0` the normalised centre frequency in radians.
fn peaking_alpha(w0: f32, bandwidth_octaves: f32) -> f32 {
    let sin_w0 = w0.sin();
    sin_w0 * (2.0_f32.ln() / 2.0 * bandwidth_octaves * w0 / sin_w0).sinh()
}

/// The `Q` that gives a peaking filter (`alpha = sin(w0) / (2Q)`, the form
/// behind Web Audio's `BiquadFilterNode`) the same shape as
/// [`compute_peaking_eq`] with `bandwidth_octaves`.
pub fn peaking_q(freq_hz: f32, sample_rate: f32, bandwidth_octaves: f32) -> f32 {
    let w0 = 2.0 * std::f32::consts::PI * freq_hz / sample_rate;
    w0.sin() / (2.0 * peaking_alpha(w0, bandwidth_octaves))
}

/// Compute peaking EQ biquad coefficients.
///
/// Based on the Audio EQ Cookbook by Robert Bristow-Johnson.
///
/// # Arguments
/// - `freq_hz`: center frequency of the band
/// - `gain_db`: boost/cut in decibels (0 = unity)
/// - `sample_rate`: audio sample rate in Hz
/// - `bandwidth_octaves`: filter bandwidth in octaves
pub fn compute_peaking_eq(
    freq_hz: f32,
    gain_db: f32,
    sample_rate: f32,
    bandwidth_octaves: f32,
) -> BiquadCoeffs {
    if gain_db.abs() < 0.001 {
        return BiquadCoeffs::IDENTITY;
    }

    let q = f64::from(peaking_q(freq_hz, sample_rate, bandwidth_octaves));
    let c = playcore::dsp::BiquadCoeffs::peaking(
        f64::from(sample_rate),
        f64::from(freq_hz),
        f64::from(gain_db),
        q,
    );
    BiquadCoeffs {
        b0: c.b0 as f32,
        b1: c.b1 as f32,
        b2: c.b2 as f32,
        a1: c.a1 as f32,
        a2: c.a2 as f32,
    }
}

// ---------------------------------------------------------------------------
// Per-band biquad filter state (per channel)
// ---------------------------------------------------------------------------

/// Direct Form II Transposed biquad state for one channel.
#[derive(Default, Clone)]
struct BiquadState {
    z1: f32,
    z2: f32,
}

impl BiquadState {
    fn process(&mut self, input: f32, c: &BiquadCoeffs) -> f32 {
        let output = c.b0 * input + self.z1;
        self.z1 = c.b1 * input - c.a1 * output + self.z2;
        self.z2 = c.b2 * input - c.a2 * output;
        output
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

// ---------------------------------------------------------------------------
// Shared coefficients for all 10 bands
// ---------------------------------------------------------------------------

/// Largest band gain magnitude (dB) the equalizer accepts.
pub const BAND_GAIN_LIMIT_DB: f32 = 12.0;
/// Lowest preamp (dB).
pub const PREAMP_MIN_DB: f32 = -20.0;
/// Highest preamp (dB).
pub const PREAMP_MAX_DB: f32 = 10.0;

/// Clamps a band gain to ±[`BAND_GAIN_LIMIT_DB`]; non-finite becomes 0.
#[must_use]
pub fn clamp_band_db(gain_db: f32) -> f32 {
    if gain_db.is_finite() {
        gain_db.clamp(-BAND_GAIN_LIMIT_DB, BAND_GAIN_LIMIT_DB)
    } else {
        0.0
    }
}

/// Clamps a preamp to [`PREAMP_MIN_DB`]..=[`PREAMP_MAX_DB`]; non-finite
/// becomes 0.
#[must_use]
pub fn clamp_preamp_db(preamp_db: f32) -> f32 {
    if preamp_db.is_finite() {
        preamp_db.clamp(PREAMP_MIN_DB, PREAMP_MAX_DB)
    } else {
        0.0
    }
}

/// Clamps the preamp of a headphone profile, which may need more headroom
/// than the slider offers; non-finite becomes 0.
fn clamp_profile_preamp_db(preamp_db: f32) -> f32 {
    if preamp_db.is_finite() {
        preamp_db.clamp(-40.0, PREAMP_MAX_DB)
    } else {
        0.0
    }
}

/// Converts a gain in dB to a linear amplitude factor.
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

/// Atomic state shared between the UI-side [`EqController`] and the audio
/// thread's [`EqFilter`]s.
pub struct SharedEq {
    /// Per-band gain in dB as `f32` bits.
    gains: [AtomicU32; NUM_BANDS],
    /// Linear preamp gain as `f32` bits.
    preamp: AtomicU32,
    /// The headphone correction. The audio thread only ever `try_lock`s it,
    /// and only after `profile_generation` has changed.
    profile: Mutex<Correction>,
    /// Counts the changes of `profile`; 0 is the initial, empty one.
    profile_generation: AtomicU32,
}

/// The part of a [`HeadphoneProfile`] the DSP needs.
struct Correction {
    /// Linear gain.
    preamp: f32,
    filters: Vec<ParametricFilter>,
}

impl Correction {
    const NONE: Self = Self {
        preamp: 1.0,
        filters: Vec::new(),
    };

    fn of(profile: &HeadphoneProfile) -> Self {
        let count = profile.filters.len().min(MAX_FILTERS);
        Self {
            preamp: db_to_linear(clamp_profile_preamp_db(profile.preamp_db)),
            filters: profile.filters[..count].to_vec(),
        }
    }

    /// The filters that act at `sample_rate`.
    fn sections(&self, sample_rate: f64) -> impl Iterator<Item = playcore::dsp::BiquadCoeffs> {
        self.filters
            .iter()
            .map(move |filter| filter.coefficients(sample_rate))
            .filter(|c| !c.is_identity())
    }
}

/// Shared handle to the EQ's atomic state.
pub type SharedCoeffs = Arc<SharedEq>;

/// Create a new shared EQ state with every band flat and unity preamp.
pub fn new_shared_coeffs() -> SharedCoeffs {
    Arc::new(SharedEq {
        gains: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
        preamp: AtomicU32::new(1.0_f32.to_bits()),
        profile: Mutex::new(Correction::NONE),
        profile_generation: AtomicU32::new(0),
    })
}

// ---------------------------------------------------------------------------
// EqController — UI-side handle
// ---------------------------------------------------------------------------

/// Controller for adjusting EQ parameters from the UI thread.
///
/// No operation ever blocks the audio thread.
#[derive(Clone)]
pub struct EqController {
    shared: SharedCoeffs,
    bypass: Arc<AtomicBool>,
}

impl EqController {
    /// Create a new controller over the shared EQ state.
    pub fn new(shared: SharedCoeffs, bypass: Arc<AtomicBool>) -> Self {
        Self { shared, bypass }
    }

    /// The band gains (dB) last set.
    pub fn gains(&self) -> [f32; NUM_BANDS] {
        std::array::from_fn(|i| f32::from_bits(self.shared.gains[i].load(Ordering::Acquire)))
    }

    /// The `Q` of a band's peaking filter at `sample_rate`, matching the
    /// shape of the coefficients [`Self::set_band`] computes.
    pub fn band_q(index: usize, sample_rate: f32) -> f32 {
        peaking_q(BAND_FREQUENCIES[index], sample_rate, BANDWIDTH_OCTAVES)
    }

    /// Set the gain for a single band.
    pub fn set_band(&self, index: usize, gain_db: f32) {
        if let Some(slot) = self.shared.gains.get(index) {
            slot.store(gain_db.to_bits(), Ordering::Release);
        }
    }

    /// Set the preamp (dB, clamped to -20..+10). Applied by the audio
    /// filter only while the EQ is enabled.
    pub fn set_preamp_db(&self, preamp_db: f32) {
        let linear = db_to_linear(clamp_preamp_db(preamp_db));
        self.shared
            .preamp
            .store(linear.to_bits(), Ordering::Release);
    }

    /// The linear preamp factor last set (1.0 = unity).
    pub fn preamp_linear(&self) -> f32 {
        f32::from_bits(self.shared.preamp.load(Ordering::Acquire))
    }

    /// Set all 10 bands at once.
    pub fn set_all(&self, gains: &[f32; NUM_BANDS]) {
        for (slot, gain_db) in self.shared.gains.iter().zip(gains) {
            slot.store(gain_db.to_bits(), Ordering::Release);
        }
    }

    /// Sets or removes the headphone correction. Like the bands it only
    /// acts while the EQ is enabled.
    pub fn set_profile(&self, profile: Option<&HeadphoneProfile>) {
        let correction = profile.map_or(Correction::NONE, Correction::of);
        let mut slot = self
            .shared
            .profile
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = correction;
        // While locked, so that a reader sees a matching pair.
        self.shared
            .profile_generation
            .fetch_add(1, Ordering::Release);
    }

    /// Changes whenever [`Self::set_profile`] is called.
    pub fn profile_generation(&self) -> u32 {
        self.shared.profile_generation.load(Ordering::Acquire)
    }

    /// The headphone correction for an output running at `sample_rate`: its
    /// linear preamp and its filters.
    pub fn profile_sections(&self, sample_rate: f64) -> (f32, Vec<playcore::dsp::BiquadCoeffs>) {
        let correction = self
            .shared
            .profile
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        (
            correction.preamp,
            correction.sections(sample_rate).collect(),
        )
    }

    /// Enable or disable (bypass) the EQ.
    pub fn set_enabled(&self, enabled: bool) {
        self.bypass.store(!enabled, Ordering::Release);
    }

    /// Check if EQ is currently enabled.
    pub fn is_enabled(&self) -> bool {
        !self.bypass.load(Ordering::Acquire)
    }
}

// ---------------------------------------------------------------------------
// EqFilter — AudioFilter adapter
// ---------------------------------------------------------------------------

/// An [`AudioFilter`](playcore::filter::AudioFilter) that applies
/// the headphone correction and the 10 bands to a whole interleaved buffer
/// per call.
///
/// Reads the band gains from shared atomics (lock-free), derives the
/// coefficients for this stream's sample rate (only for bands whose gain
/// changed) and applies cascaded biquad filters to each sample. When
/// bypassed, the buffer passes through unchanged.
pub struct EqFilter {
    shared: SharedCoeffs,
    bypass: Arc<AtomicBool>,
    /// Sample rate (Hz) of the stream this filter runs on.
    sample_rate: f32,
    /// The gain bits each band's cached coefficients were computed from.
    applied_gains: [u32; NUM_BANDS],
    /// Per-band coefficients for `sample_rate`.
    coeffs: [BiquadCoeffs; NUM_BANDS],
    /// Per-band, per-channel filter state.
    /// Indexed as `states[band][channel]`.
    states: Vec<Vec<BiquadState>>,
    /// Number of audio channels.
    channels: std::num::NonZero<u16>,
    /// Current sample index within a frame (for interleaved channel tracking).
    channel_idx: u16,
    /// Linear preamp gain reached at the end of the previous buffer.
    preamp_gain: f32,
    /// The bands whose gain is not zero: a flat band is the identity, so it
    /// is not run (`active[..active_len]`).
    active: [usize; NUM_BANDS],
    active_len: usize,
    /// The generation of the headphone correction the fields below hold.
    profile_generation: u32,
    /// Linear preamp of the correction.
    profile_preamp: f32,
    /// In `f64`: narrow filters at 20 Hz of a 192 kHz stream are beyond `f32`.
    profile_coeffs: Vec<playcore::dsp::BiquadCoeffs>,
    /// One state per filter and channel, all channels of a filter together.
    profile_states: Vec<playcore::dsp::BiquadState>,
}

impl EqFilter {
    /// Create a new EQ filter for a stream with the given channel count and
    /// sample rate (Hz).
    pub fn new(
        channels: std::num::NonZero<u16>,
        sample_rate: u32,
        shared: SharedCoeffs,
        bypass: Arc<AtomicBool>,
    ) -> Self {
        let states = (0..NUM_BANDS)
            .map(|_| vec![BiquadState::default(); channels.get() as usize])
            .collect();

        Self {
            shared,
            bypass,
            sample_rate: sample_rate as f32,
            applied_gains: [0.0_f32.to_bits(); NUM_BANDS],
            coeffs: [BiquadCoeffs::IDENTITY; NUM_BANDS],
            states,
            channels,
            channel_idx: 0,
            preamp_gain: 1.0,
            active: [0; NUM_BANDS],
            active_len: 0,
            profile_generation: 0,
            profile_preamp: 1.0,
            profile_coeffs: Vec::new(),
            profile_states: Vec::new(),
        }
    }

    /// Whether the last buffer was really shaped: the EQ is on and some band
    /// or the preamp is off zero. A flat EQ is transparent and must stay so
    /// (no limiting of a bit-perfect signal).
    pub fn is_shaping(&self) -> bool {
        !self.bypass.load(Ordering::Relaxed)
            && (self.active_len > 0
                || !self.profile_coeffs.is_empty()
                || (self.preamp_gain - 1.0).abs() > f32::EPSILON)
    }

    /// Recompute the coefficients of every band whose shared gain changed
    /// since the last call.
    fn refresh_coeffs(&mut self) {
        let mut changed = false;
        for (band, slot) in self.shared.gains.iter().enumerate() {
            let bits = slot.load(Ordering::Relaxed);
            if bits == self.applied_gains[band] {
                continue;
            }
            changed = true;
            self.applied_gains[band] = bits;
            self.coeffs[band] = compute_peaking_eq(
                BAND_FREQUENCIES[band],
                clamp_band_db(f32::from_bits(bits)),
                self.sample_rate,
                BANDWIDTH_OCTAVES,
            );
            // A band joining the cascade must not start from the state it
            // was left in when it last ran.
            for state in &mut self.states[band] {
                state.reset();
            }
        }
        if changed {
            let mut len = 0;
            for band in 0..NUM_BANDS {
                if clamp_band_db(f32::from_bits(self.applied_gains[band])).abs() >= FLAT_BAND_DB {
                    self.active[len] = band;
                    len += 1;
                }
            }
            self.active_len = len;
        }
    }

    /// Takes over a changed headphone correction. When the UI is just
    /// writing it, the next buffer tries again.
    fn refresh_profile(&mut self) {
        if self.shared.profile_generation.load(Ordering::Acquire) == self.profile_generation {
            return;
        }
        let Ok(correction) = self.shared.profile.try_lock() else {
            return;
        };
        self.profile_generation = self.shared.profile_generation.load(Ordering::Acquire);
        self.profile_preamp = correction.preamp;
        self.profile_coeffs.clear();
        self.profile_coeffs
            .extend(correction.sections(f64::from(self.sample_rate)));
        drop(correction);
        self.profile_states.clear();
        self.profile_states.resize(
            self.profile_coeffs.len() * usize::from(self.channels.get()),
            playcore::dsp::BiquadState::default(),
        );
    }

    /// Reset all filter states (e.g. after a seek).
    pub fn reset_states(&mut self) {
        for band in &mut self.states {
            for ch in band.iter_mut() {
                ch.reset();
            }
        }
        self.profile_states
            .fill(playcore::dsp::BiquadState::default());
    }
}

impl playcore::filter::AudioFilter for EqFilter {
    fn name(&self) -> &str {
        "eq"
    }

    fn apply(&mut self, buf: &mut [f32]) {
        // Bypass: pass through unchanged.
        // The preamp is part of the EQ: it does not apply while bypassed.
        if self.bypass.load(Ordering::Relaxed) {
            self.preamp_gain = 1.0;
            self.active_len = 0;
            // Everything is recomputed when the EQ comes back on.
            self.applied_gains = [0.0_f32.to_bits(); NUM_BANDS];
            self.profile_generation = 0;
            self.profile_preamp = 1.0;
            self.profile_coeffs.clear();
            return;
        }

        // Re-read the gains once per buffer instead of once per sample: the
        // UI updates them at most a few times a second.
        self.refresh_coeffs();
        self.refresh_profile();
        let coeffs = self.coeffs;
        let active = self.active;
        let active = &active[..self.active_len];

        // Ramp the preamp linearly across the buffer to avoid zipper noise.
        let target =
            f32::from_bits(self.shared.preamp.load(Ordering::Relaxed)) * self.profile_preamp;
        let mut gain = self.preamp_gain;
        let step = if buf.is_empty() {
            0.0
        } else {
            (target - gain) / buf.len() as f32
        };
        self.preamp_gain = target;
        let channels = usize::from(self.channels.get());

        for sample in buf.iter_mut() {
            let ch = self.channel_idx as usize;
            self.channel_idx = (self.channel_idx + 1) % self.channels;

            // Preamp first, then the headphone correction, then the bands.
            gain += step;
            let mut out = *sample * gain;
            if !self.profile_coeffs.is_empty() {
                let mut corrected = f64::from(out);
                let states = self.profile_states[ch..].iter_mut().step_by(channels);
                for (state, c) in states.zip(&self.profile_coeffs) {
                    corrected = state.process(c, corrected);
                }
                out = corrected as f32;
            }
            for &band in active {
                out = self.states[band][ch].process(out, &coeffs[band]);
            }
            *sample = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use playcore::filter::AudioFilter;

    #[test]
    fn identity_coefficients_pass_through() {
        let c = BiquadCoeffs::IDENTITY;
        let mut state = BiquadState::default();
        // Identity filter should pass samples through unchanged.
        for i in 0..100 {
            let input = (i as f32) * 0.01;
            let output = state.process(input, &c);
            assert!(
                (output - input).abs() < 1e-6,
                "sample {i}: {output} != {input}"
            );
        }
    }

    #[test]
    fn peaking_q_reproduces_the_coefficients_of_a_q_form_peaking_filter() {
        // Web Audio's peaking filter uses `alpha = sin(w0) / (2Q)`: with the
        // Q of `peaking_q` it must give the cookbook coefficients above.
        for (freq, gain, rate) in [(125.0, 6.0, 44100.0), (4000.0, -9.0, 48000.0)] {
            let c = compute_peaking_eq(freq, gain, rate, 1.0);
            let q = peaking_q(freq, rate, 1.0);
            let a = 10.0_f32.powf(gain / 40.0);
            let w0 = 2.0 * std::f32::consts::PI * freq / rate;
            let alpha = w0.sin() / (2.0 * q);
            let a0 = 1.0 + alpha / a;
            assert!((c.b0 - (1.0 + alpha * a) / a0).abs() < 1e-5);
            assert!((c.b2 - (1.0 - alpha * a) / a0).abs() < 1e-5);
            assert!((c.a2 - (1.0 - alpha / a) / a0).abs() < 1e-5);
        }
    }

    #[test]
    fn controller_remembers_the_gains_it_was_given() {
        let controller = EqController::new(new_shared_coeffs(), Arc::new(AtomicBool::new(true)));
        controller.set_band(2, 4.5);
        assert_eq!(controller.gains()[2], 4.5);
        let all = [1.0, -2.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -6.0];
        controller.set_all(&all);
        assert_eq!(controller.gains(), all);
    }

    #[test]
    fn only_bands_with_a_gain_run_and_a_flat_eq_is_not_shaping() {
        let coeffs = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let controller = EqController::new(Arc::clone(&coeffs), Arc::clone(&bypass));
        let channels = std::num::NonZero::new(1u16).unwrap();
        let mut filter = EqFilter::new(channels, 44_100, coeffs, bypass);
        let signal =
            |n: usize| -> Vec<f32> { (0..n).map(|i| (i as f32 * 0.3).sin() * 0.5).collect() };

        let mut flat = signal(256);
        let expected = flat.clone();
        filter.apply(&mut flat);
        assert_eq!(flat, expected, "a flat EQ leaves the signal bit-exact");
        assert!(!filter.is_shaping());

        controller.set_band(4, 6.0);
        let mut boosted = signal(256);
        filter.apply(&mut boosted);
        assert_ne!(boosted, expected);
        assert!(filter.is_shaping());

        // Back to flat: the band leaves the cascade again.
        controller.set_band(4, 0.0);
        let mut again = signal(256);
        filter.apply(&mut again);
        assert!(!filter.is_shaping());
    }

    #[test]
    fn a_headphone_profile_acts_on_every_channel_until_removed() {
        use crate::player::parametric::FilterKind;

        let shared = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let controller = EqController::new(Arc::clone(&shared), Arc::clone(&bypass));
        let channels = std::num::NonZero::new(2u16).unwrap();
        let mut filter = EqFilter::new(channels, 48_000, shared, Arc::clone(&bypass));
        controller.set_profile(Some(&HeadphoneProfile {
            name: "Test".into(),
            author: String::new(),
            details: String::new(),
            preamp_db: -6.0,
            filters: vec![
                ParametricFilter {
                    kind: FilterKind::Peaking,
                    freq: 1000.0,
                    gain_db: 14.0,
                    q: 2.0,
                },
                // Beyond this stream: leaves the cascade.
                ParametricFilter {
                    kind: FilterKind::HighShelf,
                    freq: 30_000.0,
                    gain_db: 12.0,
                    q: 0.7,
                },
            ],
        }));

        // The left channel at the filter's centre, the right far below it.
        let signal = || -> Vec<f32> {
            (0..48_000)
                .flat_map(|n| {
                    let t = n as f32 / 48_000.0 * 2.0 * std::f32::consts::PI;
                    [0.1 * (1000.0 * t).sin(), 0.1 * (20.0 * t).sin()]
                })
                .collect()
        };
        let peak_db = |buf: &[f32], ch: usize| {
            let tail = buf[buf.len() / 2..].iter().skip(ch).step_by(2);
            20.0 * (tail.fold(0.0_f32, |m, s| m.max(s.abs())) / 0.1).log10()
        };
        let mut buf = signal();
        filter.apply(&mut buf);
        // The preamp ramps over the first buffer only.
        let mut buf = signal();
        filter.apply(&mut buf);
        assert!((peak_db(&buf, 0) - 8.0).abs() < 0.1, "{}", peak_db(&buf, 0));
        assert!((peak_db(&buf, 1) + 6.0).abs() < 0.1, "{}", peak_db(&buf, 1));
        assert!(filter.is_shaping());

        // Bypassing and enabling again brings it back.
        controller.set_enabled(false);
        let mut buf = signal();
        filter.apply(&mut buf);
        assert_eq!(buf, signal());
        controller.set_enabled(true);
        filter.apply(&mut signal());
        assert!(filter.is_shaping());

        controller.set_profile(None);
        filter.apply(&mut signal());
        let mut buf = signal();
        filter.apply(&mut buf);
        assert_eq!(buf, signal(), "bit-exact without a profile");
        assert!(!filter.is_shaping());
    }

    #[test]
    fn zero_gain_produces_identity() {
        let c = compute_peaking_eq(1000.0, 0.0, 44100.0, 1.0);
        assert!((c.b0 - 1.0).abs() < 1e-6);
        assert!(c.b1.abs() < 1e-6);
        assert!(c.b2.abs() < 1e-6);
        assert!(c.a1.abs() < 1e-6);
        assert!(c.a2.abs() < 1e-6);
    }

    #[test]
    fn eq_filter_bypass_passes_buffer_through_unchanged() {
        let coeffs = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(true));
        let channels = std::num::NonZero::new(2u16).unwrap();
        let mut filter = EqFilter::new(channels, 44_100, coeffs, bypass);

        let mut buf: Vec<f32> = (0..100).map(|i| i as f32 * 0.01).collect();
        let expected = buf.clone();
        filter.apply(&mut buf);
        assert_eq!(buf, expected, "bypassed EqFilter must not modify samples");
    }

    #[test]
    fn eq_filter_identity_coefficients_pass_through() {
        // new_shared_coeffs() initializes every band to BiquadCoeffs::IDENTITY.
        let coeffs = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let channels = std::num::NonZero::new(2u16).unwrap();
        let mut filter = EqFilter::new(channels, 44_100, coeffs, bypass);

        let mut buf: Vec<f32> = (0..100).map(|i| i as f32 * 0.01).collect();
        let expected = buf.clone();
        filter.apply(&mut buf);
        for (i, (out, input)) in buf.iter().zip(expected.iter()).enumerate() {
            assert!((out - input).abs() < 1e-5, "sample {i}: {out} != {input}");
        }
    }

    #[test]
    fn db_to_linear_matches_known_values() {
        assert!((db_to_linear(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_linear(-6.0206) - 0.5).abs() < 1e-3);
        assert!((db_to_linear(20.0) - 10.0).abs() < 1e-4);
    }

    #[test]
    fn clamps_limit_bands_and_preamp() {
        assert_eq!(clamp_band_db(30.0), 12.0);
        assert_eq!(clamp_band_db(-30.0), -12.0);
        assert_eq!(clamp_band_db(f32::NAN), 0.0);
        assert_eq!(clamp_preamp_db(-50.0), -20.0);
        assert_eq!(clamp_preamp_db(50.0), 10.0);
        assert_eq!(clamp_preamp_db(-6.5), -6.5);
    }

    #[test]
    fn controller_preamp_is_clamped_and_converted() {
        let controller = EqController::new(new_shared_coeffs(), Arc::new(AtomicBool::new(false)));
        assert_eq!(controller.preamp_linear(), 1.0);
        controller.set_preamp_db(-100.0);
        assert!((controller.preamp_linear() - db_to_linear(-20.0)).abs() < 1e-7);
    }

    #[test]
    fn preamp_scales_signal_when_enabled_and_is_bypassed_when_disabled() {
        let coeffs = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let controller = EqController::new(Arc::clone(&coeffs), Arc::clone(&bypass));
        let channels = std::num::NonZero::new(1u16).unwrap();
        let mut filter = EqFilter::new(channels, 44_100, coeffs, Arc::clone(&bypass));
        controller.set_preamp_db(-6.0206);

        // First buffer ramps; the second one is at the target gain.
        let mut warmup = vec![1.0_f32; 64];
        filter.apply(&mut warmup);
        let mut buf = vec![1.0_f32; 64];
        filter.apply(&mut buf);
        assert!(buf.iter().all(|s| (s - 0.5).abs() < 1e-3));

        bypass.store(true, Ordering::Relaxed);
        let mut buf = vec![1.0_f32; 64];
        filter.apply(&mut buf);
        assert!(buf.iter().all(|s| *s == 1.0));
    }

    #[test]
    fn eq_filter_name_is_eq() {
        let coeffs = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let channels = std::num::NonZero::new(2u16).unwrap();
        let filter = EqFilter::new(channels, 44_100, coeffs, bypass);
        assert_eq!(filter.name(), "eq");
    }

    /// Gain (linear) a mono EQ filter at `sample_rate` applies, once settled,
    /// to a sine at the centre of `band` after that band was set to `gain_db`
    /// *while the filter was already running*.
    fn settled_gain(sample_rate: u32, band: usize, gain_db: f32) -> f32 {
        let shared = new_shared_coeffs();
        let bypass = Arc::new(AtomicBool::new(false));
        let controller = EqController::new(Arc::clone(&shared), Arc::clone(&bypass));
        let mut filter = EqFilter::new(
            std::num::NonZero::new(1u16).unwrap(),
            sample_rate,
            shared,
            bypass,
        );
        filter.apply(&mut [0.0; 16]);
        controller.set_band(band, gain_db);
        let freq = BAND_FREQUENCIES[band];
        let sine: Vec<f32> = (0..sample_rate as usize)
            .map(|n| (2.0 * std::f32::consts::PI * freq * n as f32 / sample_rate as f32).sin())
            .collect();
        let mut buf = sine.clone();
        filter.apply(&mut buf);
        let tail = buf.len() / 2;
        let peak = |b: &[f32]| b[tail..].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        peak(&buf) / peak(&sine)
    }

    #[test]
    fn band_gain_is_reached_at_its_centre_whatever_the_stream_rate() {
        // Coefficients baked for 44.1 kHz would put the 16 kHz band far off
        // its centre at 96 or 192 kHz.
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for (band, db) in [(9, 12.0), (5, -12.0)] {
                let gain = settled_gain(rate, band, db);
                let want = db_to_linear(db);
                assert!(
                    (gain - want).abs() < 0.05 * want,
                    "{rate} Hz band {band}: {gain} vs {want}"
                );
            }
        }
    }
}
