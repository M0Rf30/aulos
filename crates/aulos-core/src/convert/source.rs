// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! What a conversion job's source file is: codec, bit depth, sample rate,
//! channels, duration and size, probed once through symphonia when the job is
//! queued (blocking — run [`SourceInfo::probe`] off the UI thread). Shown on
//! the job row (`FLAC 24/96 → Opus 160`) and used by [`super::estimate`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::cue::CueSheet;
use super::fs;
use super::{ConvertError, JobKind};
use crate::library::tech_info;

/// Probed facts about a job's source audio.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceInfo {
    /// Codec label (`FLAC`, `MP3`, `PCM`, …).
    pub codec: String,
    /// Bits per sample; `None` for lossy codecs, which have no bit depth.
    pub bit_depth: Option<u32>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub duration: Option<Duration>,
    /// Size of the audio file (for a CUE job, the referenced audio file).
    pub bytes: u64,
    pub lossless: bool,
    /// Tracks in the CUE sheet; `None` for a plain file.
    pub cue_tracks: Option<u32>,
}

/// A CUE sheet with the audio file each of its `FILE` entries resolves to.
#[derive(Debug, Clone)]
pub(crate) struct CueSource {
    pub sheet: CueSheet,
    /// Parallel to `sheet.files`.
    pub audio: Vec<PathBuf>,
}

impl CueSource {
    /// Reads and parses the sheet at `cue_path`.
    pub(crate) fn load(cue_path: &Path) -> Result<Self, ConvertError> {
        let text = crate::library::m3u::decode_text(&fs::read(cue_path)?);
        let sheet = CueSheet::parse(&text).map_err(|e| ConvertError::Cue(e.to_string()))?;
        let single = sheet.files.len() == 1;
        let audio = sheet
            .files
            .iter()
            .map(|file| cue_audio_path(cue_path, &file.name, single))
            .collect();
        Ok(Self { sheet, audio })
    }
}

/// The audio file a CUE sheet at `cue_path` refers to as `name`.
///
/// Only the final component of `name` (either separator style) is honoured,
/// so a sheet cannot point outside its own directory. A rip is often renamed
/// or converted afterwards, so when the file is not there the same name in
/// another case, the same stem with another audio extension, and (for a
/// single-file sheet) a sibling sharing the sheet's own stem are tried. The
/// named path itself is returned when nothing matches, for the error to name.
pub(crate) fn cue_audio_path(cue_path: &Path, name: &str, single_file: bool) -> PathBuf {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let dir = cue_path.parent().unwrap_or_else(|| Path::new(""));
    let target = dir.join(name);
    if name.is_empty() {
        return target;
    }
    // The directory is listed even when `target` exists: a case-insensitive file system
    // (macOS, Windows) finds it under any casing, and the file's own name is what is wanted.
    let files = fs::list_files(dir);
    if files
        .iter()
        .any(|p| p.file_name() == Some(std::ffi::OsStr::new(name)))
    {
        return target;
    }
    let name_of = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let wanted = name.to_lowercase();
    if let Some(same) = files
        .iter()
        .find(|p| name_of(p).as_deref() == Some(&wanted))
    {
        return same.clone();
    }
    if fs::exists(&target) {
        return target;
    }
    let is_audio = |p: &&PathBuf| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            playcore::format::SUPPORTED_EXTENSIONS
                .iter()
                .any(|s| s.eq_ignore_ascii_case(e))
        })
    };
    let stem_of = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().to_lowercase());
    let mut stems = vec![stem_of(Path::new(name))];
    if single_file {
        stems.push(stem_of(cue_path));
    }
    for stem in stems.into_iter().flatten() {
        let mut found: Vec<&PathBuf> = files
            .iter()
            .filter(is_audio)
            .filter(|p| stem_of(p).as_deref() == Some(stem.as_str()))
            .collect();
        found.sort();
        if let Some(first) = found.first() {
            return (*first).clone();
        }
    }
    target
}

impl SourceInfo {
    /// Probes `source` (for [`JobKind::CueSplit`], the `.cue` sheet: its
    /// audio file is probed and the tracks counted). `None` when the file
    /// can't be read or isn't audio — the job will fail properly when run.
    #[must_use]
    pub fn probe(source: &Path, kind: JobKind) -> Option<Self> {
        let (audio, cue_tracks) = match kind {
            JobKind::Convert => (vec![source.to_path_buf()], None),
            JobKind::CueSplit => {
                let cue = CueSource::load(source).ok()?;
                let tracks = cue.sheet.audio_track_count();
                (cue.audio, Some(u32::try_from(tracks).unwrap_or(u32::MAX)))
            }
        };
        let mut infos = audio.iter().map(|path| {
            let size = fs::len(path).ok()?;
            tech_info::probe_source(path, fs::open(path).ok()?, size).ok()
        });
        let info = infos.next()??;
        // A sheet over several files is one album: its length and size are the sum.
        let (mut duration, mut bytes) = (info.duration, info.file_size.unwrap_or(0));
        for rest in infos {
            let rest = rest?;
            duration = duration.zip(rest.duration).map(|(a, b)| a + b);
            bytes += rest.file_size.unwrap_or(0);
        }
        Some(Self {
            codec: codec_label(info.codec_short.as_deref()?),
            bit_depth: info.bits_per_sample,
            sample_rate: info.sample_rate,
            channels: info.channels,
            duration,
            bytes,
            lossless: info.lossless.unwrap_or(false),
            cue_tracks,
        })
    }

    /// `FLAC 24/96`, `MP3 44.1 kHz`, or just the codec when the rate is
    /// unknown.
    #[must_use]
    pub fn label(&self) -> String {
        match (self.bit_depth, self.sample_rate) {
            (Some(bits), Some(rate)) => format!("{} {bits}/{}", self.codec, khz(rate)),
            (None, Some(rate)) => format!("{} {} kHz", self.codec, khz(rate)),
            _ => self.codec.clone(),
        }
    }
}

/// Display name of a symphonia codec short name.
fn codec_label(short: &str) -> String {
    match short {
        "vorbis" => "Vorbis".to_owned(),
        "wavpack" => "WavPack".to_owned(),
        s if s.starts_with("pcm") => "PCM".to_owned(),
        s if s.starts_with("dsd") => "DSD".to_owned(),
        s => s.to_ascii_uppercase(),
    }
}

/// A sample rate in kHz without a trailing `.0` (`96`, `44.1`).
#[must_use]
pub fn khz(hz: u32) -> String {
    let value = f64::from(hz) / 1000.0;
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// Extensions (lower case) of what the converter takes besides the formats
/// the player decodes: CUE sheets and the video containers whose audio track
/// is converted.
pub const EXTRA_EXTENSIONS: [&str; 4] = ["cue", "mkv", "mov", "avi"];

#[cfg(not(target_arch = "wasm32"))]
fn is_source_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    playcore::format::SUPPORTED_EXTENSIONS.contains(&ext.as_str())
        || EXTRA_EXTENSIONS.contains(&ext.as_str())
}

/// Expands the folders in `paths` into the convertible files below them
/// (name order, hidden entries skipped); files pass through untouched. In a
/// folder with a CUE sheet the audio the sheet names is left out: the sheet
/// converts it, and adding both would write every track twice.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn collect_sources(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    use std::collections::HashSet;

    fn visit(dir: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
        // A folder reached again through a link (to an ancestor, say) is
        // walked once, not until the path gets too long.
        if let Ok(real) = std::fs::canonicalize(dir)
            && !seen.insert(real)
        {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .collect();
        entries.sort();
        let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|p| p.is_dir());
        let files: Vec<PathBuf> = files.into_iter().filter(|p| is_source_file(p)).collect();
        let covered: Vec<PathBuf> = files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue")))
            .filter_map(|cue| CueSource::load(cue).ok())
            .flat_map(|cue| cue.audio)
            .collect();
        out.extend(files.into_iter().filter(|p| !covered.contains(p)));
        for sub in dirs {
            visit(&sub, seen, out);
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for path in paths {
        if path.is_dir() {
            visit(&path, &mut seen, &mut out);
        } else {
            out.push(path);
        }
    }
    out
}

/// The browser has no folders to walk.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn collect_sources(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_audio_falls_back_to_same_stem_sibling() {
        let dir = std::env::temp_dir().join(format!("aulos-cue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cue = dir.join("album.cue");
        std::fs::write(dir.join("album.flac"), b"x").unwrap();
        assert_eq!(
            cue_audio_path(&cue, "album.wav", true),
            dir.join("album.flac")
        );
        std::fs::write(dir.join("album.wav"), b"x").unwrap();
        assert_eq!(
            cue_audio_path(&cue, "album.wav", true),
            dir.join("album.wav")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cue_audio_matches_case_and_per_file_stems_and_stays_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("aulos-cue-multi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cue = dir.join("disc.cue");
        std::fs::write(dir.join("Track01.FLAC"), b"x").unwrap();
        std::fs::write(dir.join("track02.flac"), b"x").unwrap();
        // Another case, another extension; the sheet's own stem is no use for a multi-file sheet.
        assert_eq!(
            cue_audio_path(&cue, "track01.flac", false),
            dir.join("Track01.FLAC")
        );
        assert_eq!(
            cue_audio_path(&cue, "Track02.wav", false),
            dir.join("track02.flac")
        );
        assert_eq!(
            cue_audio_path(&cue, "..\\..\\etc\\Track02.wav", false),
            dir.join("track02.flac")
        );
        assert_eq!(
            cue_audio_path(&cue, "gone.wav", false),
            dir.join("gone.wav")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn info() -> SourceInfo {
        SourceInfo {
            codec: "FLAC".into(),
            bit_depth: Some(24),
            sample_rate: Some(96_000),
            channels: Some(2),
            duration: Some(Duration::from_secs(10)),
            bytes: 1000,
            lossless: true,
            cue_tracks: None,
        }
    }

    #[test]
    fn label_shows_depth_and_rate_for_lossless_sources() {
        assert_eq!(info().label(), "FLAC 24/96");
        let mut cd = info();
        cd.bit_depth = Some(16);
        cd.sample_rate = Some(44_100);
        assert_eq!(cd.label(), "FLAC 16/44.1");
    }

    #[test]
    fn label_of_a_lossy_source_has_no_bit_depth() {
        let mut mp3 = info();
        mp3.codec = "MP3".into();
        mp3.bit_depth = None;
        mp3.sample_rate = Some(44_100);
        assert_eq!(mp3.label(), "MP3 44.1 kHz");
        mp3.sample_rate = None;
        assert_eq!(mp3.label(), "MP3");
    }

    #[test]
    fn codec_names_are_normalized() {
        assert_eq!(codec_label("flac"), "FLAC");
        assert_eq!(codec_label("pcm_s16le"), "PCM");
        assert_eq!(codec_label("vorbis"), "Vorbis");
        assert_eq!(codec_label("dsd_lsbf"), "DSD");
    }

    #[test]
    fn khz_drops_a_zero_fraction() {
        assert_eq!(khz(48_000), "48");
        assert_eq!(khz(44_100), "44.1");
        assert_eq!(khz(22_050), "22.05");
    }

    #[test]
    fn probe_reads_a_wav_and_a_cue_sheet() {
        let dir = std::env::temp_dir().join(format!("aulos-source-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("album.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&wav, spec).unwrap();
        for _ in 0..44_100 * 2 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
        let cue_path = dir.join("album.cue");
        std::fs::write(
            &cue_path,
            "FILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:00:50\n",
        )
        .unwrap();

        let plain = SourceInfo::probe(&wav, JobKind::Convert).expect("wav probes");
        assert_eq!(plain.codec, "PCM");
        assert_eq!(plain.bit_depth, Some(16));
        assert_eq!(plain.sample_rate, Some(44_100));
        assert_eq!(plain.channels, Some(2));
        assert!(plain.bytes > 0);
        assert_eq!(plain.cue_tracks, None);

        let sheet = SourceInfo::probe(&cue_path, JobKind::CueSplit).expect("cue probes");
        assert_eq!(sheet.cue_tracks, Some(2));
        assert_eq!(sheet.bytes, plain.bytes);

        assert!(SourceInfo::probe(&dir.join("missing.wav"), JobKind::Convert).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn folders_expand_to_their_audio_without_what_a_cue_sheet_covers() {
        let dir = std::env::temp_dir().join(format!("aulos-collect-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("album")).unwrap();
        std::fs::create_dir_all(dir.join("loose")).unwrap();
        for f in [
            "album/album.flac",
            "album/cover.jpg",
            "loose/b.mp3",
            "loose/a.flac",
            "loose/.hidden.flac",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        std::fs::write(
            dir.join("album/album.cue"),
            "FILE \"album.flac\" WAVE\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\n",
        )
        .unwrap();
        let single = dir.join("single.wav");
        let got = collect_sources(vec![dir.clone(), single.clone()]);
        // `Path` equality goes by components, so the separator style does not matter.
        let names: Vec<&Path> = got
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap_or(p))
            .collect();
        assert_eq!(
            names,
            [
                Path::new("album/album.cue"),
                Path::new("loose/a.flac"),
                Path::new("loose/b.mp3"),
                Path::new("single.wav"),
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
