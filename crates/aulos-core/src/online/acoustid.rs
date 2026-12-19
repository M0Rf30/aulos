// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! AcoustID links for the tag editor. Fingerprint lookups and submissions
//! are done by `tagcore::acoustid`.

/// `https://acoustid.org/track/<id>`.
#[must_use]
pub fn track_url(acoustid: &str) -> String {
    format!("https://acoustid.org/track/{acoustid}")
}

/// Opens an AcoustID's page in the default browser. The id comes from a
/// file's tags, so it must be a UUID before it is put into a URL.
///
/// # Errors
/// When `acoustid` is not a UUID, or the browser cannot be started.
pub fn open_track_page(acoustid: &str) -> Result<(), String> {
    if !tagcore::mb::is_mbid(acoustid) {
        return Err(format!("'{acoustid}' is not a valid AcoustID"));
    }
    crate::desktop::browser::open_in_browser(&track_url(acoustid))
}

/// Checks the shape of an AcoustID API key (8-10 letters and digits in
/// practice) before it is stored or sent: a pasted URL or a stray `&` would
/// otherwise end up in every lookup request.
///
/// # Errors
/// What is wrong with the key, to show to the user.
pub fn validate_key(key: &str) -> Result<(), String> {
    let ok = (6..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(
            "An AcoustID API key is 6 to 64 letters and digits; copy it from \
             acoustid.org/api-key without spaces"
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_url_points_at_the_acoustid_page() {
        assert_eq!(
            track_url("9ff43b6a-4f16-427c-93c2-92307ca505e0"),
            "https://acoustid.org/track/9ff43b6a-4f16-427c-93c2-92307ca505e0"
        );
    }

    #[test]
    fn only_uuids_open_a_track_page() {
        assert!(open_track_page("../account").is_err());
        assert!(open_track_page("9ff43b6a-4f16-427c-93c2-92307ca505e0#x").is_err());
    }

    #[test]
    fn api_keys_are_checked_for_shape() {
        assert!(validate_key("cSpUJKpD").is_ok());
        assert!(validate_key("").is_err());
        assert!(validate_key("abc").is_err());
        assert!(validate_key("https://acoustid.org/api-key").is_err());
        assert!(validate_key("key&client=x").is_err());
        assert!(validate_key("two words").is_err());
    }
}
