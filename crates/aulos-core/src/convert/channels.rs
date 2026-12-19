// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Output channel layout of a conversion job. The mixing itself is
//! [`crate::channel_mix::Mixer`], shared with the playback engine.

use serde::{Deserialize, Serialize};

/// Output channel layout of a conversion job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChannelMode {
    /// Keep the source's channel count.
    #[default]
    Source,
    Mono,
    Stereo,
}

impl ChannelMode {
    pub const ALL: [ChannelMode; 3] = [Self::Source, Self::Mono, Self::Stereo];

    /// Channel count of the output for a source with `source` channels.
    #[must_use]
    pub fn output_channels(self, source: u16) -> u16 {
        match self {
            Self::Source => source,
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_channels_follows_the_mode() {
        assert_eq!(ChannelMode::Source.output_channels(6), 6);
        assert_eq!(ChannelMode::Mono.output_channels(6), 1);
        assert_eq!(ChannelMode::Stereo.output_channels(1), 2);
    }
}
