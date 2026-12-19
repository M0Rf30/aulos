// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The tag editor's settings: how files are written, how MusicBrainz data is
//! turned into tags, and which cover art is fetched.
//!
//! They live in [`crate::config::Config::tagger`] and reach the editor through
//! [`super::TaggerState::set_settings`]; every field has a default that
//! reproduces what the editor did before it was configurable (apart from the
//! rating, which is now written, see [`WriteSettings::rating_email`]).

use serde::{Deserialize, Serialize};
use tagcore::file as tf;
use tagcore::settings::MetadataSettings;

/// ID3v2 version written to MPEG files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Id3Version {
    /// Keep v2.3 where a file has it, write v2.4 elsewhere.
    #[default]
    Preserve,
    V23,
    V24,
}

/// What to do with a file's ID3v1 tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Id3v1 {
    /// Rewrite one that exists, never add one.
    #[default]
    Preserve,
    /// Always write one.
    Write,
    Remove,
}

/// Text encoding of ID3v2 frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextEncoding {
    /// UTF-8 in v2.4, ISO-8859-1 (UTF-16 where needed) in v2.3.
    #[default]
    Auto,
    Utf8,
    Utf16,
    Latin1,
}

/// What to do with a secondary tag some formats can carry (ID3v2 in FLAC,
/// RIFF INFO in WAV, APEv2 in raw AAC and AC-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Secondary {
    /// Write it from the tags.
    #[default]
    Write,
    Remove,
    /// Leave it as it is.
    Keep,
}

/// How a rating is stored in a Vorbis comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RatingScale {
    /// `RATING=80`.
    #[default]
    Percent,
    /// `RATING=0.8`.
    Fraction,
}

/// How tags are written into files (tagcore's `WriteOptions`, serialisable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WriteSettings {
    pub id3v2_version: Id3Version,
    /// Bytes of padding left after a tag at the front of a file, so later
    /// edits do not rewrite the audio.
    pub padding: usize,
    pub id3v1: Id3v1,
    pub id3_encoding: TextEncoding,
    /// What joins several values in an ID3v2.3 frame.
    pub id3v23_join_with: String,
    /// iTunes' use of `GRP1` for the grouping.
    pub itunes_grouping: bool,
    /// The user a rating belongs to (ID3v2 `POPM`, Vorbis `RATING:<email>`).
    /// Empty: ratings are not written.
    pub rating_email: String,
    pub vorbis_rating_scale: RatingScale,
    pub remove_ape_from_mpeg: bool,
    /// A leading ID3v2 tag of a FLAC file: `Remove` or `Keep`.
    pub flac_id3: Secondary,
    pub remove_empty_flac_seektable: bool,
    /// The INFO chunk of WAV files.
    pub riff_info: Secondary,
    /// Write the INFO chunk as Windows-1252 instead of UTF-8.
    pub riff_info_latin: bool,
    pub aac_ape: Secondary,
    pub ac3_ape: Secondary,
}

impl Default for WriteSettings {
    fn default() -> Self {
        Self {
            id3v2_version: Id3Version::default(),
            padding: 4096,
            id3v1: Id3v1::default(),
            id3_encoding: TextEncoding::default(),
            id3v23_join_with: "/".to_owned(),
            itunes_grouping: false,
            // Without an address the rating shown in the table could not be
            // saved (tagcore leaves ID3v2 ratings alone then).
            rating_email: "users@musicbrainz.org".to_owned(),
            vorbis_rating_scale: RatingScale::default(),
            remove_ape_from_mpeg: false,
            flac_id3: Secondary::Remove,
            remove_empty_flac_seektable: false,
            riff_info: Secondary::Write,
            riff_info_latin: false,
            aac_ape: Secondary::Write,
            ac3_ape: Secondary::Write,
        }
    }
}

impl WriteSettings {
    /// The options tagcore writes with.
    #[must_use]
    pub fn to_options(&self) -> tf::WriteOptions {
        let secondary = |s: Secondary| match s {
            Secondary::Write => tf::ApePolicy::Write,
            Secondary::Remove => tf::ApePolicy::Remove,
            Secondary::Keep => tf::ApePolicy::Keep,
        };
        let email = self.rating_email.trim();
        tf::WriteOptions {
            id3v2_version: match self.id3v2_version {
                Id3Version::Preserve => tf::Id3v2Version::Preserve,
                Id3Version::V23 => tf::Id3v2Version::V3,
                Id3Version::V24 => tf::Id3v2Version::V4,
            },
            padding: self.padding,
            id3v1: match self.id3v1 {
                Id3v1::Preserve => tf::Id3v1Policy::Preserve,
                Id3v1::Write => tf::Id3v1Policy::Write,
                Id3v1::Remove => tf::Id3v1Policy::Remove,
            },
            id3_encoding: match self.id3_encoding {
                TextEncoding::Auto => tf::Id3Encoding::Auto,
                TextEncoding::Utf8 => tf::Id3Encoding::Utf8,
                TextEncoding::Utf16 => tf::Id3Encoding::Utf16,
                TextEncoding::Latin1 => tf::Id3Encoding::Latin1,
            },
            id3v23_join_with: self.id3v23_join_with.clone(),
            itunes_grouping: self.itunes_grouping,
            rating_email: (!email.is_empty()).then(|| email.to_owned()),
            vorbis_rating_scale: match self.vorbis_rating_scale {
                RatingScale::Percent => tf::VorbisRatingScale::Percent,
                RatingScale::Fraction => tf::VorbisRatingScale::Fraction,
            },
            remove_ape_from_mpeg: self.remove_ape_from_mpeg,
            flac_id3: match self.flac_id3 {
                Secondary::Keep => tf::FlacId3::Keep,
                Secondary::Write | Secondary::Remove => tf::FlacId3::Remove,
            },
            remove_empty_flac_seektable: self.remove_empty_flac_seektable,
            riff_info: match self.riff_info {
                Secondary::Write => tf::RiffInfoPolicy::Write,
                Secondary::Remove => tf::RiffInfoPolicy::Remove,
                Secondary::Keep => tf::RiffInfoPolicy::Keep,
            },
            riff_info_encoding: if self.riff_info_latin {
                tf::RiffInfoEncoding::Windows1252
            } else {
                tf::RiffInfoEncoding::Utf8
            },
            aac_ape: secondary(self.aac_ape),
            ac3_ape: secondary(self.ac3_ape),
        }
    }
}

/// The Cover Art Archive image size to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverSize {
    /// 250 px thumbnail.
    Small,
    /// 500 px thumbnail.
    #[default]
    Medium,
    /// 1200 px thumbnail.
    Large,
    /// The uploaded image, whatever its size.
    Original,
}

impl CoverSize {
    /// The suffix of the archive's `front-…` URL (`None`: the original).
    #[must_use]
    pub fn suffix(self) -> Option<&'static str> {
        match self {
            Self::Small => Some("250"),
            Self::Medium => Some("500"),
            Self::Large => Some("1200"),
            Self::Original => None,
        }
    }
}

/// Which cover art is fetched for a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CoverSettings {
    pub size: CoverSize,
    /// When the release has no front cover, use its release group's.
    pub release_group_fallback: bool,
    /// Other image types ([`tagcore::ImageType::name`]) embedded next to the
    /// front cover when the release has them (`back`, `booklet`, …).
    pub extra_types: Vec<String>,
}

impl Default for CoverSettings {
    fn default() -> Self {
        Self {
            size: CoverSize::default(),
            release_group_fallback: true,
            extra_types: Vec::new(),
        }
    }
}

/// Settings of the tag editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaggerSettings {
    pub write: WriteSettings,
    /// How MusicBrainz data becomes tags and which releases are preferred.
    pub metadata: MetadataSettings,
    pub cover: CoverSettings,
    /// Leave a saved file's modification time as it was.
    pub preserve_timestamps: bool,
    /// Read each file back after writing it and report what did not survive.
    pub verify_after_save: bool,
    /// Tags a release never replaces (kept as the file has them).
    pub preserved_tags: Vec<String>,
}

impl Default for TaggerSettings {
    fn default() -> Self {
        Self {
            write: WriteSettings::default(),
            metadata: MetadataSettings::default(),
            cover: CoverSettings::default(),
            preserve_timestamps: false,
            verify_after_save: true,
            preserved_tags: vec!["comment".to_owned(), "lyrics".to_owned()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_survive_a_round_trip_and_missing_fields_take_defaults() {
        let settings = TaggerSettings::default();
        let text = ron::to_string(&settings).unwrap();
        assert_eq!(ron::from_str::<TaggerSettings>(&text).unwrap(), settings);
        let partial: TaggerSettings = ron::from_str("(preserve_timestamps: true)").unwrap();
        assert!(partial.preserve_timestamps);
        assert!(partial.verify_after_save);
        assert_eq!(partial.write, WriteSettings::default());
    }

    #[test]
    fn write_settings_map_onto_tagcores_options() {
        let defaults = WriteSettings::default().to_options();
        assert_eq!(
            defaults.rating_email.as_deref(),
            Some("users@musicbrainz.org")
        );
        assert_eq!(defaults.id3v2_version, tf::Id3v2Version::Preserve);
        let custom = WriteSettings {
            id3v2_version: Id3Version::V23,
            rating_email: "  ".into(),
            flac_id3: Secondary::Keep,
            riff_info_latin: true,
            ..WriteSettings::default()
        }
        .to_options();
        assert_eq!(custom.id3v2_version, tf::Id3v2Version::V3);
        assert_eq!(custom.rating_email, None);
        assert_eq!(custom.flac_id3, tf::FlacId3::Keep);
        assert_eq!(custom.riff_info_encoding, tf::RiffInfoEncoding::Windows1252);
    }
}
