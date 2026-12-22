// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Parser for the Equalizer APO configuration lines headphone profiles are
//! shared as:
//!
//! ```text
//! Preamp: -6.2 dB
//! Filter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70
//! Filter 2: ON PK Fc 2300 Hz Gain -3.1 dB Q 1.80
//! ```

use crate::player::parametric::{BUTTERWORTH_Q, FilterKind, MAX_FILTERS, ParametricFilter};

/// The preamp (dB) and the filters of `text`.
///
/// Comments and unknown commands are ignored, but a filter that cannot be
/// reproduced is an error: a curve with a hole in it is worse than none.
pub(super) fn parse(text: &str) -> Result<(f32, Vec<ParametricFilter>), String> {
    let mut preamp_db = 0.0;
    let mut filters = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        let Some((command, value)) = line.split_once(':') else {
            continue;
        };
        let command = command.trim().to_ascii_lowercase();
        let result = if command == "preamp" {
            // Equalizer APO adds up several preamps.
            number(value.split_whitespace().next()).map(|db| preamp_db += db)
        } else if command == "channel" {
            Err("separate channels are not supported".to_owned())
        } else if command.split_whitespace().next() == Some("filter") {
            filter(value).map(|filter| filters.extend(filter))
        } else {
            Ok(())
        };
        result.map_err(|reason| format!("\"{line}\": {reason}"))?;
    }
    if filters.is_empty() {
        return Err("no parametric filters found".to_owned());
    }
    if filters.len() > MAX_FILTERS {
        return Err(format!("more than {MAX_FILTERS} filters"));
    }
    Ok((preamp_db, filters))
}

/// The filter after `Filter N:`; `None` for one that is switched off.
fn filter(value: &str) -> Result<Option<ParametricFilter>, String> {
    let value = value.to_ascii_uppercase();
    let mut words = value.split_whitespace();
    match words.next() {
        Some("ON") => {}
        Some("OFF") => return Ok(None),
        _ => return Err("expected ON or OFF".to_owned()),
    }
    let kind = match words.next() {
        Some("PK" | "PEQ" | "MODAL") => FilterKind::Peaking,
        Some("LS" | "LSC" | "LSQ") => FilterKind::LowShelf,
        Some("HS" | "HSC" | "HSQ") => FilterKind::HighShelf,
        Some("LP" | "LPQ") => FilterKind::LowPass,
        Some("HP" | "HPQ") => FilterKind::HighPass,
        Some("BP") => FilterKind::BandPass,
        Some("NO") => FilterKind::BandStop,
        // Room EQ Wizard lists its unused slots.
        Some("NONE") | None => return Ok(None),
        Some(other) => return Err(format!("unsupported filter type {other}")),
    };
    let (mut freq, mut gain_db, mut q) = (None, None, None);
    while let Some(word) = words.next() {
        let slot = match word {
            "FC" => &mut freq,
            "GAIN" => &mut gain_db,
            "Q" => &mut q,
            "HZ" | "DB" => continue,
            other => return Err(format!("unsupported parameter {other}")),
        };
        *slot = Some(number(words.next())?);
    }
    let has_gain = matches!(
        kind,
        FilterKind::Peaking | FilterKind::LowShelf | FilterKind::HighShelf
    );
    let filter = ParametricFilter {
        kind,
        freq: freq.ok_or("no frequency")?,
        gain_db: match gain_db {
            None if has_gain => return Err("no gain".to_owned()),
            gain_db => gain_db.unwrap_or(0.0),
        },
        q: match q {
            None if matches!(
                kind,
                FilterKind::Peaking | FilterKind::BandPass | FilterKind::BandStop
            ) =>
            {
                return Err("no Q".to_owned());
            }
            q => q.unwrap_or(BUTTERWORTH_Q),
        },
    };
    if filter.is_valid() {
        Ok(Some(filter))
    } else {
        Err("values out of range".to_owned())
    }
}

fn number(word: Option<&str>) -> Result<f32, String> {
    let word = word.ok_or("missing number")?;
    // "-6.2dB" and "105Hz" are written without the space too.
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    match digits.parse::<f32>() {
        Ok(value) if value.is_finite() => Ok(value),
        _ => Err(format!("{word} is not a number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(kind: FilterKind, freq: f32, gain_db: f32, q: f32) -> ParametricFilter {
        ParametricFilter {
            kind,
            freq,
            gain_db,
            q,
        }
    }

    #[test]
    fn reads_an_autoeq_file() {
        let text = "Preamp: -6.2 dB\r\n\
            Filter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70\r\n\
            Filter 2: ON PK Fc 2300 Hz Gain -3.1 dB Q 1.80\r\n\
            Filter 3: ON HSC Fc 10000 Hz Gain -1.4 dB Q 0.70\r\n";
        assert_eq!(
            parse(text).unwrap(),
            (
                -6.2,
                vec![
                    filter(FilterKind::LowShelf, 105.0, 5.5, 0.7),
                    filter(FilterKind::Peaking, 2300.0, -3.1, 1.8),
                    filter(FilterKind::HighShelf, 10_000.0, -1.4, 0.7),
                ]
            )
        );
    }

    #[test]
    fn skips_comments_and_unused_filters() {
        let text = "\u{feff}Filter Settings file\n\n# a comment\nEqualiser: Generic\n\
            Preamp: -2dB\nPreamp: -1 dB\n\
            Filter: ON LSQ Fc 80Hz Gain 2 dB\n\
            Filter  2: OFF PK Fc 100 Hz Gain 0 dB Q 1\nFilter  3: ON None\n\
            Filter  4: ON LP Fc 15000 Hz\n";
        assert_eq!(
            parse(text).unwrap(),
            (
                -3.0,
                vec![
                    filter(FilterKind::LowShelf, 80.0, 2.0, BUTTERWORTH_Q),
                    filter(FilterKind::LowPass, 15_000.0, 0.0, BUTTERWORTH_Q),
                ]
            )
        );
    }

    #[test]
    fn a_filter_it_cannot_reproduce_is_an_error() {
        for line in [
            "Filter 1: ON AP Fc 100 Hz Q 1",
            "Filter 1: ON LSC 12 dB Fc 100 Hz Gain 3 dB",
            "Filter 1: ON PK Fc 100 Hz Gain 3 dB BW Oct 1",
            "Filter 1: ON PK Fc 100 Hz Gain 3 dB",
            "Filter 1: ON PK Fc 100 Hz Q 1",
            "Filter 1: ON PK Gain 3 dB Q 1",
            "Filter 1: ON PK Fc 100 Hz Gain 300 dB Q 1",
            "Filter 1: ON PK Fc nan Hz Gain 3 dB Q 1",
            "Channel: L",
        ] {
            let text = format!("Filter 9: ON PK Fc 50 Hz Gain 1 dB Q 1\n{line}");
            assert!(parse(&text).is_err(), "{line}");
        }
        assert!(parse("GraphicEQ: 20 -1.0; 21 -1.1").is_err());
        assert!(parse("just 💥 junk").is_err());
        let many = "Filter: ON PK Fc 50 Hz Gain 1 dB Q 1\n".repeat(MAX_FILTERS + 1);
        assert!(parse(&many).is_err());
    }
}
