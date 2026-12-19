// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Gain staging shared by the native engine and the browser backend:
//! ReplayGain conversion.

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
