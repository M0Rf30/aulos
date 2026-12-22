// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The OPRA database (<https://github.com/opra-project/OPRA>): headphone EQ
//! profiles by oratory1990, AutoEq and others, collected by Roon Labs under
//! CC BY-SA 4.0. Showing it requires crediting OPRA and each profile's
//! author.
//!
//! It is one file with every profile in it, so there is nothing else to
//! fetch once it is loaded. Natively it is kept in the cache directory and
//! revalidated once a week; the browser has its own HTTP cache.

use crate::player::parametric::{
    BUTTERWORTH_Q, FilterKind, HeadphoneProfile, MAX_FILTERS, ParametricFilter,
};
use crate::task::spawn_blocking;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The mirror the project asks applications to use instead of GitHub.
const DATABASE_URL: &str = "https://opra.roonlabs.net/database_v1.jsonl";
/// Where to send a user who wants to know more or contribute.
pub const HOME_URL: &str = "https://github.com/opra-project/OPRA";

/// How long the whole download may take.
const TIMEOUT: Duration = Duration::from_secs(120);
/// Age at which the cached copy is revalidated.
const CACHE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Cap on the (decompressed) database, 13 MB at the time of writing: a
/// broken mirror must not fill the memory.
const MAX_BYTES: usize = 128 * 1024 * 1024;

/// The profiles as kept on disk.
#[derive(Serialize, Deserialize)]
struct Cached {
    /// When the server was last asked, in seconds since the Unix epoch.
    checked_at: u64,
    etag: Option<String>,
    profiles: Vec<HeadphoneProfile>,
}

impl Cached {
    fn is_fresh(&self) -> bool {
        // A clock set back since makes it stale, not eternal.
        now()
            .checked_sub(self.checked_at)
            .is_some_and(|age| age < CACHE_TTL.as_secs())
    }
}

fn now() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Every profile, sorted by headphone name. An expired copy in `cache_dir`
/// is still used when the server cannot be reached.
///
/// # Errors
/// Why the database could not be downloaded or read.
pub async fn load(cache_dir: PathBuf) -> Result<Arc<[HeadphoneProfile]>, String> {
    let path = cache_dir.join("opra.json");
    let read_from = path.clone();
    let mut cached = spawn_blocking(move || read_cache(&read_from))
        .await
        .map_err(|e| e.to_string())?;
    if let Some(fresh) = cached.take_if(|c| c.is_fresh()) {
        return Ok(fresh.profiles.into());
    }
    let etag = cached.as_ref().and_then(|c| c.etag.clone());
    let database = match (refresh(etag).await, cached) {
        (Ok(Some(database)), _) => database,
        (Ok(None), Some(cached)) => Cached {
            checked_at: now(),
            ..cached
        },
        (Ok(None), None) => return Err("the server sent no database".to_owned()),
        (Err(e), Some(cached)) => {
            tracing::warn!("Using the expired OPRA database, no new one: {e}");
            return Ok(cached.profiles.into());
        }
        (Err(e), None) => return Err(e),
    };
    spawn_blocking(move || {
        write_cache(&path, &database);
        database.profiles.into()
    })
    .await
    .map_err(|e| e.to_string())
}

/// The current database, or `None` when it is still the one tagged `etag`.
async fn refresh(etag: Option<String>) -> Result<Option<Cached>, String> {
    let request = crate::http::client(TIMEOUT)
        .map_err(|e| e.to_string())?
        .get(DATABASE_URL);
    // A browser negotiates the compression itself and forbids the header.
    #[cfg(not(target_arch = "wasm32"))]
    let request = request.header(reqwest::header::ACCEPT_ENCODING, "gzip");
    let request = match etag {
        Some(etag) => request.header(reqwest::header::IF_NONE_MATCH, etag),
        None => request,
    };
    let response = request
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(None);
    }
    let header = |name| {
        let value = response.headers().get(name)?;
        value.to_str().ok().map(str::to_owned)
    };
    let etag = header(reqwest::header::ETAG);
    let gzip = cfg!(not(target_arch = "wasm32"))
        && header(reqwest::header::CONTENT_ENCODING).as_deref() == Some("gzip");
    let body = read_body(response).await?;
    spawn_blocking(move || {
        let body = if gzip { gunzip(&body)? } else { body };
        Ok(Some(Cached {
            checked_at: now(),
            etag,
            profiles: parse(&body)?,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn too_large() -> String {
    format!("the database is larger than {MAX_BYTES} bytes")
}

#[cfg(not(target_arch = "wasm32"))]
async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A browser response has no chunked read without reqwest's `stream`
/// feature; the cap is checked once the body is in.
#[cfg(target_arch = "wasm32")]
async fn read_body(response: reqwest::Response) -> Result<Vec<u8>, String> {
    let body = response.bytes().await.map_err(|e| e.to_string())?;
    if body.len() > MAX_BYTES {
        return Err(too_large());
    }
    Ok(body.into())
}

#[cfg(not(target_arch = "wasm32"))]
fn gunzip(body: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut text = Vec::new();
    flate2::read::GzDecoder::new(body)
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > MAX_BYTES {
        return Err(too_large());
    }
    Ok(text)
}

/// Never needed: the browser hands out decompressed bodies.
#[cfg(target_arch = "wasm32")]
fn gunzip(_body: &[u8]) -> Result<Vec<u8>, String> {
    Err("unexpected compression".to_owned())
}

/// The cached copy; a missing, unreadable or truncated one is a miss.
fn read_cache(path: &Path) -> Option<Cached> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Best effort: without a cache the database is downloaded again. The rename
/// keeps a crash mid-write from leaving half a file.
#[cfg(not(target_arch = "wasm32"))]
fn write_cache(path: &Path, database: &Cached) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_vec(database)?)?;
        std::fs::rename(&temp, path)
    };
    if let Err(e) = write() {
        tracing::warn!("Failed to cache the OPRA database: {e}");
    }
}

/// The browser has no files; its HTTP cache keeps the download.
#[cfg(target_arch = "wasm32")]
fn write_cache(_path: &Path, _database: &Cached) {}

/// One line of the database: a vendor, a product or an EQ.
#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    data: Data,
}

/// The fields of all three record types that matter here.
#[derive(Deserialize)]
struct Data {
    // Vendors and products.
    #[serde(default)]
    name: String,
    // Products.
    #[serde(default)]
    vendor_id: String,
    // EQs.
    #[serde(default)]
    product_id: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    details: String,
    #[serde(default, rename = "type")]
    eq_type: String,
    parameters: Option<Parameters>,
}

#[derive(Deserialize)]
struct Parameters {
    #[serde(default)]
    gain_db: f32,
    bands: Vec<Band>,
}

#[derive(Deserialize)]
struct Band {
    #[serde(rename = "type")]
    kind: String,
    frequency: f32,
    #[serde(default)]
    gain_db: f32,
    q: Option<f32>,
    /// dB per octave, of the pass filters only.
    slope: Option<f32>,
}

impl Band {
    /// `None` for a filter this player cannot reproduce.
    fn filter(&self) -> Option<ParametricFilter> {
        let kind = match self.kind.as_str() {
            "peak_dip" => FilterKind::Peaking,
            "low_shelf" => FilterKind::LowShelf,
            "high_shelf" => FilterKind::HighShelf,
            "low_pass" => FilterKind::LowPass,
            "high_pass" => FilterKind::HighPass,
            "band_pass" => FilterKind::BandPass,
            "band_stop" => FilterKind::BandStop,
            _ => return None,
        };
        let q = match kind {
            // One biquad falls by 12 dB per octave (the format's default).
            FilterKind::LowPass | FilterKind::HighPass => {
                if self.slope.is_some_and(|slope| slope != 12.0) {
                    return None;
                }
                BUTTERWORTH_Q
            }
            _ => self.q?,
        };
        let filter = ParametricFilter {
            kind,
            freq: self.frequency,
            gain_db: self.gain_db,
            q,
        };
        filter.is_valid().then_some(filter)
    }
}

/// The profiles of a database dump, one JSON object per line in any order.
/// A profile with something unknown in it is left out rather than applied
/// in part.
fn parse(database: &[u8]) -> Result<Vec<HeadphoneProfile>, String> {
    let mut vendors = HashMap::new();
    let mut products = HashMap::new();
    let mut equalizers = Vec::new();
    let mut skipped = 0_usize;
    for line in database.split(|b| *b == b'\n') {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let Ok(Record { kind, id, data }) = serde_json::from_slice(line) else {
            skipped += 1;
            continue;
        };
        match kind.as_str() {
            "vendor" => {
                vendors.insert(id, data.name);
            }
            "product" => {
                products.insert(id, (data.vendor_id, data.name));
            }
            "eq" => equalizers.push(data),
            _ => {}
        }
    }

    let mut profiles = Vec::with_capacity(equalizers.len());
    for eq in equalizers {
        let name = products
            .get(&eq.product_id)
            .and_then(|(vendor, product)| Some(format!("{} {product}", vendors.get(vendor)?)));
        match name.and_then(|name| profile(name, eq)) {
            Some(profile) => profiles.push(profile),
            None => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::warn!("Left out {skipped} OPRA records that could not be read");
    }
    if profiles.is_empty() {
        return Err("no profiles in the database".to_owned());
    }
    profiles.sort_by_cached_key(|p| p.name.to_lowercase());
    Ok(profiles)
}

/// The profile of the EQ record `eq` for the headphones `name`.
fn profile(name: String, eq: Data) -> Option<HeadphoneProfile> {
    if eq.eq_type != "parametric_eq" {
        return None;
    }
    let parameters = eq.parameters?;
    let filters = parameters
        .bands
        .iter()
        // Sorted by priority: the format says to cut the list.
        .take(MAX_FILTERS)
        .map(Band::filter)
        .collect::<Option<Vec<_>>>()?;
    Some(HeadphoneProfile {
        name,
        author: eq.author,
        details: eq.details,
        preamp_db: parameters.gain_db,
        filters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRODUCTS: &str = r#"
{"type":"eq","id":"sennheiser:hd650::oratory","data":{"author":"oratory1990","details":"Harman Target","link":"https://example.org","type":"parametric_eq","parameters":{"gain_db":-6.1,"bands":[{"type":"low_shelf","frequency":105,"gain_db":5.5,"q":0.7},{"type":"low_pass","frequency":15000,"slope":12}]},"product_id":"sennheiser::hd650"}}
{"type":"vendor","id":"sennheiser","data":{"name":"Sennheiser"}}
{"type":"vendor","id":"akg","data":{"name":"AKG"}}
{"type":"product","id":"sennheiser::hd650","data":{"name":"HD 650","type":"headphones","subtype":"over_the_ear","vendor_id":"sennheiser"}}
{"type":"product","id":"akg::k371","data":{"name":"K371","type":"headphones","subtype":"over_the_ear","vendor_id":"akg"}}
"#;

    fn eq(product: &str, eq_type: &str, band: &str) -> String {
        format!(
            r#"{{"type":"eq","id":"x","data":{{"author":"AutoEQ","type":"{eq_type}","parameters":{{"gain_db":-1,"bands":[{band}]}},"product_id":"{product}"}}}}"#
        )
    }

    const PEAK: &str = r#"{"type":"peak_dip","frequency":1000,"gain_db":2,"q":1}"#;

    #[test]
    fn joins_the_records_whatever_their_order() {
        let database = format!("{PRODUCTS}{}\n", eq("akg::k371", "parametric_eq", PEAK));
        let profiles = parse(database.as_bytes()).unwrap();
        let names: Vec<_> = profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["AKG K371", "Sennheiser HD 650"]);

        let hd650 = &profiles[1];
        assert_eq!(hd650.author, "oratory1990");
        assert_eq!(hd650.details, "Harman Target");
        assert_eq!(hd650.preamp_db, -6.1);
        assert_eq!(
            hd650.filters,
            [
                ParametricFilter {
                    kind: FilterKind::LowShelf,
                    freq: 105.0,
                    gain_db: 5.5,
                    q: 0.7,
                },
                ParametricFilter {
                    kind: FilterKind::LowPass,
                    freq: 15_000.0,
                    gain_db: 0.0,
                    q: BUTTERWORTH_Q,
                },
            ]
        );
    }

    #[test]
    fn a_profile_it_cannot_reproduce_is_left_out() {
        for line in [
            eq("akg::k371", "graphic_eq", PEAK),
            eq("akg::unknown", "parametric_eq", PEAK),
            eq(
                "akg::k371",
                "parametric_eq",
                r#"{"type":"all_pass","frequency":1000,"q":1}"#,
            ),
            eq(
                "akg::k371",
                "parametric_eq",
                r#"{"type":"high_pass","frequency":20,"slope":24}"#,
            ),
            eq(
                "akg::k371",
                "parametric_eq",
                r#"{"type":"peak_dip","frequency":1000,"gain_db":2}"#,
            ),
            "{truncated".to_owned(),
        ] {
            let profiles = parse(format!("{PRODUCTS}{line}\n").as_bytes()).unwrap();
            assert_eq!(profiles.len(), 1, "{line}");
        }
        assert!(parse(b"<html>captive portal</html>").is_err());
    }

    #[test]
    fn a_damaged_cache_is_a_miss_and_an_old_one_is_stale() {
        let dir = std::env::temp_dir().join(format!("aulos-opra-{}", std::process::id()));
        let path = dir.join("opra.json");
        let mut database = Cached {
            checked_at: now(),
            etag: Some("W/\"1\"".into()),
            profiles: parse(PRODUCTS.as_bytes()).unwrap(),
        };
        write_cache(&path, &database);
        let read = read_cache(&path).unwrap();
        assert!(read.is_fresh());
        assert_eq!(read.etag, database.etag);
        assert_eq!(read.profiles, database.profiles);

        database.checked_at -= CACHE_TTL.as_secs();
        assert!(!database.is_fresh());
        database.checked_at = now() + 3600;
        assert!(!database.is_fresh(), "checked in the future");

        std::fs::write(&path, b"{\"checked_at\":1,").unwrap();
        assert!(read_cache(&path).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
