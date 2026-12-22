// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Where headphone correction profiles come from: the OPRA database
//! ([`opra`]) and `ParametricEQ.txt` files ([`import`]).

mod apo;
pub mod opra;

use crate::player::parametric::HeadphoneProfile;

/// Largest profile file worth reading; real ones are around 1 KB.
pub const IMPORT_LIMIT: u64 = 256 * 1024;

/// Shortest search text (in characters, after trimming) that triggers a
/// search.
const MIN_SEARCH_LEN: usize = 2;

/// Case-insensitive search over the names, authors and details of
/// `profiles`: every word of `query` must appear somewhere in them, so
/// "hd 650 oratory" narrows a model down to one author.
///
/// Returns `None` while the query is too short, else the indices of the
/// first `limit` matches.
#[must_use]
pub fn search(profiles: &[HeadphoneProfile], query: &str, limit: usize) -> Option<Vec<usize>> {
    let query = query.trim().to_lowercase();
    if query.chars().count() < MIN_SEARCH_LEN {
        return None;
    }
    let words: Vec<&str> = query.split_whitespace().collect();
    Some(
        profiles
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let text = format!("{} {} {}", p.name, p.author, p.details).to_lowercase();
                words.iter().all(|word| text.contains(word))
            })
            .map(|(i, _)| i)
            .take(limit)
            .collect(),
    )
}

/// Reads the profile in `text`, the contents of a file called `file_name`
/// in the Equalizer APO format: AutoEq's `ParametricEQ.txt`, squig.link's
/// equalizer export, Room EQ Wizard's filter settings.
///
/// # Errors
/// Why the file is not a usable profile.
pub fn import(file_name: &str, text: &str) -> Result<HeadphoneProfile, String> {
    let (preamp_db, filters) = apo::parse(text)?;
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    // AutoEq names its files "<headphones> ParametricEQ.txt".
    let name = stem.strip_suffix("ParametricEQ").unwrap_or(stem).trim();
    Ok(HeadphoneProfile {
        name: if name.is_empty() { stem } else { name }.to_owned(),
        author: String::new(),
        details: String::new(),
        preamp_db,
        filters,
    })
}

/// [`import`] for a file on disk.
///
/// # Errors
/// Why the file could not be read or is not a usable profile.
#[cfg(not(target_arch = "wasm32"))]
pub fn import_file(path: &std::path::Path) -> Result<HeadphoneProfile, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > IMPORT_LIMIT {
        return Err(format!("{size} bytes is too large for an equalizer file"));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    import(&name, &String::from_utf8_lossy(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, author: &str, details: &str) -> HeadphoneProfile {
        HeadphoneProfile {
            name: name.into(),
            author: author.into(),
            details: details.into(),
            preamp_db: 0.0,
            filters: Vec::new(),
        }
    }

    #[test]
    fn every_word_of_a_search_must_match_name_author_or_details() {
        let profiles = [
            profile("Sennheiser HD 600", "oratory1990", "Harman Target"),
            profile("Sennheiser HD 650", "AutoEQ", "Measured by crinacle"),
            profile("Sennheiser HD 650", "oratory1990", "Harman Target"),
        ];
        let found = |query, limit| search(&profiles, query, limit);
        assert_eq!(found(" h ", 9), None);
        assert_eq!(found("hd 650", 9), Some(vec![1, 2]));
        assert_eq!(found("650 ORATORY", 9), Some(vec![2]));
        assert_eq!(found("sennheiser", 2), Some(vec![0, 1]));
        assert_eq!(found("focal", 9), Some(vec![]));
    }

    #[test]
    fn an_imported_profile_is_named_after_its_headphones() {
        let text = "Preamp: -3 dB\nFilter 1: ON PK Fc 100 Hz Gain 3 dB Q 1";
        let name = |file| import(file, text).unwrap().name;
        assert_eq!(
            name("Sennheiser HD 650 ParametricEQ.txt"),
            "Sennheiser HD 650"
        );
        assert_eq!(name("my.curve.txt"), "my.curve");
        assert_eq!(name("ParametricEQ.txt"), "ParametricEQ");
    }
}
