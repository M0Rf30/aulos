// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Lyrics: the LRC parser, the local sources (embedded tags, `.lrc` next to
//! the file) and the LRCLIB lookup, with a disk cache that also remembers
//! which tracks have no lyrics.

use super::tags;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{LyricLine, Lyrics, Track};

/// A timestamp tag: `[mm:ss]`, `[mm:ss.x]`, `[mm:ss.xx]`, `[mm:ss.xxx]`, with
/// `:` also accepted before the fraction.
static LRC_TIMESTAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d+):(\d{1,2})(?:[.:](\d{1,3}))?\]").unwrap());

/// Word-level timing of "enhanced" LRC (`<00:12.34>`), which a line player
/// has no use for.
static LRC_WORD_TIMESTAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<\d+:\d{1,2}(?:[.:]\d{1,3})?>").unwrap());

/// Regex matching an LRC metadata tag line such as `[ar:Artist]` or `[offset:+100]`.
static LRC_METADATA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[A-Za-z#]+:[^\]]*\]$").unwrap());

/// `[offset:+250]`: milliseconds by which every timestamp is to be shifted.
static LRC_OFFSET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\[offset:\s*([+-]?\d+)\s*\]$").unwrap());

/// Milliseconds of a timestamp tag's captures (minutes, seconds, fraction).
/// The fraction's width tells its unit: tenths, hundredths or thousandths.
fn timestamp_ms(cap: &regex::Captures<'_>) -> Option<u64> {
    let minutes: u64 = cap[1].parse().ok()?;
    let seconds: u64 = cap[2].parse().ok()?;
    let frac_ms = match cap.get(3) {
        None => 0,
        Some(f) => {
            let value: u64 = f.as_str().parse().ok()?;
            value * 10u64.pow(3 - f.as_str().len() as u32)
        }
    };
    // Minutes come from untrusted text and may be any width.
    minutes
        .checked_mul(60_000)?
        .checked_add(seconds * 1_000 + frac_ms)
}

/// Parse LRC-formatted text into a [`Lyrics`] value.
///
/// Recognised timestamp formats (minutes may be one or more digits):
///   - `[mm:ss]`
///   - `[mm:ss.x]`, `[mm:ss.xx]` (tenths, centiseconds), `[mm:ss.xxx]`
///   - `[mm:ss:xx]`, the colon variant of the above
///
/// Multiple timestamps may precede the same text on one line, e.g.
/// `[01:23.45][02:34.56]shared text`. Word-level `<mm:ss.xx>` tags of
/// enhanced LRC are dropped, and an `[offset:ms]` tag shifts every line.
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
    let mut offset_ms: Option<i64> = None;

    for raw_line in text.lines() {
        let raw_line = raw_line.trim();
        if raw_line.is_empty() {
            attach_from = None;
            continue;
        }

        // Collect all timestamps on this line.
        let timestamps: Vec<u64> = LRC_TIMESTAMP_RE
            .captures_iter(raw_line)
            .filter_map(|cap| timestamp_ms(&cap))
            .collect();

        if timestamps.is_empty() {
            if let Some(cap) = LRC_OFFSET_RE.captures(raw_line) {
                offset_ms = offset_ms.or_else(|| cap[1].parse().ok());
                attach_from = None;
            } else if LRC_METADATA_RE.is_match(raw_line) {
                attach_from = None;
            } else if let Some(from) = attach_from {
                for line in &mut lines[from..] {
                    line.translations.push(raw_line.to_string());
                }
            }
            continue;
        }

        // Strip all timestamps from the line to get the text portion.
        let stripped = LRC_TIMESTAMP_RE.replace_all(raw_line, "");
        let lyric_text = LRC_WORD_TIMESTAMP_RE
            .replace_all(&stripped, "")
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
        return Lyrics::Unsynced(text.to_string());
    }
    if let Some(offset) = offset_ms {
        // A positive offset makes the lyrics appear sooner.
        for line in &mut lines {
            line.timestamp_ms = line
                .timestamp_ms
                .saturating_add_signed(offset.saturating_neg());
        }
    }
    lines.sort_by_key(|l| l.timestamp_ms);
    Lyrics::Synced(lines)
}

/// Returns `true` if the text looks like it contains LRC timestamps.
fn looks_like_lrc(text: &str) -> bool {
    LRC_TIMESTAMP_RE.is_match(text)
}

/// Lyrics text as the right kind of [`Lyrics`]: timed when it carries LRC
/// timestamps.
fn from_text(text: &str) -> Option<Lyrics> {
    if text.trim().is_empty() {
        None
    } else if looks_like_lrc(text) {
        Some(parse_lrc(text))
    } else {
        Some(Lyrics::Unsynced(text.to_string()))
    }
}

/// Largest `.lrc` file read: real ones are a few kilobytes.
const MAX_LRC_BYTES: u64 = 1024 * 1024;

/// What a lyrics lookup is told about the track. LRCLIB matches on all of it,
/// so album and length keep a cover or live version from getting the
/// original's lyrics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LyricsQuery {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub duration: Option<Duration>,
}

impl LyricsQuery {
    #[must_use]
    pub fn from_track(track: &Track) -> Self {
        Self {
            artist: track.artist.clone(),
            title: track.title.clone(),
            album: track.album.clone(),
            duration: (!track.duration.is_zero()).then_some(track.duration),
        }
    }
}

/// What LRCLIB has for a track.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Found {
    synced: Option<String>,
    plain: Option<String>,
}

impl Found {
    /// The lyrics of one LRCLIB record; `None` when it holds none (an
    /// instrumental, or a record without text).
    fn from_record(record: &Value) -> Option<Self> {
        if record.get("instrumental").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let text = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        };
        let found = Self {
            synced: text("syncedLyrics"),
            plain: text("plainLyrics"),
        };
        (found.synced.is_some() || found.plain.is_some()).then_some(found)
    }

    /// Synced lyrics when LRCLIB has them, the plain text otherwise.
    fn into_lyrics(self) -> Option<Lyrics> {
        if let Some(synced) = &self.synced
            && let lyrics @ Lyrics::Synced(_) = parse_lrc(synced)
        {
            return Some(lyrics);
        }
        self.plain.or(self.synced).map(Lyrics::Unsynced)
    }
}

/// How far a record's length may be from the track's to count as the same
/// recording.
const DURATION_TOLERANCE_SECS: f64 = 3.0;

/// The best record of an LRCLIB search: when the track's length is known,
/// only recordings of about that length qualify; synced beats plain, then the
/// closest length wins.
fn pick_search_result(records: &[Value], duration: Option<Duration>) -> Option<Found> {
    let mut best: Option<(bool, f64, Found)> = None;
    for record in records {
        let Some(found) = Found::from_record(record) else {
            continue;
        };
        let length = record.get("duration").and_then(Value::as_f64);
        let gap = match (duration, length) {
            (Some(want), Some(have)) => {
                let gap = (want.as_secs_f64() - have).abs();
                if gap > DURATION_TOLERANCE_SECS {
                    continue;
                }
                gap
            }
            // Cannot compare: acceptable, but after any that could.
            _ => DURATION_TOLERANCE_SECS + 1.0,
        };
        let synced = found.synced.is_some();
        let better = best
            .as_ref()
            .is_none_or(|(s, g, _)| (synced, -gap) > (*s, -*g));
        if better {
            best = Some((synced, gap, found));
        }
    }
    best.map(|(_, _, found)| found)
}

/// One lookup result on disk. An entry without lyrics records that LRCLIB
/// has none, so the same track is not asked about again at every play.
#[derive(Debug, Serialize, Deserialize)]
struct CacheEntry {
    /// When it was fetched, Unix seconds.
    fetched: i64,
    #[serde(flatten)]
    found: Found,
}

impl CacheEntry {
    /// "None yet" may change within days (LRCLIB is community-filled), plain
    /// text may gain timing; synced lyrics are final.
    fn is_fresh(&self, now: i64) -> bool {
        const DAY: i64 = 24 * 3600;
        let ttl = if self.found.synced.is_some() {
            return true;
        } else if self.found.plain.is_some() {
            30 * DAY
        } else {
            7 * DAY
        };
        now - self.fetched < ttl
    }
}

/// The cache file of `query` in `dir`: its fields, lower-cased, hashed.
fn cache_file(dir: &Path, query: &LyricsQuery) -> PathBuf {
    let key = format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}",
        query.artist.trim().to_lowercase(),
        query.title.trim().to_lowercase(),
        query.album.trim().to_lowercase(),
        query.duration.map_or(0, |d| d.as_secs()),
    );
    dir.join(format!("{:x}.json", md5::compute(key)))
}

fn read_cache(dir: &Path, query: &LyricsQuery) -> Option<CacheEntry> {
    let bytes = std::fs::read(cache_file(dir, query)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_cache(dir: &Path, query: &LyricsQuery, found: Option<Found>) {
    let entry = CacheEntry {
        fetched: crate::unix_now(),
        found: found.unwrap_or_default(),
    };
    let Ok(data) = serde_json::to_vec(&entry) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|()| tagcore::fsutil::atomic_write(&cache_file(dir, query), &data, false))
    {
        tracing::debug!("Lyrics cache not written: {e}");
    }
}

const LRCLIB: &str = "https://lrclib.net";

/// `/api/get`: the exact record for artist, title, album and length.
fn lrclib_get_url(base: &str, query: &LyricsQuery, duration: Duration) -> String {
    format!(
        "{base}/api/get?artist_name={}&track_name={}&album_name={}&duration={}",
        urlencoding::encode(&query.artist),
        urlencoding::encode(&query.title),
        urlencoding::encode(&query.album),
        duration.as_secs(),
    )
}

/// `/api/search`: every record for artist and title.
fn lrclib_search_url(base: &str, query: &LyricsQuery) -> String {
    format!(
        "{base}/api/search?artist_name={}&track_name={}",
        urlencoding::encode(&query.artist),
        urlencoding::encode(&query.title),
    )
}

/// The JSON of `url`; `Ok(None)` for a 404, `Err` when the answer says
/// nothing about whether LRCLIB has the lyrics (no network, server error).
async fn lrclib_json(url: &str) -> Result<Option<Value>, ()> {
    let response = crate::http::api().get(url).send().await.map_err(|_| ())?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(());
    }
    let bytes = crate::online::read_capped_response(response, crate::online::API_MAX_BYTES)
        .await
        .map_err(|_| ())?;
    serde_json::from_slice(&bytes).map(Some).map_err(|_| ())
}

/// Asks LRCLIB at `base`: the exact record first (when album and length are
/// known), then a search.
async fn lookup(base: &str, query: &LyricsQuery) -> Result<Option<Found>, ()> {
    if !query.album.trim().is_empty()
        && let Some(duration) = query.duration
        && let Some(record) = lrclib_json(&lrclib_get_url(base, query, duration)).await?
        && let Some(found) = Found::from_record(&record)
    {
        return Ok(Some(found));
    }
    let results = lrclib_json(&lrclib_search_url(base, query)).await?;
    Ok(results
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|records| pick_search_result(records, query.duration)))
}

/// [`LyricsProvider::fetch_online`] against `base`, caching in `cache`.
async fn fetch_cached(base: &str, cache: Option<&Path>, query: &LyricsQuery) -> Option<Lyrics> {
    if let Some(dir) = cache
        && let Some(entry) = read_cache(dir, query)
        && entry.is_fresh(crate::unix_now())
    {
        return entry.found.into_lyrics();
    }
    let found = lookup(base, query).await.ok()?;
    if let Some(dir) = cache {
        write_cache(dir, query, found.clone());
    }
    found.and_then(Found::into_lyrics)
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
        from_text(&probed.tags.lyrics?)
    }

    /// Look for a `.lrc` file next to the audio file (`.lrc` or `.LRC`).
    ///
    /// The file is decoded as UTF-8 or, failing that, Latin-1 (which is what
    /// older `.lrc` files are) and parsed with [`parse_lrc`]; if no
    /// timestamps are found the text is returned as [`Lyrics::Unsynced`].
    pub fn from_lrc_file(audio_path: &Path) -> Option<Lyrics> {
        ["lrc", "LRC"].iter().find_map(|ext| {
            let path = audio_path.with_extension(ext);
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_LRC_BYTES {
                return None;
            }
            let bytes = std::fs::read(&path).ok()?;
            from_text(&super::m3u::decode_text(&bytes))
        })
    }

    /// The lyrics stored with a local file: its tags, then a `.lrc` next to it.
    pub fn from_local(path: &Path) -> Option<Lyrics> {
        Self::from_tags(path).or_else(|| Self::from_lrc_file(path))
    }

    /// Fetch lyrics from the LRCLIB API (free, no key required): the record
    /// matching artist, title, album and length, else the best search hit.
    ///
    /// Returns [`Lyrics::Synced`] when LRCLIB has synced lyrics, otherwise
    /// [`Lyrics::Unsynced`] from the plain text. Answers, including "none",
    /// are cached on disk; a failed request is not.
    pub async fn fetch_online(query: &LyricsQuery) -> Option<Lyrics> {
        #[cfg(not(target_arch = "wasm32"))]
        let cache = Some(crate::paths::cache_dir().join("lyrics"));
        #[cfg(target_arch = "wasm32")]
        let cache: Option<PathBuf> = None;
        fetch_cached(LRCLIB, cache.as_deref(), query).await
    }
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
    fn lrclib_urls_percent_encode_utf8_bytes() {
        let query = LyricsQuery {
            artist: "Beyoncé".into(),
            title: "中 a&b".into(),
            album: "Lemonade".into(),
            duration: Some(Duration::from_millis(200_900)),
        };
        assert_eq!(
            lrclib_get_url("https://x", &query, Duration::from_millis(200_900)),
            "https://x/api/get?artist_name=Beyonc%C3%A9&track_name=%E4%B8%AD%20a%26b\
             &album_name=Lemonade&duration=200"
        );
        assert_eq!(
            lrclib_search_url("https://x", &query),
            "https://x/api/search?artist_name=Beyonc%C3%A9&track_name=%E4%B8%AD%20a%26b"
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

    /// A scratch directory, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "aulos-lyrics-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Timestamps in `parse_lrc` output, for compact table checks.
    fn stamps(text: &str) -> Vec<u64> {
        synced(text).iter().map(|l| l.timestamp_ms).collect()
    }

    #[test]
    fn timestamp_forms_in_the_wild() {
        for (tag, ms) in [
            ("[00:12.34]", 12_340),
            ("[00:12.345]", 12_345),
            ("[00:12.3]", 12_300),
            ("[00:12]", 12_000),
            ("[00:12:34]", 12_340),
            ("[1:02.50]", 62_500),
            ("[123:00.00]", 7_380_000),
            ("[00:75.00]", 75_000),
        ] {
            assert_eq!(stamps(&format!("{tag}line")), [ms], "{tag}");
        }
    }

    #[test]
    fn offset_tag_shifts_every_line_and_never_goes_negative() {
        // Positive: the lyrics appear sooner.
        assert_eq!(
            stamps("[offset:+500]\n[00:10.00]a\n[00:01.00]b"),
            [500, 9_500]
        );
        assert_eq!(stamps("[offset: -250]\n[00:10.00]a"), [10_250]);
        assert_eq!(stamps("[offset:5000]\n[00:01.00]a"), [0]);
        // Only the first tag counts.
        assert_eq!(stamps("[offset:1000]\n[offset:2000]\n[00:05.00]a"), [4_000]);
    }

    #[test]
    fn enhanced_word_timing_is_dropped_from_the_text() {
        let lines = synced("[00:12.00]<00:12.00>Hello <00:12.50>world\n");
        assert_eq!(lines[0].text, "Hello world");
    }

    #[test]
    fn sidecar_files_decode_as_utf8_or_latin1() {
        let dir = TempDir::new();
        let song = dir.path().join("song.flac");
        std::fs::write(
            dir.path().join("song.lrc"),
            b"\xEF\xBB\xBF[00:01.00]na\xC3\xAFve",
        )
        .expect("utf8");
        let Some(Lyrics::Synced(lines)) = LyricsProvider::from_lrc_file(&song) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(lines[0].text, "naïve");

        let other = dir.path().join("other.mp3");
        std::fs::write(dir.path().join("other.lrc"), b"[00:01.00]caf\xE9").expect("latin1");
        let Some(Lyrics::Synced(lines)) = LyricsProvider::from_lrc_file(&other) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(lines[0].text, "café");
    }

    fn record(synced: Option<&str>, plain: Option<&str>, duration: f64) -> Value {
        serde_json::json!({"syncedLyrics": synced, "plainLyrics": plain, "duration": duration})
    }

    #[test]
    fn search_prefers_synced_then_the_closest_length() {
        let records = [
            record(None, Some("plain"), 200.0),
            record(Some("[00:01.00]far"), None, 203.0),
            record(Some("[00:01.00]near"), None, 200.5),
            record(Some("[00:01.00]other recording"), None, 290.0),
        ];
        let found = pick_search_result(&records, Some(Duration::from_secs(200))).expect("hit");
        assert_eq!(found.synced.as_deref(), Some("[00:01.00]near"));
    }

    #[test]
    fn search_refuses_recordings_of_another_length() {
        let records = [record(Some("[00:01.00]live"), None, 400.0)];
        assert!(pick_search_result(&records, Some(Duration::from_secs(200))).is_none());
        // Without a length to compare, any hit will do.
        assert!(pick_search_result(&records, None).is_some());
    }

    #[test]
    fn instrumentals_and_empty_records_have_no_lyrics() {
        let instrumental = serde_json::json!({"instrumental": true, "plainLyrics": "x"});
        let empty = record(Some("  "), Some(""), 100.0);
        assert!(Found::from_record(&instrumental).is_none());
        assert!(Found::from_record(&empty).is_none());
    }

    #[test]
    fn cache_entries_age_by_what_they_hold() {
        let day = 24 * 3600;
        let entry = |synced: Option<&str>, plain: Option<&str>| CacheEntry {
            fetched: 0,
            found: Found {
                synced: synced.map(str::to_owned),
                plain: plain.map(str::to_owned),
            },
        };
        assert!(entry(Some("[00:01.00]a"), None).is_fresh(1000 * day));
        assert!(entry(None, Some("a")).is_fresh(29 * day));
        assert!(!entry(None, Some("a")).is_fresh(31 * day));
        assert!(entry(None, None).is_fresh(6 * day));
        assert!(!entry(None, None).is_fresh(8 * day));
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod lrclib_server {
        use super::*;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        /// Answers `/api/get` with 404 and `/api/search` with `search`;
        /// counts the requests.
        async fn serve(search: &'static str) -> (String, Arc<AtomicUsize>) {
            let hits = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&hits);
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr");
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        return;
                    };
                    counter.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let (status, body) = if head.contains("/api/search") {
                        ("200 OK", search)
                    } else {
                        ("404 Not Found", "{}")
                    };
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                }
            });
            (format!("http://{addr}"), hits)
        }

        fn query() -> LyricsQuery {
            LyricsQuery {
                artist: "A".into(),
                title: "T".into(),
                album: "Alb".into(),
                duration: Some(Duration::from_secs(200)),
            }
        }

        #[tokio::test]
        async fn search_answers_when_the_exact_record_is_missing_and_is_cached() {
            let (base, hits) =
                serve(r#"[{"syncedLyrics":"[00:01.00]hi","plainLyrics":"hi","duration":200.2}]"#)
                    .await;
            let dir = TempDir::new();
            let first = fetch_cached(&base, Some(dir.path()), &query()).await;
            assert!(matches!(first, Some(Lyrics::Synced(_))), "{first:?}");
            let requests = hits.load(Ordering::SeqCst);
            assert_eq!(requests, 2, "get, then search");
            // The second lookup is answered from disk.
            let second = fetch_cached(&base, Some(dir.path()), &query()).await;
            assert!(matches!(second, Some(Lyrics::Synced(_))));
            assert_eq!(hits.load(Ordering::SeqCst), requests);
        }

        #[tokio::test]
        async fn a_track_without_lyrics_is_not_asked_about_again() {
            let (base, hits) = serve("[]").await;
            let dir = TempDir::new();
            assert!(
                fetch_cached(&base, Some(dir.path()), &query())
                    .await
                    .is_none()
            );
            let requests = hits.load(Ordering::SeqCst);
            assert!(
                fetch_cached(&base, Some(dir.path()), &query())
                    .await
                    .is_none()
            );
            assert_eq!(hits.load(Ordering::SeqCst), requests);
        }

        #[tokio::test]
        async fn a_failed_request_is_not_remembered() {
            let dir = TempDir::new();
            // Nothing listens on the port.
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let base = format!("http://{}", listener.local_addr().expect("addr"));
            drop(listener);
            assert!(
                fetch_cached(&base, Some(dir.path()), &query())
                    .await
                    .is_none()
            );
            assert!(read_cache(dir.path(), &query()).is_none());
        }
    }
}
