// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The converter's quality, safety and CUE options, and named presets of the
//! whole converter configuration.

use std::path::PathBuf;

use playcore::resample::ResamplerQuality;
use serde::{Deserialize, Serialize};

use super::ChannelMode;
use super::dsp;
use super::encoder::{FlacOptions, LossyOptions, OutputFormat};

/// What to do when the output file already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExistingPolicy {
    /// Write next to it as `name (1).ext`, `name (2).ext`, ….
    #[default]
    Rename,
    /// Leave the existing file alone and do not convert.
    Skip,
    /// Replace it, once the new file is complete.
    Overwrite,
}

/// Dither when reducing to a fixed-point depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DitherMode {
    /// Only when the samples are not an exact copy of the source's (a deeper
    /// or lossy source, or any processing on the way) and the depth is below
    /// 24 bits.
    #[default]
    Auto,
    Off,
    /// Whenever a depth below 24 bits is written.
    On,
}

impl DitherMode {
    /// Whether to dither a write of `out_bits`-deep integer samples (`None`:
    /// not quantized here) of a source with `source_bits`, `processed`
    /// meaning anything but a bit-exact copy of its samples.
    #[must_use]
    pub fn enabled(self, out_bits: Option<u32>, source_bits: Option<u32>, processed: bool) -> bool {
        let Some(bits) = out_bits else {
            return false;
        };
        match self {
            Self::Off => false,
            Self::On => bits < 24,
            Self::Auto => dsp::needs_dither(bits, source_bits, processed),
        }
    }
}

/// Resampler quality/CPU trade-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResamplerSetting {
    Fast,
    Balanced,
    #[default]
    Best,
}

impl ResamplerSetting {
    #[must_use]
    pub fn quality(self) -> ResamplerQuality {
        match self {
            Self::Fast => ResamplerQuality::SincFast,
            Self::Balanced => ResamplerQuality::SincMedium,
            Self::Best => ResamplerQuality::SincBest,
        }
    }
}

/// What happens to loudness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GainMode {
    /// Leave the audio alone and carry the source's ReplayGain tags over.
    #[default]
    Keep,
    /// Apply the source's ReplayGain (album gain when the sheet is an album,
    /// else the track's) to the audio, without clipping, and drop the tags.
    Apply,
    /// Leave the audio alone and write ReplayGain tags measured with EBU R128.
    Scan,
    /// Scale each file to the target loudness (two passes), peak-limited.
    Normalize,
}

/// Where the gap before a CUE track's `INDEX 01` (its `INDEX 00` pregap, or the
/// hidden audio before the first track) goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PregapMode {
    /// To the end of the previous track, as when ripping a CD to one file
    /// each (EAC's default); audio before track 1 becomes a hidden track 0.
    #[default]
    Append,
    /// To the start of its own track; track 1 starts at the start of the file.
    Prepend,
    /// Dropped: every track runs from its `INDEX 01` to the next one.
    Discard,
}

/// Which embedded pictures to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CoverMode {
    /// The front cover only (or the first picture, when none is typed so).
    #[default]
    Front,
    All,
    None,
}

/// The converter's options beyond format and rate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConvertOptions {
    pub resampler: ResamplerSetting,
    pub dither: DitherMode,
    pub gain: GainMode,
    /// The loudness [`GainMode::Normalize`] scales to, in LUFS.
    pub target_lufs: f32,
    /// Keep the output below full scale with a look-ahead limiter even when
    /// nothing else asks for one ([`GainMode::Apply`] and
    /// [`GainMode::Normalize`] always do).
    pub limiter: bool,
    /// The PCM rate a DSD source is decimated to (for the 44.1 kHz family;
    /// the 48 kHz family scales it), before the target rate applies.
    pub dsd_rate: u32,
    pub existing: ExistingPolicy,
    pub pregap: PregapMode,
    pub cover: CoverMode,
    /// Fail a job whose source turned out corrupt or truncated instead of
    /// finishing it with a warning.
    pub strict: bool,
    /// Trim the encoder delay/padding the source flags (MP3/AAC priming), so
    /// the output carries only the real audio.
    pub gapless: bool,
    /// The `ffmpeg` to use for MP3/AAC/Vorbis/ALAC (a file, or the folder that
    /// holds it); `None` searches for one.
    pub ffmpeg_path: Option<PathBuf>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            resampler: ResamplerSetting::default(),
            dither: DitherMode::default(),
            gain: GainMode::default(),
            target_lufs: -18.0,
            limiter: false,
            dsd_rate: 176_400,
            existing: ExistingPolicy::default(),
            pregap: PregapMode::default(),
            cover: CoverMode::default(),
            strict: false,
            gapless: true,
            ffmpeg_path: None,
        }
    }
}

/// Everything about a conversion but where it goes: a named preset the user
/// can recall in one click.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConvertPreset {
    pub name: String,
    pub format: OutputFormat,
    pub sample_rate: Option<u32>,
    pub channels: ChannelMode,
    pub name_pattern: String,
    pub split_cue: bool,
    pub copy_tags: bool,
    pub flac: FlacOptions,
    pub lossy: LossyOptions,
    pub options: ConvertOptions,
}

impl ConvertPreset {
    /// The converter settings of `config`, named `name`.
    #[must_use]
    pub fn capture(name: impl Into<String>, config: &crate::config::Config) -> Self {
        Self {
            name: name.into(),
            format: config.convert_format,
            sample_rate: config.convert_sample_rate,
            channels: config.convert_channels,
            name_pattern: config.convert_name_pattern.clone(),
            split_cue: config.convert_split_cue,
            copy_tags: config.convert_copy_tags,
            flac: config.flac_options,
            lossy: config.lossy_options,
            options: config.convert_options.clone(),
        }
    }

    /// Makes `config` convert the way this preset says (the output folder is
    /// not part of a preset). The ffmpeg path stays the machine's own.
    pub fn apply(&self, config: &mut crate::config::Config) {
        config.convert_format = self.format;
        config.convert_sample_rate = self.sample_rate;
        config.convert_channels = self.channels;
        config.convert_name_pattern.clone_from(&self.name_pattern);
        config.convert_split_cue = self.split_cue;
        config.convert_copy_tags = self.copy_tags;
        config.flac_options = self.flac;
        config.lossy_options = self.lossy;
        let ffmpeg_path = config.convert_options.ffmpeg_path.take();
        config.convert_options = self.options.clone();
        config.convert_options.ffmpeg_path = ffmpeg_path;
    }
}

/// A ready-made recipe offered next to the user's own presets. It sets the
/// format and its quality, the rate and the channels, and leaves the other
/// options as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinPreset {
    /// FLAC at the strongest compression, nothing else changed.
    FlacArchive,
    /// CD-compatible FLAC: 44.1 kHz, 16-bit.
    FlacCd,
    /// Opus 24 kbps mono: speech, audiobooks, podcasts.
    OpusSpeech,
    /// Opus 64 kbps: small files for a phone.
    OpusPhone,
    /// Opus 128 kbps: transparent for most music.
    OpusMusic,
    /// MP3 VBR V2 at 44.1 kHz for old players.
    Mp3Portable,
}

impl BuiltinPreset {
    pub const ALL: [Self; 6] = [
        Self::FlacArchive,
        Self::FlacCd,
        Self::OpusSpeech,
        Self::OpusPhone,
        Self::OpusMusic,
        Self::Mp3Portable,
    ];

    /// Applies the recipe to `config`.
    pub fn apply(self, config: &mut crate::config::Config) {
        use super::encoder::{FlacBitDepth, Mp3Mode};
        config.convert_sample_rate = None;
        config.convert_channels = ChannelMode::Source;
        match self {
            Self::FlacArchive => {
                config.convert_format = OutputFormat::Flac;
                config.flac_options.compression_level = 8;
                config.flac_options.bit_depth = FlacBitDepth::Auto;
            }
            Self::FlacCd => {
                config.convert_format = OutputFormat::Flac;
                config.convert_sample_rate = Some(44_100);
                config.flac_options.bit_depth = FlacBitDepth::Bits16;
            }
            Self::OpusSpeech => {
                config.convert_format = OutputFormat::Opus;
                config.convert_channels = ChannelMode::Mono;
                config.lossy_options.opus_bitrate_kbps = 24;
            }
            Self::OpusPhone => {
                config.convert_format = OutputFormat::Opus;
                config.lossy_options.opus_bitrate_kbps = 64;
            }
            Self::OpusMusic => {
                config.convert_format = OutputFormat::Opus;
                config.lossy_options.opus_bitrate_kbps = 128;
            }
            Self::Mp3Portable => {
                config.convert_format = OutputFormat::Mp3;
                config.convert_sample_rate = Some(44_100);
                config.lossy_options.mp3_mode = Mp3Mode::Vbr(2);
            }
        }
    }
}

/// Why a preset list change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetError {
    /// The name is empty or only spaces.
    EmptyName,
    /// Another preset already has the name.
    NameTaken,
    /// There is no preset at that position.
    Missing,
}

/// Saves `preset` into `list`: replaces the preset of the same name, or adds
/// it at the end. Returns its position.
pub fn save_preset(
    list: &mut Vec<ConvertPreset>,
    mut preset: ConvertPreset,
) -> Result<usize, PresetError> {
    preset.name = preset.name.trim().to_owned();
    if preset.name.is_empty() {
        return Err(PresetError::EmptyName);
    }
    if let Some(at) = list.iter().position(|p| p.name == preset.name) {
        list[at] = preset;
        Ok(at)
    } else {
        list.push(preset);
        Ok(list.len() - 1)
    }
}

/// Renames the preset at `index`.
pub fn rename_preset(
    list: &mut [ConvertPreset],
    index: usize,
    name: &str,
) -> Result<(), PresetError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(PresetError::EmptyName);
    }
    if list
        .iter()
        .enumerate()
        .any(|(i, p)| i != index && p.name == name)
    {
        return Err(PresetError::NameTaken);
    }
    let preset = list.get_mut(index).ok_or(PresetError::Missing)?;
    name.clone_into(&mut preset.name);
    Ok(())
}

/// Removes the preset at `index`.
pub fn delete_preset(list: &mut Vec<ConvertPreset>, index: usize) -> Result<(), PresetError> {
    if index >= list.len() {
        return Err(PresetError::Missing);
    }
    list.remove(index);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_preset_round_trips_the_converter_settings_but_not_the_folder_or_ffmpeg() {
        let mut config = Config {
            convert_format: OutputFormat::Opus,
            convert_sample_rate: Some(48_000),
            convert_out_dir: Some(PathBuf::from("/music/out")),
            ..Config::default()
        };
        config.convert_options.gain = GainMode::Scan;
        config.convert_options.ffmpeg_path = Some(PathBuf::from("/opt/ffmpeg"));
        let preset = ConvertPreset::capture("Phone", &config);

        let mut other = Config {
            convert_out_dir: Some(PathBuf::from("/elsewhere")),
            ..Config::default()
        };
        other.convert_options.ffmpeg_path = Some(PathBuf::from("/usr/bin/ffmpeg"));
        preset.apply(&mut other);

        assert_eq!(other.convert_format, OutputFormat::Opus);
        assert_eq!(other.convert_sample_rate, Some(48_000));
        assert_eq!(other.convert_options.gain, GainMode::Scan);
        assert_eq!(other.convert_out_dir, Some(PathBuf::from("/elsewhere")));
        assert_eq!(
            other.convert_options.ffmpeg_path,
            Some(PathBuf::from("/usr/bin/ffmpeg"))
        );
    }

    #[test]
    fn options_missing_from_an_older_settings_file_take_their_defaults() {
        let options: ConvertOptions = serde_json::from_str(r#"{"gain":"Scan"}"#).unwrap();
        assert_eq!(options.gain, GainMode::Scan);
        assert_eq!(options.resampler, ResamplerSetting::Best);
        assert!(options.gapless);
    }

    fn named(name: &str) -> ConvertPreset {
        ConvertPreset::capture(name, &Config::default())
    }

    #[test]
    fn presets_are_saved_by_name_renamed_and_deleted() {
        let mut list = Vec::new();
        assert_eq!(save_preset(&mut list, named(" Phone ")), Ok(0));
        assert_eq!(list[0].name, "Phone");
        assert_eq!(save_preset(&mut list, named("Archive")), Ok(1));
        let mut changed = named("Phone");
        changed.format = OutputFormat::Opus;
        assert_eq!(save_preset(&mut list, changed), Ok(0), "same name replaces");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].format, OutputFormat::Opus);
        assert_eq!(
            save_preset(&mut list, named("  ")),
            Err(PresetError::EmptyName)
        );

        assert_eq!(
            rename_preset(&mut list, 1, "Phone"),
            Err(PresetError::NameTaken)
        );
        assert_eq!(rename_preset(&mut list, 1, "Vault"), Ok(()));
        assert_eq!(
            rename_preset(&mut list, 1, "Vault"),
            Ok(()),
            "keeping its own name is fine"
        );
        assert_eq!(rename_preset(&mut list, 5, "X"), Err(PresetError::Missing));
        assert_eq!(delete_preset(&mut list, 0), Ok(()));
        assert_eq!(list[0].name, "Vault");
        assert_eq!(delete_preset(&mut list, 3), Err(PresetError::Missing));
    }

    #[test]
    fn builtin_presets_set_the_quality_and_leave_the_other_options() {
        let mut config = Config::default();
        config.convert_options.gain = GainMode::Scan;
        config.convert_name_pattern = "{title}".into();
        BuiltinPreset::OpusSpeech.apply(&mut config);
        assert_eq!(config.convert_format, OutputFormat::Opus);
        assert_eq!(config.lossy_options.opus_bitrate_kbps, 24);
        assert_eq!(config.convert_channels, ChannelMode::Mono);
        assert_eq!(config.convert_options.gain, GainMode::Scan);
        assert_eq!(config.convert_name_pattern, "{title}");
        BuiltinPreset::FlacCd.apply(&mut config);
        assert_eq!(config.convert_sample_rate, Some(44_100));
        assert_eq!(
            config.convert_channels,
            ChannelMode::Source,
            "earlier recipes do not linger"
        );
    }
}
