// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! CUE sheet parser and the split plan the converter derives from it.
//!
//! A sheet describes one or several audio files (`FILE`) and the tracks in
//! them (`TRACK nn AUDIO`), each starting at its `INDEX 01` and, when it has
//! a pregap, at an earlier `INDEX 00`. Positions are `mm:ss:ff` in CD frames
//! (75 per second), and are kept as integer frame counts here: converting to
//! seconds as a float and back is what puts a split a sample off.
//!
//! [`CueSheet::plan`] turns the sheet into the audio ranges to write,
//! deciding where each gap goes ([`PregapMode`]). Everything else the sheet
//! says (`REM GENRE`, `CATALOG`, `ISRC`, …) becomes tags
//! ([`CueSheet::track_tags`]); `FLAGS`, `PREGAP`/`POSTGAP` (silence that is
//! not in the file) and sub-indexes above 01 are read and ignored.

use tagcore::{Metadata, keys};

use super::settings::PregapMode;

/// CD frames per second of audio.
pub const FRAMES_PER_SECOND: u64 = 75;

/// One track of a CUE sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CueTrack {
    pub number: u32,
    pub title: String,
    pub performer: String,
    pub songwriter: String,
    pub isrc: String,
    /// `false` for a data track (CD-Extra), which has nothing to convert.
    pub is_audio: bool,
    /// Start of the pregap, in CD frames from the start of its file.
    pub index00: Option<u64>,
    /// Start of the track proper, in CD frames from the start of its file.
    pub index01: u64,
}

/// An audio file of the sheet and the tracks stored in it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CueFile {
    /// The name as written in the sheet (not yet resolved on disk).
    pub name: String,
    pub tracks: Vec<CueTrack>,
}

/// A parsed CUE sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CueSheet {
    pub performer: String,
    pub title: String,
    pub songwriter: String,
    /// The media catalog number (`CATALOG`, a UPC/EAN).
    pub catalog: String,
    pub date: String,
    pub genre: String,
    pub comment: String,
    pub files: Vec<CueFile>,
}

#[derive(Debug, thiserror::Error)]
pub enum CueError {
    #[error("no TRACK entries found in CUE sheet")]
    NoTracks,
    #[error("no audio TRACK entries found in CUE sheet")]
    NoAudioTracks,
    #[error("invalid INDEX timestamp on line {line}: {text:?}")]
    BadTimestamp { line: usize, text: String },
    #[error("track {track} has no INDEX 01")]
    MissingIndex { track: u32 },
    #[error(
        "track {track}'s INDEX 01 doesn't come after the previous track's; CUE indexes must increase"
    )]
    OutOfOrder { track: u32 },
}

/// A range of one of the sheet's audio files to write as one output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Index into [`CueSheet::files`].
    pub file: usize,
    /// Index into that file's tracks; `None` for the hidden audio before the
    /// first track ("track 0").
    pub track: Option<usize>,
    /// First CD frame.
    pub start: u64,
    /// One past the last CD frame; `None`: to the end of the file.
    pub end: Option<u64>,
}

impl CueSheet {
    /// Parses a sheet's text.
    ///
    /// # Errors
    /// A sheet without tracks, with an unreadable timestamp, an audio track
    /// without `INDEX 01`, or whose tracks do not run forward in time.
    pub fn parse(input: &str) -> Result<Self, CueError> {
        let mut sheet = Self::default();
        let mut tracks_seen = false;
        // Whether each track (parallel to `sheet.files[..].tracks[..]`) had an
        // `INDEX 01`: a position of 0 is also "at the start of the file".
        let mut indexed: Vec<Vec<bool>> = Vec::new();

        for (lineno, raw_line) in input.lines().enumerate() {
            let line = raw_line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() {
                continue;
            }
            let (keyword, rest) = split_keyword(line);
            let keyword = keyword.to_ascii_uppercase();
            let in_track = sheet.files.last().is_some_and(|f| !f.tracks.is_empty());

            match keyword.as_str() {
                "REM" => {
                    let (field, value) = split_keyword(rest);
                    let value = unquote(value);
                    match field.to_ascii_uppercase().as_str() {
                        "DATE" if !in_track => sheet.date = value,
                        "GENRE" if !in_track => sheet.genre = value,
                        "COMMENT" if !in_track => sheet.comment = value,
                        _ => {}
                    }
                }
                "CATALOG" if !in_track => sheet.catalog = unquote(rest),
                "FILE" => {
                    sheet.files.push(CueFile {
                        name: file_token(rest),
                        tracks: Vec::new(),
                    });
                    indexed.push(Vec::new());
                }
                "TRACK" => {
                    tracks_seen = true;
                    if sheet.files.is_empty() {
                        // Tracks before any FILE line: the one audio file.
                        sheet.files.push(CueFile::default());
                        indexed.push(Vec::new());
                    }
                    let mut parts = rest.split_whitespace();
                    let file = sheet.files.last_mut().expect("a file was just ensured");
                    let number = parts
                        .next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or_else(|| file.tracks.len() as u32 + 1);
                    let is_audio = parts
                        .next()
                        .is_none_or(|kind| kind.eq_ignore_ascii_case("AUDIO"));
                    file.tracks.push(CueTrack {
                        number,
                        is_audio,
                        ..CueTrack::default()
                    });
                    indexed.last_mut().expect("one per file").push(false);
                }
                "TITLE" | "PERFORMER" | "SONGWRITER" | "ISRC" => {
                    let value = unquote(rest);
                    let track = sheet.files.last_mut().and_then(|f| f.tracks.last_mut());
                    match (keyword.as_str(), track) {
                        ("TITLE", Some(t)) => t.title = value,
                        ("PERFORMER", Some(t)) => t.performer = value,
                        ("SONGWRITER", Some(t)) => t.songwriter = value,
                        ("ISRC", Some(t)) => t.isrc = value,
                        ("TITLE", None) => sheet.title = value,
                        ("PERFORMER", None) => sheet.performer = value,
                        ("SONGWRITER", None) => sheet.songwriter = value,
                        _ => {}
                    }
                }
                "INDEX" => {
                    let mut parts = rest.split_whitespace();
                    let number: Option<u32> = parts.next().and_then(|s| s.parse().ok());
                    let Some(timestamp) = parts.next() else {
                        continue;
                    };
                    if !matches!(number, Some(0 | 1)) {
                        continue;
                    }
                    // EAC's "gaps appended" multi-file sheets end a file with
                    // the next track's INDEX 00 and give its INDEX 01 after the
                    // next FILE line: the track is in the later file, and the
                    // gap stays at the end of the earlier one.
                    if number == Some(1)
                        && let [.., previous, current] = &mut sheet.files[..]
                        && current.tracks.is_empty()
                        && let [.., before, now] = &mut indexed[..]
                        && before.last() == Some(&false)
                        && let Some(track) = previous.tracks.pop()
                    {
                        before.pop();
                        current.tracks.push(CueTrack {
                            index00: None,
                            ..track
                        });
                        now.push(false);
                    }
                    let Some(track) = sheet.files.last_mut().and_then(|f| f.tracks.last_mut())
                    else {
                        continue;
                    };
                    let seen = indexed.last_mut().and_then(|f| f.last_mut());
                    let frames =
                        parse_timestamp(timestamp).ok_or_else(|| CueError::BadTimestamp {
                            line: lineno + 1,
                            text: timestamp.to_owned(),
                        })?;
                    if number == Some(0) {
                        track.index00 = Some(frames);
                    } else {
                        track.index01 = frames;
                        if let Some(seen) = seen {
                            *seen = true;
                        }
                    }
                }
                _ => {}
            }
        }

        if !tracks_seen {
            return Err(CueError::NoTracks);
        }
        sheet.validate(&indexed)?;
        Ok(sheet)
    }

    fn validate(&mut self, indexed: &[Vec<bool>]) -> Result<(), CueError> {
        let mut audio = 0;
        for (file, seen) in self.files.iter_mut().zip(indexed) {
            let mut previous: Option<u64> = None;
            for (track, &has_index) in file.tracks.iter_mut().zip(seen) {
                if !track.is_audio {
                    continue;
                }
                audio += 1;
                if !has_index {
                    return Err(CueError::MissingIndex {
                        track: track.number,
                    });
                }
                // An equal start would make an empty track.
                if previous.is_some_and(|p| track.index01 <= p) {
                    return Err(CueError::OutOfOrder {
                        track: track.number,
                    });
                }
                // A pregap that starts before the previous track did, or after
                // its own track starts, is meaningless: ignore it.
                if track
                    .index00
                    .is_some_and(|p| p > track.index01 || previous.is_some_and(|prev| p < prev))
                {
                    track.index00 = None;
                }
                previous = Some(track.index01);
            }
        }
        if audio == 0 {
            return Err(CueError::NoAudioTracks);
        }
        Ok(())
    }

    /// The audio tracks, in order, across all files.
    #[must_use]
    pub fn audio_track_count(&self) -> usize {
        self.files
            .iter()
            .flat_map(|f| &f.tracks)
            .filter(|t| t.is_audio)
            .count()
    }

    /// The ranges to write, in order: one per audio track, plus the hidden
    /// audio before track 1 when `mode` is [`PregapMode::Append`] (as a
    /// "track 0", like EAC's `00 - (HTOA)`; under a second of lead-in is
    /// silence not worth a file, and is dropped).
    ///
    /// The gap before a track (its `INDEX 00`, or for track 1 the audio
    /// before it) goes where `mode` says. A track followed by a data track
    /// ends where that track's pregap starts. For the files after the first,
    /// audio before their first `INDEX 01` is kept only by
    /// [`PregapMode::Prepend`]: with no previous track in the same file there
    /// is nothing to append it to.
    #[must_use]
    pub fn plan(&self, mode: PregapMode) -> Vec<Segment> {
        let mut segments = Vec::new();
        for (file_index, file) in self.files.iter().enumerate() {
            let tracks = &file.tracks;
            // The start of the audio belonging to `tracks[i]`, the end of the
            // previous one.
            let pregap_start = |i: usize| tracks[i].index00.unwrap_or(tracks[i].index01);
            for (i, track) in tracks.iter().enumerate() {
                if !track.is_audio {
                    continue;
                }
                let first_audio = tracks[..i].iter().all(|t| !t.is_audio);
                let next = tracks.get(i + 1);
                let end = next.map(|n| match (n.is_audio, mode) {
                    (false, _) => pregap_start(i + 1),
                    (true, PregapMode::Append) => n.index01,
                    (true, PregapMode::Prepend | PregapMode::Discard) => pregap_start(i + 1),
                });
                let start = match mode {
                    PregapMode::Prepend if first_audio => 0,
                    PregapMode::Prepend => pregap_start(i),
                    PregapMode::Append | PregapMode::Discard => track.index01,
                };
                if first_audio
                    && file_index == 0
                    && mode == PregapMode::Append
                    && track.index01 >= FRAMES_PER_SECOND
                {
                    segments.push(Segment {
                        file: file_index,
                        track: None,
                        start: 0,
                        end: Some(track.index01),
                    });
                }
                segments.push(Segment {
                    file: file_index,
                    track: Some(i),
                    start,
                    end,
                });
            }
        }
        segments
    }

    /// The tags the sheet gives the output of `segment`.
    #[must_use]
    pub fn track_tags(&self, segment: &Segment) -> Metadata {
        let mut tags = Metadata::new();
        let set = |tags: &mut Metadata, key: &str, value: &str| {
            if !value.is_empty() {
                tags.set(key, value);
            }
        };
        set(&mut tags, keys::ALBUM, &self.title);
        set(&mut tags, keys::ALBUMARTIST, &self.performer);
        set(&mut tags, keys::DATE, &self.date);
        set(&mut tags, keys::GENRE, &self.genre);
        set(&mut tags, keys::COMMENT, &self.comment);
        set(&mut tags, keys::BARCODE, &self.catalog);
        tags.set(keys::TOTALTRACKS, self.audio_track_count().to_string());

        match segment.track {
            Some(index) => {
                let track = &self.files[segment.file].tracks[index];
                let performer = if track.performer.is_empty() {
                    &self.performer
                } else {
                    &track.performer
                };
                set(&mut tags, keys::TITLE, &track.title);
                set(&mut tags, keys::ARTIST, performer);
                let composer = if track.songwriter.is_empty() {
                    &self.songwriter
                } else {
                    &track.songwriter
                };
                set(&mut tags, keys::COMPOSER, composer);
                set(&mut tags, keys::ISRC, &track.isrc);
                tags.set(keys::TRACKNUMBER, track.number.to_string());
            }
            None => {
                set(&mut tags, keys::ARTIST, &self.performer);
                tags.set(keys::TRACKNUMBER, "0");
            }
        }
        tags
    }
}

/// Splits a line into its leading keyword and the (trimmed) remainder.
fn split_keyword(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(pos) => (&line[..pos], line[pos..].trim_start()),
        None => (line, ""),
    }
}

/// The file name of a `FILE` line's argument: a quoted name (spaces
/// allowed) or the first whitespace-delimited token; the trailing type
/// (`WAVE`, ...) is dropped.
fn file_token(rest: &str) -> String {
    if let Some(quoted) = rest.strip_prefix('"') {
        return match quoted.find('"') {
            Some(end) => quoted[..end].to_owned(),
            None => quoted.to_owned(),
        };
    }
    rest.split_whitespace().next().unwrap_or(rest).to_owned()
}

/// Strips a single pair of surrounding double quotes, if present.
fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

/// Parses a CUE `mm:ss:ff` timestamp into CD frames.
fn parse_timestamp(ts: &str) -> Option<u64> {
    let mut parts = ts.split(':');
    let minutes: u64 = parts.next()?.parse().ok()?;
    let seconds: u64 = parts.next()?.parse().ok()?;
    let frames: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    minutes
        .checked_mul(60 * FRAMES_PER_SECOND)?
        .checked_add(seconds.checked_mul(FRAMES_PER_SECOND)?)?
        .checked_add(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"
REM GENRE "Progressive Rock"
REM DATE 1977
REM COMMENT "ExactAudioCopy v1.5"
CATALOG 0602527999999
PERFORMER "Pink Floyd"
TITLE "Animals"
FILE "animals.flac" WAVE
  TRACK 01 AUDIO
    TITLE "Pigs on the Wing, Pt. 1"
    PERFORMER "Pink Floyd"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Dogs"
    SONGWRITER "Waters/Gilmour"
    ISRC GBAYE7700001
    INDEX 00 01:23:50
    INDEX 01 01:24:00
"#;

    fn segments(sheet: &str, mode: PregapMode) -> Vec<(Option<u32>, u64, Option<u64>)> {
        let sheet = CueSheet::parse(sheet).unwrap();
        sheet
            .plan(mode)
            .iter()
            .map(|s| {
                (
                    s.track.map(|t| sheet.files[s.file].tracks[t].number),
                    s.start,
                    s.end,
                )
            })
            .collect()
    }

    /// Track 1 at 2 s, track 2 at 4 s with a 0.5 s pregap, then a data track.
    const GAPS: &str = "FILE \"a.wav\" WAVE\n\
        TRACK 01 AUDIO\nINDEX 01 00:02:00\n\
        TRACK 02 AUDIO\nINDEX 00 00:03:60\nINDEX 01 00:04:00\n\
        TRACK 03 AUDIO\nINDEX 01 00:06:00\n\
        TRACK 04 MODE1/2352\nINDEX 00 00:07:00\nINDEX 01 00:08:00\n";

    #[test]
    fn parses_sheet_and_track_fields() {
        let sheet = CueSheet::parse(FIXTURE).unwrap();
        assert_eq!(sheet.performer, "Pink Floyd");
        assert_eq!(sheet.title, "Animals");
        assert_eq!(sheet.genre, "Progressive Rock");
        assert_eq!(sheet.date, "1977");
        assert_eq!(sheet.comment, "ExactAudioCopy v1.5");
        assert_eq!(sheet.catalog, "0602527999999");
        assert_eq!(sheet.files.len(), 1);
        assert_eq!(sheet.files[0].name, "animals.flac");
        let tracks = &sheet.files[0].tracks;
        assert_eq!(tracks[0].title, "Pigs on the Wing, Pt. 1");
        assert_eq!(tracks[0].performer, "Pink Floyd");
        assert_eq!(tracks[1].index00, Some(83 * 75 + 50));
        assert_eq!(tracks[1].index01, 84 * 75);
        assert_eq!(tracks[1].songwriter, "Waters/Gilmour");
        assert_eq!(tracks[1].isrc, "GBAYE7700001");
    }

    #[test]
    fn tags_carry_the_album_and_track_fields() {
        let sheet = CueSheet::parse(FIXTURE).unwrap();
        let plan = sheet.plan(PregapMode::Append);
        let tags = sheet.track_tags(&plan[1]);
        assert_eq!(tags.get(keys::TITLE), Some("Dogs"));
        assert_eq!(
            tags.get(keys::ARTIST),
            Some("Pink Floyd"),
            "sheet performer"
        );
        assert_eq!(tags.get(keys::ALBUM), Some("Animals"));
        assert_eq!(tags.get(keys::ALBUMARTIST), Some("Pink Floyd"));
        assert_eq!(tags.get(keys::DATE), Some("1977"));
        assert_eq!(tags.get(keys::GENRE), Some("Progressive Rock"));
        assert_eq!(tags.get(keys::COMPOSER), Some("Waters/Gilmour"));
        assert_eq!(tags.get(keys::ISRC), Some("GBAYE7700001"));
        assert_eq!(tags.get(keys::BARCODE), Some("0602527999999"));
        assert_eq!(tags.get(keys::TRACKNUMBER), Some("2"));
        assert_eq!(tags.get(keys::TOTALTRACKS), Some("2"));
    }

    #[test]
    fn appended_gaps_end_the_previous_track_and_the_lead_in_is_a_hidden_track() {
        assert_eq!(
            segments(GAPS, PregapMode::Append),
            [
                (None, 0, Some(150)),
                (Some(1), 150, Some(300)),
                (Some(2), 300, Some(450)),
                // Ends where the data track's pregap starts.
                (Some(3), 450, Some(525)),
            ]
        );
    }

    #[test]
    fn prepended_gaps_start_their_own_track() {
        assert_eq!(
            segments(GAPS, PregapMode::Prepend),
            [
                (Some(1), 0, Some(285)),
                (Some(2), 285, Some(450)),
                (Some(3), 450, Some(525)),
            ]
        );
    }

    #[test]
    fn discarded_gaps_are_cut_out() {
        assert_eq!(
            segments(GAPS, PregapMode::Discard),
            [
                (Some(1), 150, Some(285)),
                (Some(2), 300, Some(450)),
                (Some(3), 450, Some(525)),
            ]
        );
    }

    #[test]
    fn a_lead_in_under_a_second_is_not_a_hidden_track() {
        let sheet = "FILE \"a.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:30\nTRACK 02 AUDIO\nINDEX 01 03:00:00\n";
        let plan = segments(sheet, PregapMode::Append);
        assert_eq!(
            plan.iter().map(|s| s.0).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        assert_eq!(
            plan[0].1, 30,
            "the track itself still starts at its INDEX 01"
        );
    }

    #[test]
    fn no_hidden_track_when_the_first_track_starts_the_file() {
        let plan = segments(FIXTURE, PregapMode::Append);
        assert_eq!(plan[0].0, Some(1));
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[1], (Some(2), 84 * 75, None));
    }

    #[test]
    fn sheets_with_a_file_per_track_are_supported() {
        let sheet = "FILE \"01.flac\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
                     FILE \"02.flac\" WAVE\nTRACK 02 AUDIO\nINDEX 00 00:00:00\nINDEX 01 00:01:00\n";
        let parsed = CueSheet::parse(sheet).unwrap();
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.audio_track_count(), 2);
        let plan = parsed.plan(PregapMode::Append);
        assert_eq!(
            plan.iter()
                .map(|s| (s.file, s.start, s.end))
                .collect::<Vec<_>>(),
            [(0, 0, None), (1, 75, None)]
        );
        let prepend = parsed.plan(PregapMode::Prepend);
        assert_eq!(
            prepend[1].start, 0,
            "a later file keeps its lead-in when prepending"
        );
    }

    #[test]
    fn a_gap_ending_the_previous_file_does_not_strand_its_track() {
        let sheet = "FILE \"01.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n\
                     TRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 00 03:00:00\n\
                     FILE \"02.wav\" WAVE\nINDEX 01 00:00:00\n";
        let parsed = CueSheet::parse(sheet).unwrap();
        assert_eq!(parsed.files[1].tracks[0].title, "Two");
        assert_eq!(
            segments(sheet, PregapMode::Append),
            [(Some(1), 0, None), (Some(2), 0, None)]
        );
    }

    #[test]
    fn keywords_are_case_insensitive_and_a_bom_is_ignored() {
        let sheet =
            "\u{feff}file \"a.wav\" wave\ntrack 01 audio\n  title \"x\"\n  index 01 00:00:00\n";
        let parsed = CueSheet::parse(sheet).unwrap();
        assert_eq!(parsed.files[0].tracks[0].title, "x");
        assert!(parsed.files[0].tracks[0].is_audio);
    }

    #[test]
    fn parses_file_names_with_spaces_and_unquoted() {
        let spaced =
            CueSheet::parse("FILE \"My Album.flac\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n")
                .unwrap();
        assert_eq!(spaced.files[0].name, "My Album.flac");
        let bare =
            CueSheet::parse("FILE album.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n").unwrap();
        assert_eq!(bare.files[0].name, "album.flac");
    }

    #[test]
    fn overflowing_timestamp_is_rejected() {
        assert_eq!(parse_timestamp("99999999999999999:00:00"), None);
        assert_eq!(parse_timestamp("01:02:03"), Some(75 * 62 + 3));
    }

    #[test]
    fn rejects_sheet_with_no_tracks() {
        assert!(matches!(
            CueSheet::parse("REM nothing here\n"),
            Err(CueError::NoTracks)
        ));
        assert!(matches!(
            CueSheet::parse("TRACK 01 MODE1/2352\nINDEX 01 00:00:00\n"),
            Err(CueError::NoAudioTracks)
        ));
    }

    #[test]
    fn rejects_bad_timestamp_and_missing_index() {
        assert!(matches!(
            CueSheet::parse("TRACK 01 AUDIO\nINDEX 01 not-a-timestamp\n"),
            Err(CueError::BadTimestamp { .. })
        ));
        assert!(matches!(
            CueSheet::parse("TRACK 01 AUDIO\nTITLE \"x\"\n"),
            Err(CueError::MissingIndex { track: 1 })
        ));
    }

    #[test]
    fn rejects_tracks_that_do_not_run_forward() {
        let same = "TRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:00:00\n";
        assert!(matches!(
            CueSheet::parse(same),
            Err(CueError::OutOfOrder { track: 2 })
        ));
        let backwards = "TRACK 01 AUDIO\nINDEX 01 02:00:00\nTRACK 02 AUDIO\nINDEX 01 01:00:00\n";
        assert!(matches!(
            CueSheet::parse(backwards),
            Err(CueError::OutOfOrder { track: 2 })
        ));
    }
}
