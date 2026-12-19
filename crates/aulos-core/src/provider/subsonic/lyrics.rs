// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Choosing what to show from a server's structured lyrics (`getLyricsBySongId`).

use crate::library::{LyricLine, Lyrics};
use opensubsonic::data::{LyricsList, StructuredLyrics};

/// Whether `entry` is the song's own text, not a translation or a
/// pronunciation guide.
fn is_main(entry: &StructuredLyrics) -> bool {
    entry
        .kind
        .as_deref()
        .is_none_or(|kind| kind.eq_ignore_ascii_case("main"))
}

/// The timed lines of `entry`, offset applied; `None` when it carries no
/// timing or only some lines have it (a partial timeline cannot be followed).
fn timed_lines(entry: &StructuredLyrics) -> Option<Vec<(u64, &str)>> {
    if !entry.synced || entry.line.is_empty() {
        return None;
    }
    let offset = entry.offset.unwrap_or(0.0);
    entry
        .line
        .iter()
        .map(|line| {
            let at = (line.start? + offset).max(0.0);
            Some((at as u64, line.value.as_str()))
        })
        .collect()
}

/// The best lyrics of `list`: the first synced main entry, else the first
/// plain main entry. A synced translation with a line for every line of the
/// chosen entry is shown under it.
pub(super) fn choose(list: &LyricsList) -> Option<Lyrics> {
    let entries = &list.structured_lyrics;
    for entry in entries.iter().filter(|e| is_main(e)) {
        let Some(lines) = timed_lines(entry) else {
            continue;
        };
        let translations: Vec<Vec<(u64, &str)>> = entries
            .iter()
            .filter(|e| {
                e.kind
                    .as_deref()
                    .is_some_and(|k| k.eq_ignore_ascii_case("translation"))
            })
            .filter_map(timed_lines)
            .filter(|t| t.len() == lines.len())
            .collect();
        return Some(Lyrics::Synced(
            lines
                .iter()
                .enumerate()
                .map(|(i, &(timestamp_ms, text))| LyricLine {
                    timestamp_ms,
                    text: text.to_owned(),
                    translations: translations
                        .iter()
                        .map(|t| t[i].1.to_owned())
                        .filter(|t| !t.trim().is_empty())
                        .collect(),
                })
                .collect(),
        ));
    }
    entries.iter().filter(|e| is_main(e)).find_map(|entry| {
        let text = entry
            .line
            .iter()
            .map(|l| l.value.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        (!text.trim().is_empty()).then_some(Lyrics::Unsynced(text))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(json: &str) -> LyricsList {
        serde_json::from_str(&format!(r#"{{"structuredLyrics":{json}}}"#)).expect("valid lyrics")
    }

    #[test]
    fn a_synced_entry_wins_over_an_earlier_plain_one() {
        let l = list(
            r#"[{"lang":"en","synced":false,"line":[{"value":"plain"}]},
                {"lang":"en","synced":true,"offset":500,"line":[{"start":1000,"value":"a"},{"start":2000,"value":"b"}]}]"#,
        );
        let Some(Lyrics::Synced(lines)) = choose(&l) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(
            lines
                .iter()
                .map(|l| (l.timestamp_ms, l.text.as_str()))
                .collect::<Vec<_>>(),
            [(1500, "a"), (2500, "b")]
        );
    }

    #[test]
    fn a_translation_is_never_the_lyrics_but_rides_along_when_it_lines_up() {
        let l = list(
            r#"[{"lang":"it","synced":true,"kind":"translation","line":[{"start":0,"value":"ciao"},{"start":1000,"value":"mondo"}]},
                {"lang":"en","synced":true,"kind":"main","line":[{"start":0,"value":"hello"},{"start":1000,"value":"world"}]}]"#,
        );
        let Some(Lyrics::Synced(lines)) = choose(&l) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(lines[0].text, "hello");
        assert_eq!(lines[1].translations, ["mondo"]);

        let only_translation = list(
            r#"[{"lang":"it","synced":false,"kind":"translation","line":[{"value":"ciao"}]}]"#,
        );
        assert!(choose(&only_translation).is_none());
    }

    #[test]
    fn a_partly_timed_entry_falls_back_to_plain_text() {
        let l =
            list(r#"[{"lang":"en","synced":true,"line":[{"start":0,"value":"a"},{"value":"b"}]}]"#);
        let Some(Lyrics::Unsynced(text)) = choose(&l) else {
            panic!("expected plain lyrics");
        };
        assert_eq!(text, "a\nb");
    }

    #[test]
    fn empty_lyrics_are_none() {
        assert!(
            choose(&list(
                r#"[{"lang":"en","synced":false,"line":[{"value":" "}]}]"#
            ))
            .is_none()
        );
        assert!(choose(&list("[]")).is_none());
    }
}
