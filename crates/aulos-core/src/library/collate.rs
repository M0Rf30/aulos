// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The one ordering of names every library list uses (tracks, albums,
//! artists, genres, the folder tree): case-insensitive, diacritics folded,
//! punctuation ignored and a leading "The " dropped, so `Édith Piaf` sorts
//! beside `Eagles`, `the beatles` beside `Beck`, and `abba` beside `ABBA`.
//!
//! SQL `ORDER BY` of the database is only used to make equal keys adjacent
//! (it is binary); lists meant to be read are ordered by [`sort_key`].

use crate::online::scrobble::import::normalize_text;
use std::cmp::Ordering;

/// The key names are ordered by.
#[must_use]
pub fn sort_key(name: &str) -> String {
    let key = normalize_text(name);
    let key = key
        .strip_prefix("the ")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&key);
    if key.is_empty() {
        // A name of nothing but punctuation ("!!!") keeps a stable place.
        return name.to_lowercase();
    }
    key.to_owned()
}

/// Orders two names by [`sort_key`], then by the names themselves so names
/// that only differ in case have a fixed order.
#[must_use]
pub fn compare(a: &str, b: &str) -> Ordering {
    sort_key(a).cmp(&sort_key(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sort_regardless_of_case_accents_and_leading_article() {
        let mut names = [
            "beta",
            "Édith Piaf",
            "Eagles",
            "The Beatles",
            "ABBA",
            "Alpha",
            "abba",
        ];
        names.sort_by(|a, b| compare(a, b));
        assert_eq!(
            names,
            [
                "ABBA",
                "abba",
                "Alpha",
                "The Beatles",
                "beta",
                "Eagles",
                "Édith Piaf"
            ]
        );
    }

    #[test]
    fn punctuation_only_names_keep_a_key() {
        assert_eq!(sort_key("!!!"), "!!!");
        assert_eq!(sort_key("The"), "the");
    }
}
