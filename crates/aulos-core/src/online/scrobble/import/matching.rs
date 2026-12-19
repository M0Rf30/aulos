// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Normalising titles, albums and artists, and matching listens against the library.

#[allow(clippy::wildcard_imports)]
use super::*;

// ---------------------------------------------------------------------
// Normalisation and matching
// ---------------------------------------------------------------------

/// Append the ASCII fold of `c` (diacritics and a few ligatures removed).
pub(super) fn fold_char(c: char, out: &mut String) {
    match c {
        // Combining marks (decomposed input).
        '\u{300}'..='\u{36f}' => {}
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => out.push('c'),
        'ď' | 'đ' | 'ð' => out.push('d'),
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => out.push('e'),
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => out.push('g'),
        'ĥ' | 'ħ' => out.push('h'),
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => out.push('i'),
        'ĵ' => out.push('j'),
        'ķ' => out.push('k'),
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => out.push('l'),
        'ñ' | 'ń' | 'ņ' | 'ň' => out.push('n'),
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => out.push('o'),
        'ŕ' | 'ŗ' | 'ř' => out.push('r'),
        'ś' | 'ŝ' | 'ş' | 'š' => out.push('s'),
        'ţ' | 'ť' | 'ŧ' => out.push('t'),
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => out.push('u'),
        'ŵ' => out.push('w'),
        'ý' | 'ÿ' | 'ŷ' => out.push('y'),
        'ź' | 'ż' | 'ž' => out.push('z'),
        'ß' => out.push_str("ss"),
        'æ' => out.push_str("ae"),
        'œ' => out.push_str("oe"),
        'þ' => out.push_str("th"),
        _ => out.push(c),
    }
}

/// Lower-case, fold diacritics, turn `&` into `and`, drop punctuation and
/// collapse whitespace: `"Beyoncé — Halo!"` → `"beyonce halo"`.
pub fn normalize_text(s: &str) -> String {
    let mut folded = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '&' {
            folded.push_str(" and ");
            continue;
        }
        for lc in c.to_lowercase() {
            fold_char(lc, &mut folded);
        }
    }
    let mut out = String::with_capacity(folded.len());
    let mut pending_space = false;
    for c in folded.chars() {
        if c.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        } else if c == '\'' || c == '\u{2019}' {
            // "don't" → "dont" rather than "don t".
        } else {
            pending_space = true;
        }
    }
    out
}

pub(super) static BRACKET_ANNOTATION: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"\s*[\(\[]\s*(?:(?:feat|ft|featuring|with)\b\.?[^\)\]]*|[^\)\]]*remaster[^\)\]]*)[\)\]]",
    )
    .expect("valid regex")
});
pub(super) static TAIL_FEAT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\s+(?:feat|ft|featuring)\b\.?(?:\s.*)?$").expect("valid regex")
});
pub(super) static TAIL_REMASTER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\s+[-–—]\s+[^-–—]*remaster[^-–—]*$").expect("valid regex")
});
pub(super) static ANY_BRACKET: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").expect("valid regex"));

/// Remove `(feat. X)`, `[ft. X]`, ` featuring X` and remaster markers.
pub(super) fn strip_annotations(s: &str) -> String {
    let lower = s.to_lowercase();
    let a = BRACKET_ANNOTATION.replace_all(&lower, "");
    let b = TAIL_REMASTER.replace(&a, "");
    let c = TAIL_FEAT.replace(&b, "");
    c.into_owned()
}

/// Identity key of a track title.
pub fn title_key(title: &str) -> String {
    let stripped = strip_annotations(title);
    let key = normalize_text(&stripped);
    if key.is_empty() {
        normalize_text(title)
    } else {
        key
    }
}

/// Identity key of an album name (all bracketed suffixes ignored, so
/// "Album (Deluxe Edition)" equals "Album").
pub fn album_key(album: &str) -> String {
    let stripped = ANY_BRACKET.replace_all(album, "");
    let key = normalize_text(&stripped);
    if key.is_empty() {
        normalize_text(album)
    } else {
        key
    }
}

/// Normalised artist name without a leading article.
pub(super) fn artist_key(name: &str) -> String {
    let key = normalize_text(name);
    match key.strip_prefix("the ") {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => key,
    }
}

/// Candidate identity keys of an artist credit, most specific first: the
/// whole credit (featured artists removed), then its first credited artist
/// (`"A & B"`, `"A, B"`, `"A; B"`, `"A x B"` → `"A"`).
pub fn artist_keys(credit: &str) -> Vec<String> {
    let stripped = strip_annotations(credit);
    let mut keys = Vec::new();
    let full = artist_key(&stripped);
    if !full.is_empty() {
        keys.push(full);
    }
    let first = stripped
        .split([';', ',', '/'])
        .next()
        .unwrap_or(&stripped)
        .split(" & ")
        .next()
        .unwrap_or("")
        .split(" and ")
        .next()
        .unwrap_or("")
        .split(" x ")
        .next()
        .unwrap_or("");
    let first = artist_key(first);
    if !first.is_empty() && !keys.contains(&first) {
        keys.push(first);
    }
    if keys.is_empty() {
        let raw = artist_key(credit);
        if !raw.is_empty() {
            keys.push(raw);
        }
    }
    keys
}

pub(super) struct IndexEntry {
    id: i64,
    album: String,
    duration_secs: u32,
}

/// A library track a listen was matched to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Matched {
    pub track_id: i64,
    pub duration_secs: u32,
}

/// Lookup of library tracks by normalised artist + title.
pub struct TrackIndex {
    entries: Vec<IndexEntry>,
    by_key: HashMap<(String, String), Vec<usize>>,
}

impl TrackIndex {
    pub fn new(tracks: &[ImportTrack]) -> Self {
        let mut entries = Vec::with_capacity(tracks.len());
        let mut by_key: HashMap<(String, String), Vec<usize>> = HashMap::new();
        for t in tracks {
            let title = title_key(&t.title);
            if title.is_empty() {
                continue;
            }
            let idx = entries.len();
            entries.push(IndexEntry {
                id: t.id,
                album: album_key(&t.album),
                duration_secs: t.duration_secs,
            });
            let mut seen: Vec<String> = Vec::new();
            for credit in [&t.artist, &t.album_artist] {
                for key in artist_keys(credit) {
                    if !seen.contains(&key) {
                        by_key
                            .entry((key.clone(), title.clone()))
                            .or_default()
                            .push(idx);
                        seen.push(key);
                    }
                }
            }
        }
        Self { entries, by_key }
    }

    /// The library track for a listen, preferring the one on the same album
    /// when several share artist and title.
    pub fn find(&self, artist: &str, title: &str, album: &str) -> Option<Matched> {
        let title = title_key(title);
        if title.is_empty() {
            return None;
        }
        let album = album_key(album);
        for artist in artist_keys(artist) {
            let Some(candidates) = self.by_key.get(&(artist, title.clone())) else {
                continue;
            };
            let same_album = (!album.is_empty())
                .then(|| {
                    candidates
                        .iter()
                        .copied()
                        .find(|&i| self.entries[i].album == album)
                })
                .flatten();
            let pick = same_album.or_else(|| candidates.first().copied())?;
            let e = &self.entries[pick];
            return Some(Matched {
                track_id: e.id,
                duration_secs: e.duration_secs,
            });
        }
        None
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Window within which an existing play of the same track counts as the
/// same listen (see `LibraryDb::import_plays`): the track's length,
/// clamped to 2–15 minutes.
pub fn dedupe_window_secs(duration_secs: u32) -> i64 {
    i64::from(duration_secs).clamp(120, 900)
}
