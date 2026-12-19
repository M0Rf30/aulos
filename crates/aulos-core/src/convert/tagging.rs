// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Tags of the converted files: what is read from the source, how loudness
//! tags are translated between ReplayGain and Opus' R128 form, and the write
//! into the finished (not yet renamed) output.

use std::path::Path;

use tagcore::file::{self as tag_file, WriteOptions};
use tagcore::{ImageType, Metadata, keys};

use super::OutputFormat;
use super::dsp::{R128_REFERENCE_LUFS, REPLAYGAIN_REFERENCE_LUFS, from_db, to_db};
use super::settings::CoverMode;

/// Opus loudness tags (RFC 7845 §5.2.1), lowercase like every tagcore key.
const R128_TRACK_GAIN: &str = "r128_track_gain";
const R128_ALBUM_GAIN: &str = "r128_album_gain";

/// The source file's full tag set (every field `tagcore` reads, so MBIDs,
/// ReplayGain, credits, … survive a copy), best-effort: an unreadable source
/// is logged and yields `None`, never a hard error, since the encoded output
/// is valid without tags.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_source_tags(src: &Path) -> Option<Metadata> {
    match tag_file::load(src) {
        Ok(file) => {
            let mut tags = file.metadata;
            // The source's length says nothing about the output (CUE tracks are slices).
            tags.remove(tagcore::metadata::LENGTH);
            Some(tags)
        }
        Err(e) => {
            tracing::warn!("couldn't read tags from {}: {e}", src.display());
            None
        }
    }
}

/// No tags in the browser: `tagcore` reads and writes files by path, on the
/// real file system, so outputs are named from the source file name only.
#[cfg(target_arch = "wasm32")]
pub fn read_source_tags(_src: &Path) -> Option<Metadata> {
    None
}

/// Keeps the pictures `mode` asks for. The front cover is the one typed so,
/// or else the first picture: most rips embed a single untyped one, and
/// that is still what people expect as artwork.
pub fn apply_cover_mode(tags: &mut Metadata, mode: CoverMode) {
    match mode {
        CoverMode::All => {}
        CoverMode::None => tags.images.clear(),
        CoverMode::Front => {
            let idx = tags
                .images
                .iter()
                .position(|p| p.kind == ImageType::Front)
                .unwrap_or(0);
            if idx < tags.images.len() {
                let cover = tags.images.swap_remove(idx);
                tags.images = vec![cover];
            }
        }
    }
}

/// Keys describing one specific recording/track rather than the release;
/// dropped when an album-wide source tag is split into CUE tracks, which
/// get their own from the cue sheet.
const TRACK_LEVEL_KEYS: &[&str] = &[
    keys::TITLE,
    keys::ARTIST,
    keys::ARTISTS,
    keys::TRACKNUMBER,
    keys::TOTALTRACKS,
    keys::DISCNUMBER,
    keys::TITLESORT,
    keys::ARTISTSORT,
    keys::LYRICS,
    keys::ISRC,
    keys::BPM,
    keys::MUSICBRAINZ_RECORDINGID,
    keys::MUSICBRAINZ_TRACKID,
    keys::ACOUSTID_ID,
    keys::ACOUSTID_FINGERPRINT,
    keys::REPLAYGAIN_TRACK_GAIN,
    keys::REPLAYGAIN_TRACK_PEAK,
    R128_TRACK_GAIN,
];

/// Release-level tags of an album-wide source, for CUE-split tracks.
pub fn album_tags(src: &Path) -> Option<Metadata> {
    let mut tags = read_source_tags(src)?;
    for key in TRACK_LEVEL_KEYS {
        tags.remove(key);
    }
    Some(tags)
}

/// ReplayGain values in the form of the `REPLAYGAIN_*` tags.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GainTags {
    /// dB to reach the ReplayGain 2.0 reference (−18 LUFS).
    pub track_gain: Option<f64>,
    /// Linear sample peak (1.0 = full scale).
    pub track_peak: Option<f64>,
    pub album_gain: Option<f64>,
    pub album_peak: Option<f64>,
}

fn parse_db(value: &str) -> Option<f64> {
    let number = value
        .trim()
        .trim_end_matches("dB")
        .trim_end_matches("db")
        .trim();
    number.parse().ok().filter(|v: &f64| v.is_finite())
}

fn parse_peak(value: &str) -> Option<f64> {
    value
        .trim()
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite() && *v >= 0.0)
}

/// An Opus R128 gain (Q7.8 dB relative to −23 LUFS) as ReplayGain dB.
fn r128_to_replaygain(q78: f64) -> f64 {
    q78 / 256.0 + (REPLAYGAIN_REFERENCE_LUFS - R128_REFERENCE_LUFS).abs()
}

/// ReplayGain dB as an Opus R128 gain, Q7.8.
fn replaygain_to_r128(db: f64) -> i32 {
    ((db - (REPLAYGAIN_REFERENCE_LUFS - R128_REFERENCE_LUFS).abs()) * 256.0)
        .round()
        .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i32
}

impl GainTags {
    /// What `tags` say, from `REPLAYGAIN_*` or, failing those, Opus' R128
    /// tags (peaks exist only in the former).
    #[must_use]
    pub fn read(tags: &Metadata) -> Self {
        let get = |key: &str| tags.get(key);
        let r128 = |key: &str| get(key).and_then(parse_db).map(r128_to_replaygain);
        Self {
            track_gain: get(keys::REPLAYGAIN_TRACK_GAIN)
                .and_then(parse_db)
                .or_else(|| r128(R128_TRACK_GAIN)),
            track_peak: get(keys::REPLAYGAIN_TRACK_PEAK).and_then(parse_peak),
            album_gain: get(keys::REPLAYGAIN_ALBUM_GAIN)
                .and_then(parse_db)
                .or_else(|| r128(R128_ALBUM_GAIN)),
            album_peak: get(keys::REPLAYGAIN_ALBUM_PEAK).and_then(parse_peak),
        }
    }

    /// The gain to apply to the audio and the peak it must not push over
    /// full scale: the album's when `prefer_album`, else the track's, each
    /// falling back to the other.
    #[must_use]
    pub fn choose(&self, prefer_album: bool) -> Option<(f64, Option<f64>)> {
        let track = self.track_gain.map(|g| (g, self.track_peak));
        let album = self.album_gain.map(|g| (g, self.album_peak));
        if prefer_album {
            album.or(track)
        } else {
            track.or(album)
        }
    }
}

/// Removes every loudness tag (what a gain baked into the audio, or one
/// measured on another version of it, makes wrong).
pub fn clear_gain_tags(tags: &mut Metadata) {
    for key in [
        keys::REPLAYGAIN_TRACK_GAIN,
        keys::REPLAYGAIN_TRACK_PEAK,
        keys::REPLAYGAIN_ALBUM_GAIN,
        keys::REPLAYGAIN_ALBUM_PEAK,
        R128_TRACK_GAIN,
        R128_ALBUM_GAIN,
    ] {
        tags.remove(key);
    }
}

/// Writes `gain` into `tags` in the form `format` stores: `REPLAYGAIN_*` for
/// everything but Opus, whose players read `R128_*` (Q7.8 dB, relative to
/// −23 LUFS, no peaks) and ignore ReplayGain.
pub fn set_gain_tags(tags: &mut Metadata, format: OutputFormat, gain: &GainTags) {
    clear_gain_tags(tags);
    if format == OutputFormat::Opus {
        if let Some(db) = gain.track_gain {
            tags.set(R128_TRACK_GAIN, replaygain_to_r128(db).to_string());
        }
        if let Some(db) = gain.album_gain {
            tags.set(R128_ALBUM_GAIN, replaygain_to_r128(db).to_string());
        }
        return;
    }
    let db = |v: f64| format!("{v:+.2} dB");
    let peak = |v: f64| format!("{v:.6}");
    if let Some(v) = gain.track_gain {
        tags.set(keys::REPLAYGAIN_TRACK_GAIN, db(v));
    }
    if let Some(v) = gain.track_peak {
        tags.set(keys::REPLAYGAIN_TRACK_PEAK, peak(v));
    }
    if let Some(v) = gain.album_gain {
        tags.set(keys::REPLAYGAIN_ALBUM_GAIN, db(v));
    }
    if let Some(v) = gain.album_peak {
        tags.set(keys::REPLAYGAIN_ALBUM_PEAK, peak(v));
    }
}

/// Carries the loudness tags over to the form `format` reads (the audio is
/// untouched, so the values stay right).
pub fn translate_gain_tags(tags: &mut Metadata, format: OutputFormat) {
    let gain = GainTags::read(tags);
    if gain == GainTags::default() {
        return;
    }
    set_gain_tags(tags, format, &gain);
}

/// A gain's effect on the sample peak.
#[must_use]
pub fn peak_after(peak: f64, gain_db: f64) -> f64 {
    peak * from_db(gain_db)
}

/// The headroom (dB) before a peak of `peak` clips.
#[must_use]
pub fn headroom_db(peak: f64) -> f64 {
    if peak <= 0.0 {
        f64::INFINITY
    } else {
        -to_db(peak)
    }
}

/// Writes `tags` into the finished output via `tagcore` (before it is renamed
/// into place, so nobody ever sees it untagged). A container `tagcore` cannot
/// write, or a write that fails, is reported as the reason; nothing in the
/// browser.
///
/// # Errors
/// The reason the tags could not be written.
pub fn write_output_tags(path: &Path, tags: &Metadata) -> Result<(), String> {
    if cfg!(target_arch = "wasm32")
        || (tags.visible_keys().next().is_none() && tags.images.is_empty())
    {
        return Ok(());
    }
    // A rating is only written when told whose it is.
    let options = WriteOptions {
        rating_email: tags.get("~rating").map(|_| "aulos".to_owned()),
        ..WriteOptions::default()
    };
    tag_file::save(path, tags, &options, false).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaygain_and_r128_convert_both_ways() {
        // −6.5 dB to reach −18 LUFS is −11.5 dB to reach −23: Q7.8 = −2944.
        assert_eq!(replaygain_to_r128(-6.5), -2944);
        assert!((r128_to_replaygain(-2944.0) - -6.5).abs() < 1e-9);
    }

    #[test]
    fn opus_gets_r128_tags_and_no_replaygain() {
        let mut tags = Metadata::new();
        tags.set(keys::REPLAYGAIN_TRACK_GAIN, "-6.50 dB");
        tags.set(keys::REPLAYGAIN_TRACK_PEAK, "0.98");
        translate_gain_tags(&mut tags, OutputFormat::Opus);
        assert_eq!(tags.get(R128_TRACK_GAIN), Some("-2944"));
        assert_eq!(tags.get(keys::REPLAYGAIN_TRACK_GAIN), None);
        assert_eq!(tags.get(keys::REPLAYGAIN_TRACK_PEAK), None);
    }

    #[test]
    fn r128_source_becomes_replaygain_elsewhere() {
        let mut tags = Metadata::new();
        tags.set(R128_TRACK_GAIN, "-2944");
        translate_gain_tags(&mut tags, OutputFormat::Flac);
        assert_eq!(tags.get(keys::REPLAYGAIN_TRACK_GAIN), Some("-6.50 dB"));
        assert_eq!(tags.get(R128_TRACK_GAIN), None);
    }

    #[test]
    fn gain_is_chosen_by_album_preference_with_fallback() {
        let gain = GainTags {
            track_gain: Some(-3.0),
            track_peak: Some(0.9),
            album_gain: Some(-5.0),
            album_peak: Some(0.95),
        };
        assert_eq!(gain.choose(false), Some((-3.0, Some(0.9))));
        assert_eq!(gain.choose(true), Some((-5.0, Some(0.95))));
        let only_track = GainTags {
            track_gain: Some(-3.0),
            ..GainTags::default()
        };
        assert_eq!(only_track.choose(true), Some((-3.0, None)));
        assert_eq!(GainTags::default().choose(false), None);
    }

    #[test]
    fn gain_tags_parse_with_or_without_the_unit() {
        let mut tags = Metadata::new();
        tags.set(keys::REPLAYGAIN_TRACK_GAIN, "+1.25 dB");
        tags.set(keys::REPLAYGAIN_ALBUM_GAIN, "-0.5");
        let gain = GainTags::read(&tags);
        assert_eq!(gain.track_gain, Some(1.25));
        assert_eq!(gain.album_gain, Some(-0.5));
    }

    #[test]
    fn cover_modes_keep_what_they_say() {
        use tagcore::CoverImage;
        let image = |kind| CoverImage::new(vec![1u8], "image/png", kind, "");
        let mut tags = Metadata::new();
        tags.images = vec![image(ImageType::Back), image(ImageType::Front)];
        let mut front = tags.clone();
        apply_cover_mode(&mut front, CoverMode::Front);
        assert_eq!(front.images.len(), 1);
        assert_eq!(front.images[0].kind, ImageType::Front);
        let mut all = tags.clone();
        apply_cover_mode(&mut all, CoverMode::All);
        assert_eq!(all.images.len(), 2);
        apply_cover_mode(&mut tags, CoverMode::None);
        assert!(tags.images.is_empty());
    }
}
