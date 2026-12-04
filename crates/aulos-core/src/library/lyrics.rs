// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Lyrics fetching from embedded tags and online sources.

use super::tags;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use super::{LyricLine, Lyrics};

/// Regex matching a single LRC timestamp: `[mm:ss.xx]` or `[mm:ss.xxx]`.
static LRC_TIMESTAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d{2,}):(\d{2})\.(\d{2,3})\]").unwrap());

/// Regex matching an LRC metadata tag line such as `[ar:Artist]` or `[offset:+100]`.
static LRC_METADATA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[A-Za-z#]+:[^\]]*\]$").unwrap());

/// Parse LRC-formatted text into a [`Lyrics`] value.
///
/// Recognised timestamp formats:
///   - `[mm:ss.xx]text`   (centiseconds)
///   - `[mm:ss.xxx]text`  (milliseconds)
///
/// Multiple timestamps may precede the same text on one line, e.g.
/// `[01:23.45][02:34.56]shared text`.
///
/// Untimed, non-empty, non-metadata lines directly below a timestamped line
/// are translations: they are attached to every entry produced by that
/// timestamped line.  A blank line or a metadata tag ends the attachment, and
/// untimed lines before the first timestamp are ignored.  If no timestamps are
/// found at all the full input is returned as [`Lyrics::Unsynced`].
pub fn parse_lrc(text: &str) -> Lyrics {
    let mut lines: Vec<LyricLine> = Vec::new();
    // Index in `lines` of the first entry produced by the last timed line,
    // while untimed lines may still attach to it.
    let mut attach_from: Option<usize> = None;

    for raw_line in text.lines() {
        let raw_line = raw_line.trim();
        if raw_line.is_empty() {
            attach_from = None;
            continue;
        }

        // Collect all timestamps on this line.
        let timestamps: Vec<u64> = LRC_TIMESTAMP_RE
            .captures_iter(raw_line)
            .filter_map(|cap| {
                let minutes: u64 = cap[1].parse().ok()?;
                let seconds: u64 = cap[2].parse().ok()?;
                let frac_str = &cap[3];
                let frac_ms: u64 = if frac_str.len() == 2 {
                    // Centiseconds → milliseconds
                    frac_str.parse::<u64>().ok()? * 10
                } else {
                    // Already milliseconds
                    frac_str.parse().ok()?
                };
                // Minutes come from untrusted text and may be any width.
                minutes
                    .checked_mul(60_000)?
                    .checked_add(seconds * 1_000 + frac_ms)
            })
            .collect();

        if timestamps.is_empty() {
            if LRC_METADATA_RE.is_match(raw_line) {
                attach_from = None;
            } else if let Some(from) = attach_from {
                for line in &mut lines[from..] {
                    line.translations.push(raw_line.to_string());
                }
            }
            continue;
        }

        // Strip all timestamps from the line to get the text portion.
        let lyric_text = LRC_TIMESTAMP_RE
            .replace_all(raw_line, "")
            .trim()
            .to_string();

        attach_from = Some(lines.len());
        for ts in timestamps {
            lines.push(LyricLine {
                timestamp_ms: ts,
                text: lyric_text.clone(),
                translations: Vec::new(),
            });
        }
    }

    if lines.is_empty() {
        Lyrics::Unsynced(text.to_string())
    } else {
        lines.sort_by_key(|l| l.timestamp_ms);
        Lyrics::Synced(lines)
    }
}

/// Returns `true` if the text looks like it contains LRC timestamps.
fn looks_like_lrc(text: &str) -> bool {
    LRC_TIMESTAMP_RE.is_match(text)
}

/// Provides lyrics from various sources.
pub struct LyricsProvider;

impl LyricsProvider {
    /// Extract embedded lyrics from the audio file's tags.
    ///
    /// If the embedded text contains LRC timestamps it is parsed into
    /// [`Lyrics::Synced`]; otherwise it is returned as [`Lyrics::Unsynced`].
    pub fn from_tags(path: &Path) -> Option<Lyrics> {
        let probed = tags::probe(path, false)?;
        let text = probed.tags.lyrics?;

        if text.trim().is_empty() {
            return None;
        }

        if looks_like_lrc(&text) {
            Some(parse_lrc(&text))
        } else {
            Some(Lyrics::Unsynced(text))
        }
    }

    /// Fetch lyrics from the LRCLIB API (free, no key required).
    ///
    /// Returns [`Lyrics::Synced`] when the API provides `syncedLyrics`,
    /// otherwise [`Lyrics::Unsynced`] from `plainLyrics`.
    pub async fn fetch_online(artist: &str, title: &str) -> Option<Lyrics> {
        let url = lrclib_url(artist, title);

        let client = crate::http::client(Duration::from_secs(10)).ok()?;
        let response = client.get(&url).send().await.ok()?;

        if !response.status().is_success() {
            return None;
        }

        let json: serde_json::Value = response.json().await.ok()?;

        // Prefer synced lyrics — parse the LRC text into Lyrics::Synced.
        if let Some(synced) = json.get("syncedLyrics").and_then(|v| v.as_str())
            && !synced.trim().is_empty()
        {
            return Some(parse_lrc(synced));
        }

        // Fall back to plain lyrics.
        json.get("plainLyrics")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| Lyrics::Unsynced(s.to_string()))
    }

    /// Look for a `.lrc` file next to the audio file.
    ///
    /// The file content is parsed with [`parse_lrc`]; if no timestamps are
    /// found the text is returned as [`Lyrics::Unsynced`].
    pub fn from_lrc_file(audio_path: &Path) -> Option<Lyrics> {
        let lrc_path = audio_path.with_extension("lrc");
        if lrc_path.exists() {
            let text = std::fs::read_to_string(&lrc_path).ok()?;
            if text.trim().is_empty() {
                return None;
            }
            if looks_like_lrc(&text) {
                Some(parse_lrc(&text))
            } else {
                Some(Lyrics::Unsynced(text))
            }
        } else {
            None
        }
    }

    /// Try all sources: embedded tags → .lrc file → online.
    pub async fn get_lyrics(path: &Path, artist: &str, title: &str) -> Option<Lyrics> {
        // 1. Embedded in tags
        if let Some(lyrics) = Self::from_tags(path) {
            return Some(lyrics);
        }

        // 2. .lrc sidecar file
        if let Some(lyrics) = Self::from_lrc_file(path) {
            return Some(lyrics);
        }

        // 3. Online (LRCLIB)
        Self::fetch_online(artist, title).await
    }
}

/// LRCLIB lookup URL; the query values are percent-encoded as UTF-8 bytes.
fn lrclib_url(artist: &str, title: &str) -> String {
    format!(
        "https://lrclib.net/api/get?artist_name={}&track_name={}",
        urlencoding::encode(artist),
        urlencoding::encode(title),
    )
}

/// Find the index of the current lyric line based on playback position.
///
/// Returns the index of the last line whose timestamp is <= current position,
/// or `None` if no line has started yet.
#[must_use]
pub fn find_current_line_index(lines: &[LyricLine], position: Duration) -> Option<usize> {
    let pos_ms = position.as_millis() as u64;
    // Find the last line whose timestamp is <= pos_ms.
    let mut current = None;
    for (i, line) in lines.iter().enumerate() {
        if line.timestamp_ms <= pos_ms {
            current = Some(i);
        } else {
            break;
        }
    }
    current
}

#[cfg(test)]
mod tests {
    #[test]
    fn lrclib_url_percent_encodes_utf8_bytes() {
        assert_eq!(
            super::lrclib_url("Beyoncé", "中 a&b"),
            "https://lrclib.net/api/get?artist_name=Beyonc%C3%A9&track_name=%E4%B8%AD%20a%26b"
        );
    }

    #[test]
    fn parse_lrc_skips_timestamps_whose_minutes_overflow() {
        let huge =
            "[99999999999999999999:00.00]gone\n[18446744073709551615:00.00]gone\n[00:01.00]kept";
        let Lyrics::Synced(lines) = parse_lrc(huge) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "kept");
    }

    use super::*;

    fn line(timestamp_ms: u64) -> LyricLine {
        LyricLine {
            timestamp_ms,
            text: String::new(),
            translations: Vec::new(),
        }
    }

    #[test]
    fn current_line_is_none_before_first_timestamp() {
        let lines = [line(1_000), line(2_000)];
        assert_eq!(
            find_current_line_index(&lines, Duration::from_millis(999)),
            None
        );
        assert_eq!(find_current_line_index(&[], Duration::from_secs(5)), None);
    }

    #[test]
    fn current_line_is_last_started_line() {
        let lines = [line(1_000), line(2_000), line(3_000)];
        assert_eq!(
            find_current_line_index(&lines, Duration::from_millis(1_000)),
            Some(0)
        );
        assert_eq!(
            find_current_line_index(&lines, Duration::from_millis(2_500)),
            Some(1)
        );
        assert_eq!(
            find_current_line_index(&lines, Duration::from_secs(60)),
            Some(2)
        );
    }

    #[test]
    fn parse_basic_lrc() {
        let input = "[00:12.34]Hello world\n[00:15.67]Second line\n";
        let lyrics = parse_lrc(input);
        match lyrics {
            Lyrics::Synced(lines) => {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0].timestamp_ms, 12_340);
                assert_eq!(lines[0].text, "Hello world");
                assert_eq!(lines[1].timestamp_ms, 15_670);
                assert_eq!(lines[1].text, "Second line");
            }
            Lyrics::Unsynced(_) => panic!("Expected Synced lyrics"),
        }
    }

    #[test]
    fn parse_multiple_timestamps_per_line() {
        let input = "[01:00.00][02:00.00]Chorus\n";
        let lyrics = parse_lrc(input);
        match lyrics {
            Lyrics::Synced(lines) => {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0].timestamp_ms, 60_000);
                assert_eq!(lines[0].text, "Chorus");
                assert_eq!(lines[1].timestamp_ms, 120_000);
                assert_eq!(lines[1].text, "Chorus");
            }
            Lyrics::Unsynced(_) => panic!("Expected Synced lyrics"),
        }
    }

    #[test]
    fn parse_millisecond_format() {
        let input = "[00:05.123]Three digit frac\n";
        let lyrics = parse_lrc(input);
        match lyrics {
            Lyrics::Synced(lines) => {
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].timestamp_ms, 5_123);
            }
            Lyrics::Unsynced(_) => panic!("Expected Synced lyrics"),
        }
    }

    #[test]
    fn fallback_to_unsynced() {
        let input = "Just some plain text\nNo timestamps here\n";
        let lyrics = parse_lrc(input);
        match lyrics {
            Lyrics::Unsynced(text) => assert_eq!(text, input),
            Lyrics::Synced(_) => panic!("Expected Unsynced lyrics"),
        }
    }

    #[test]
    fn sorted_output() {
        let input = "[01:00.00]Later\n[00:30.00]Earlier\n";
        let lyrics = parse_lrc(input);
        match lyrics {
            Lyrics::Synced(lines) => {
                assert_eq!(lines[0].timestamp_ms, 30_000);
                assert_eq!(lines[0].text, "Earlier");
                assert_eq!(lines[1].timestamp_ms, 60_000);
                assert_eq!(lines[1].text, "Later");
            }
            Lyrics::Unsynced(_) => panic!("Expected Synced lyrics"),
        }
    }

    fn synced(text: &str) -> Vec<LyricLine> {
        match parse_lrc(text) {
            Lyrics::Synced(lines) => lines,
            Lyrics::Unsynced(_) => panic!("expected synced lyrics"),
        }
    }

    #[test]
    fn untimed_lines_become_translations() {
        let lines = synced(
            "[ar:Artist]\nstray header line\n[00:12.50] Original\nTranslated\n\
             [00:16.80] Second\nSecond translated\n",
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Original");
        assert_eq!(lines[0].translations, ["Translated"]);
        assert_eq!(lines[1].text, "Second");
        assert_eq!(lines[1].translations, ["Second translated"]);
    }

    #[test]
    fn translation_attaches_to_every_timestamp() {
        let lines = synced("[00:01.00][00:05.00]Chorus\nRefrain\n[00:09.00]Next\n");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].translations, ["Refrain"]);
        assert_eq!(lines[1].translations, ["Refrain"]);
        assert!(lines[2].translations.is_empty());
    }

    #[test]
    fn metadata_and_blank_lines_end_translation() {
        let lines = synced("[00:01.00]One\n[ti:Title]\nstray\n[00:02.00]Two\n\nstray\n");
        assert!(lines[0].translations.is_empty());
        assert!(lines[1].translations.is_empty());
    }
}
