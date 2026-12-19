// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! What a finished job tells the user besides "done": warnings about outputs
//! that were written but are not what the source promised.

use serde::{Deserialize, Serialize};

use crate::fl;

/// Something worth knowing about an output that was written anyway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WarningKind {
    /// The source decodes to less audio than it says it holds (a corrupt or
    /// cut-off file): the output is shorter than it should be.
    Truncated { missing_ms: u64 },
    /// Samples over full scale were clipped by the encoder.
    Clipped { samples: u64 },
    /// ReplayGain was asked to be applied but the source has none.
    NoReplayGain,
    /// The audio is converted but its tags could not be written.
    TagsNotWritten { reason: String },
    /// The format cannot write the requested sample rate: this one was used.
    RateChanged { requested: u32, used: u32 },
}

/// A [`WarningKind`] and the CUE track (1-based) it concerns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobWarning {
    pub track: Option<u32>,
    pub kind: WarningKind,
}

impl JobWarning {
    /// The warning in the user's language.
    #[must_use]
    pub fn message(&self) -> String {
        let text = match &self.kind {
            WarningKind::Truncated { missing_ms } if *missing_ms == 0 => {
                fl!("converter-warning-truncated-unknown")
            }
            WarningKind::Truncated { missing_ms } => fl!(
                "converter-warning-truncated",
                seconds = format!("{:.1}", *missing_ms as f64 / 1000.0)
            ),
            WarningKind::Clipped { samples } => {
                fl!("converter-warning-clipped", samples = samples.to_string())
            }
            WarningKind::NoReplayGain => fl!("converter-warning-no-replaygain"),
            WarningKind::TagsNotWritten { reason } => {
                fl!("converter-warning-tags", reason = reason.as_str())
            }
            WarningKind::RateChanged { requested, used } => fl!(
                "converter-warning-rate",
                requested = super::source::khz(*requested),
                used = super::source::khz(*used)
            ),
        };
        match self.track {
            Some(track) => fl!(
                "converter-warning-track",
                track = track.to_string(),
                message = text
            ),
            None => text,
        }
    }
}
