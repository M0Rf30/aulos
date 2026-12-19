// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Internet radio directory search (radio-browser.info) and PLS/M3U
//! playlist resolution for Shoutcast/Icecast stations that publish a
//! playlist file instead of a direct stream URL, plus the blocking
//! saved-station operations over the [`OnlineStore`] (a UI runs them on a
//! worker thread).

use super::store::{NewStation, OnlineStore, RadioStation};
use serde::Deserialize;
use std::sync::atomic::Ordering;

/// A radio-browser.info directory search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationSearchResult {
    /// Radio-browser's own stable station id. Used as the row key for
    /// Discover results instead of a list position, since a slow query
    /// finishing late or a re-sort must never make an in-flight
    /// Play/Save click land on the wrong row.
    pub stationuuid: String,
    pub name: String,
    pub url: String,
    pub homepage: String,
    pub favicon: String,
    pub tags: String,
    pub codec: String,
    pub bitrate: u32,
    pub country: String,
    pub countrycode: String,
    pub language: String,
    pub votes: i64,
    pub clickcount: i64,
}

#[derive(Debug, Deserialize)]
struct StationRaw {
    #[serde(default)]
    stationuuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    url_resolved: String,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    favicon: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    codec: String,
    #[serde(default)]
    bitrate: u32,
    #[serde(default)]
    country: String,
    #[serde(default)]
    countrycode: String,
    #[serde(default)]
    language: String,
    #[serde(default)]
    votes: i64,
    #[serde(default)]
    clickcount: i64,
}

/// Sort order for [`search_stations`], mirroring radio-browser.info's
/// `order=` query parameter. Numeric orders are sent with `reverse=true`
/// so they read "highest/most-popular first"; `Name` stays ascending
/// (A→Z) — reversing it would list stations Z→A.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortOrder {
    #[default]
    Clickcount,
    Votes,
    Name,
    Bitrate,
}

impl SortOrder {
    /// Every order the Discover sort dropdown offers, in display order.
    pub const ALL: [SortOrder; 4] = [
        SortOrder::Clickcount,
        SortOrder::Votes,
        SortOrder::Name,
        SortOrder::Bitrate,
    ];

    fn as_param(self) -> &'static str {
        match self {
            SortOrder::Clickcount => "clickcount",
            SortOrder::Votes => "votes",
            SortOrder::Name => "name",
            SortOrder::Bitrate => "bitrate",
        }
    }

    /// Localised dropdown label.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            SortOrder::Clickcount => crate::fl!("radio-sort-most-played"),
            SortOrder::Votes => crate::fl!("radio-sort-most-voted"),
            SortOrder::Name => crate::fl!("radio-sort-name"),
            SortOrder::Bitrate => crate::fl!("radio-sort-bitrate"),
        }
    }

    /// Position in [`SortOrder::ALL`] (the dropdown's selected index).
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|o| *o == self).unwrap_or(0)
    }

    /// Whether radio-browser should reverse its natural ascending order.
    fn descending(self) -> bool {
        !matches!(self, SortOrder::Name)
    }
}

/// Which of the two Radio tabs is shown. Kept in `AppModel` for the
/// session (not persisted to disk) so navigating away and back preserves
/// the tab the user was on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadioTab {
    #[default]
    MyStations,
    Discover,
}

/// A one-shot Discover preset that bypasses the free-text/tag/country
/// query and fetches a globally ranked list instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverPreset {
    Popular,
    TopVoted,
}

/// Quick-tag chips offered above the Discover results. A fixed, curated
/// set rather than a fetched tag cloud -- covers common genres without a
/// network round trip just to populate the chip row.
pub const QUICK_TAGS: [&str; 9] = [
    "Pop",
    "Rock",
    "Jazz",
    "Classical",
    "Electronic",
    "News",
    "Talk",
    "Ambient",
    "Lo-fi",
];

/// First `n` non-empty comma-separated tags.
#[must_use]
pub fn tag_list(tags: &str, n: usize) -> Vec<String> {
    tags.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .take(n)
        .map(|t| crate::format::truncate_str(t, 18))
        .collect()
}

/// Parameters for a directory search against `/json/stations/search`.
///
/// `name`/`tag`/`countrycode` left empty are omitted from the request
/// entirely rather than sent as `name=` -- an empty value narrows radio-
/// browser's search to stations with a literally empty field, which is
/// never what an empty UI field means.
#[derive(Debug, Clone, Default)]
pub struct StationQuery {
    pub name: String,
    pub tag: String,
    pub countrycode: String,
    pub order: SortOrder,
    pub limit: u32,
}

/// Cap on the radio-browser.info JSON response body. The directory's own
/// `limit=`/count params bound normal responses to well under this, so
/// hitting the cap means a hostile or broken server, not a legitimate
/// large result set.
const MAX_JSON_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// Build the `/json/stations/search` request path for `query`. Split out
/// from [`search_stations`] so the query-string assembly (which params get
/// included/omitted) is unit-testable without a network round trip.
fn build_search_url(query: &StationQuery) -> String {
    let mut url = format!(
        "/json/stations/search?hidebroken=true&reverse={}&limit={}&order={}",
        query.order.descending(),
        query.limit.max(1),
        query.order.as_param()
    );
    if !query.name.trim().is_empty() {
        url.push_str("&name=");
        url.push_str(&urlencoding::encode(query.name.trim()));
    }
    if !query.tag.trim().is_empty() {
        url.push_str("&tag=");
        url.push_str(&urlencoding::encode(query.tag.trim()));
    }
    if !query.countrycode.trim().is_empty() {
        url.push_str("&countrycode=");
        url.push_str(&urlencoding::encode(query.countrycode.trim()));
    }
    url
}

/// Search the radio-browser.info station directory by name/tag/country,
/// sorted by `query.order` (most-popular/matching first).
pub async fn search_stations(
    client: &reqwest::Client,
    query: &StationQuery,
) -> Result<Vec<StationSearchResult>, String> {
    fetch_stations(client, &build_search_url(query)).await
}

/// Fetch the globally most-clicked stations, for a Discover "Popular"
/// preset that needs no search terms.
pub async fn top_click_stations(
    client: &reqwest::Client,
    limit: u32,
) -> Result<Vec<StationSearchResult>, String> {
    fetch_stations(client, &top_click_url(limit)).await
}

/// Fetch the globally top-voted stations, for a Discover "Top voted" preset.
pub async fn top_vote_stations(
    client: &reqwest::Client,
    limit: u32,
) -> Result<Vec<StationSearchResult>, String> {
    fetch_stations(client, &top_vote_url(limit)).await
}

/// How many results a Discover search/preset fetch asks for.
pub const DISCOVER_LIMIT: u32 = 50;

/// Searches the directory with the shared HTTP client (see
/// [`search_stations`]).
pub async fn search(query: &StationQuery) -> Result<Vec<StationSearchResult>, String> {
    search_stations(crate::http::api(), query).await
}

/// The Discover "Popular" preset: the [`DISCOVER_LIMIT`] most-clicked stations.
pub async fn popular() -> Result<Vec<StationSearchResult>, String> {
    top_click_stations(crate::http::api(), DISCOVER_LIMIT).await
}

/// The Discover "Top voted" preset: the [`DISCOVER_LIMIT`] top-voted stations.
pub async fn top_voted() -> Result<Vec<StationSearchResult>, String> {
    top_vote_stations(crate::http::api(), DISCOVER_LIMIT).await
}

/// Resolves a station URL to a playable stream with the shared HTTP client,
/// following a `.pls`/`.m3u`/`.m3u8` playlist if needed (see
/// [`resolve_stream_url`]).
pub async fn resolve_stream(url: &str) -> Result<String, String> {
    resolve_stream_url(crate::http::api(), url).await
}

/// Derives a two-letter upper-case country code from the `LC_ALL`/`LANG`
/// locale (e.g. `en_US.UTF-8` -> `US`), or an empty string when it can't
/// be determined. Read from the process environment -- never a network
/// lookup.
#[must_use]
pub fn locale_country_code() -> String {
    for key in ["LC_ALL", "LANG"] {
        if let Ok(v) = std::env::var(key)
            && let Some(region) = v.split('.').next().and_then(|l| l.split('_').nth(1))
            && region.len() == 2
            && region.chars().all(|c| c.is_ascii_alphabetic())
        {
            return region.to_ascii_uppercase();
        }
    }
    String::new()
}

/// Loads the saved stations from the online store; a store error is logged
/// and reads as "no stations" so the page can still render.
#[must_use]
pub fn load_saved() -> Vec<RadioStation> {
    OnlineStore::open_default()
        .and_then(|store| store.list_radio_stations())
        .unwrap_or_else(|e| {
            tracing::warn!("list_radio_stations failed: {e}");
            Vec::new()
        })
}

/// Codec and bitrate a stream announces in its response headers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamFormat {
    /// Upper-case codec name ("MP3", "AAC", …); empty when unknown.
    pub codec: String,
    /// Bitrate in kbit/s (`icy-br`); `0` when unknown.
    pub bitrate_kbps: u32,
}

impl StreamFormat {
    /// Whether neither the codec nor the bitrate is known.
    #[must_use]
    pub fn is_unknown(&self) -> bool {
        self.codec.is_empty() && self.bitrate_kbps == 0
    }

    /// Reads the ICY bitrate headers (`icy-br` and friends) and maps the
    /// `Content-Type` to a codec name.
    #[must_use]
    pub fn from_headers(headers: &reqwest::header::HeaderMap) -> Self {
        let content_type = headers
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        Self {
            codec: codec_from_content_type(content_type).to_owned(),
            bitrate_kbps: icy_metadata::IcyHeaders::parse_from_headers(headers)
                .bitrate()
                .unwrap_or(0),
        }
    }
}

/// Short stream-format label for a station row: "AAC 128", "FLAC" or "128"
/// (codec and/or kbit/s); empty when neither is known.
#[must_use]
pub fn format_label(codec: &str, bitrate_kbps: u32) -> String {
    let mut label = codec.to_uppercase();
    if bitrate_kbps > 0 {
        if !label.is_empty() {
            label.push(' ');
        }
        label.push_str(&bitrate_kbps.to_string());
    }
    label
}

/// Codec name for a stream `Content-Type`; empty when it is not a known
/// audio type.
fn codec_from_content_type(content_type: &str) -> &'static str {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "audio/mpeg" | "audio/mp3" => "MP3",
        "audio/aacp" => "AAC+",
        "audio/aac" | "audio/x-aac" | "audio/mp4" | "audio/x-m4a" => "AAC",
        "audio/ogg" | "application/ogg" => "OGG",
        "audio/opus" => "OPUS",
        "audio/flac" | "audio/x-flac" => "FLAC",
        _ => "",
    }
}

/// How long [`probe_stream_format`] waits for a station's response headers.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Opens `url` just long enough to read the response headers and reports
/// the stream's announced codec and bitrate (the body is never read). A
/// `.pls`/`.m3u` playlist is resolved first.
pub async fn probe_stream_format(url: &str) -> Result<StreamFormat, String> {
    let stream_url = resolve_stream(url).await?;
    let response = crate::task::timeout(PROBE_TIMEOUT, crate::http::api().get(&stream_url).send())
        .await
        .map_err(|_| "Stream probe timed out".to_string())?
        .map_err(|e| super::request_error("Stream probe failed", &stream_url, e))?;
    if !response.status().is_success() {
        return Err(format!("Stream probe returned HTTP {}", response.status()));
    }
    Ok(StreamFormat::from_headers(response.headers()))
}

/// Saves a station (or refreshes it when its stream URL is already saved).
/// A station without a known codec/bitrate (added by URL) is probed first
/// (best effort: an unreachable stream is saved without a format).
/// Returns the row id and whether the station already existed.
pub async fn save_station(mut station: NewStation) -> Result<(i64, bool), String> {
    if station.codec.is_empty() && station.bitrate_kbps == 0 {
        match probe_stream_format(&station.stream_url).await {
            Ok(format) => {
                station.codec = format.codec;
                station.bitrate_kbps = format.bitrate_kbps;
            }
            Err(e) => tracing::debug!("radio format probe skipped: {e}"),
        }
    }
    OnlineStore::run(move |store| store.add_radio_station(&station)).await
}

/// Learns the format of the saved station whose stream URL is `key` from a
/// probe, when the store does not know it yet. Returns the reloaded list
/// when the store changed, `None` when there was nothing to learn.
pub async fn learn_station_format(key: &str) -> Result<Option<Vec<RadioStation>>, String> {
    let owned = key.to_owned();
    let known = OnlineStore::run(move |store| {
        Ok(store
            .list_radio_stations()?
            .into_iter()
            .any(|s| s.stream_url == owned && !(s.codec.is_empty() && s.bitrate_kbps == 0)))
    })
    .await?;
    if known {
        return Ok(None);
    }
    let format = probe_stream_format(key).await?;
    if format.is_unknown() {
        return Ok(None);
    }
    let key = key.to_owned();
    OnlineStore::run(move |store| {
        if !store.set_radio_station_format(&key, &format.codec, format.bitrate_kbps)? {
            return Ok(None);
        }
        store.list_radio_stations().map(Some)
    })
    .await
}

/// Removes a saved station and returns the remaining list.
pub fn remove_saved(id: i64) -> Result<Vec<RadioStation>, String> {
    let store = OnlineStore::open_default()?;
    store.remove_radio_station(id)?;
    store.list_radio_stations()
}

/// Renames a saved station and returns the updated list.
pub fn rename_saved(id: i64, name: &str) -> Result<Vec<RadioStation>, String> {
    let store = OnlineStore::open_default()?;
    store.rename_radio_station(id, name)?;
    store.list_radio_stations()
}

fn top_click_url(limit: u32) -> String {
    format!("/json/stations/topclick/{}?hidebroken=true", limit.max(1))
}

fn top_vote_url(limit: u32) -> String {
    format!("/json/stations/topvote/{}?hidebroken=true", limit.max(1))
}

/// The directory's servers, tried in order: the round-robin alias first,
/// then fixed mirrors. [`discover_servers`] replaces the mirrors with the
/// list the directory publishes.
fn initial_hosts() -> Vec<String> {
    ["all", "de1", "de2", "nl1", "fi1"]
        .iter()
        .map(|name| format!("{name}.api.radio-browser.info"))
        .collect()
}

/// Directory servers known so far; the one that last answered is first.
static HOSTS: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());
static DISCOVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn known_hosts() -> Vec<String> {
    let mut hosts = HOSTS.lock();
    if hosts.is_empty() {
        *hosts = initial_hosts();
    }
    hosts.clone()
}

/// Makes `host` the first one tried next time.
fn prefer_host(host: &str) {
    let mut hosts = HOSTS.lock();
    if let Some(i) = hosts.iter().position(|h| h == host)
        && i > 0
    {
        hosts.swap(0, i);
    }
}

/// A hostname the directory may publish: its own domain only, so a
/// compromised listing cannot point requests elsewhere.
fn is_directory_host(name: &str) -> bool {
    name.ends_with(".radio-browser.info")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// Hostnames out of `/json/servers`, in published order, without duplicates.
fn parse_server_list(body: &[u8]) -> Vec<String> {
    #[derive(Deserialize)]
    struct Server {
        #[serde(default)]
        name: String,
    }
    let servers: Vec<Server> = serde_json::from_slice(body).unwrap_or_default();
    let mut hosts: Vec<String> = Vec::new();
    for server in servers {
        let name = server.name.trim().to_ascii_lowercase();
        if is_directory_host(&name) && !hosts.contains(&name) {
            hosts.push(name);
        }
    }
    hosts
}

/// Asks `host` for the directory's server list and adopts it (keeping `host`
/// first). Best effort: a failure keeps the built-in list.
async fn discover_servers(client: &reqwest::Client, host: &str) {
    if DISCOVERED.swap(true, Ordering::Relaxed) {
        return;
    }
    let Ok(Ok(response)) = crate::task::timeout(
        std::time::Duration::from_secs(5),
        client.get(format!("https://{host}/json/servers")).send(),
    )
    .await
    else {
        DISCOVERED.store(false, Ordering::Relaxed);
        return;
    };
    let Ok(body) = super::read_capped_response(response, MAX_JSON_RESPONSE_BYTES).await else {
        return;
    };
    let mut found = parse_server_list(&body);
    if found.is_empty() {
        return;
    }
    found.retain(|h| h != host);
    found.insert(0, host.to_owned());
    *HOSTS.lock() = found;
}

/// GETs `path` (starting with `/json/`) from the directory, failing over to
/// the next server when one is unreachable or answers 5xx. Returns the body
/// of the first good answer.
async fn directory_get(client: &reqwest::Client, path: &str) -> Result<Vec<u8>, String> {
    let mut last_error = String::from("Radio search failed");
    for host in known_hosts() {
        let url = format!("https://{host}{path}");
        let request = client.get(&url);
        // A browser forbids setting `User-Agent` and would drop it anyway.
        #[cfg(not(target_arch = "wasm32"))]
        let request = request.header("User-Agent", concat!("aulos/", env!("CARGO_PKG_VERSION")));
        let response = match request.send().await {
            Ok(response) => response,
            Err(e) => {
                last_error = super::request_error("Radio search failed", &url, e);
                continue;
            }
        };
        let status = response.status();
        if status.is_server_error() {
            last_error = format!("Radio search returned HTTP {status}");
            continue;
        }
        if !status.is_success() {
            return Err(format!("Radio search returned HTTP {status}"));
        }
        let body = super::read_capped_response(response, MAX_JSON_RESPONSE_BYTES).await?;
        prefer_host(&host);
        discover_servers(client, &host).await;
        return Ok(body);
    }
    Err(last_error)
}

async fn fetch_stations(
    client: &reqwest::Client,
    path: &str,
) -> Result<Vec<StationSearchResult>, String> {
    let body = directory_get(client, path).await?;
    let raw: Vec<StationRaw> =
        serde_json::from_slice(&body).map_err(|e| format!("Radio response parse failed: {e}"))?;
    Ok(map_station_results(raw))
}

/// Tells the directory a station was played (`/json/url/<uuid>`), as its API
/// etiquette asks: the click count drives the "popular" ranking. Best effort
/// and bounded to a few seconds; the result is never needed.
pub async fn register_click(uuid: &str) {
    if uuid.is_empty() || !uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return;
    }
    let _ = crate::task::timeout(
        std::time::Duration::from_secs(4),
        directory_get(crate::http::api(), &format!("/json/url/{uuid}")),
    )
    .await;
}

fn map_station_results(raw: Vec<StationRaw>) -> Vec<StationSearchResult> {
    raw.into_iter()
        .map(|s| {
            let url = if s.url_resolved.is_empty() {
                s.url
            } else {
                s.url_resolved
            };
            StationSearchResult {
                stationuuid: s.stationuuid,
                name: s.name,
                url,
                homepage: s.homepage,
                favicon: s.favicon,
                tags: s.tags,
                codec: s.codec,
                bitrate: s.bitrate,
                country: s.country,
                countrycode: s.countrycode,
                language: s.language,
                votes: s.votes,
                clickcount: s.clickcount,
            }
        })
        .filter(|s| !s.url.is_empty())
        .collect()
}

/// Playlist container format, detected by file extension or content type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistFormat {
    Pls,
    M3u,
}

/// Detect the playlist format of `url` from its extension, falling back to
/// `content_type` (e.g. from a `Content-Type` response header) when the
/// extension is inconclusive. Returns `None` when neither indicates a
/// playlist container, meaning `url` is presumably already a direct stream.
pub fn sniff_playlist_format(url: &str, content_type: Option<&str>) -> Option<PlaylistFormat> {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    if path.ends_with(".pls") {
        return Some(PlaylistFormat::Pls);
    }
    if path.ends_with(".m3u") || path.ends_with(".m3u8") {
        return Some(PlaylistFormat::M3u);
    }
    let ct = content_type?.to_ascii_lowercase();
    if ct.contains("scpls") {
        Some(PlaylistFormat::Pls)
    } else if ct.contains("mpegurl") {
        Some(PlaylistFormat::M3u)
    } else {
        None
    }
}

/// Extract the lowest-numbered `FileN=` entry from a PLS playlist body.
pub fn parse_pls(body: &str) -> Option<String> {
    let mut best: Option<(u32, String)> = None;
    for line in body.lines() {
        let line = line.trim();
        let Some(eq_idx) = line.find('=') else {
            continue;
        };
        let key = &line[..eq_idx];
        // `key.get(..4)`/`key.get(4..)` (not byte-slicing) so a key
        // containing multi-byte UTF-8 within its first 4 bytes — from a
        // malformed/hostile playlist — can never land mid-character and
        // panic; it just fails to match "file" and the line is skipped.
        let Some(prefix) = key.get(..4) else { continue };
        if !prefix.eq_ignore_ascii_case("file") {
            continue;
        }
        let Some(suffix) = key.get(4..) else { continue };
        let Ok(n) = suffix.parse::<u32>() else {
            continue;
        };
        let value = line[eq_idx + 1..].trim();
        if value.is_empty() {
            continue;
        }
        if best.as_ref().is_none_or(|(best_n, _)| n < *best_n) {
            best = Some((n, value.to_string()));
        }
    }
    best.map(|(_, v)| v)
}

/// Extract the first non-comment, non-blank line from an M3U playlist body.
pub fn parse_m3u(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
}

/// Parse a playlist body of the given format into its first stream URL.
pub fn parse_playlist(body: &str, format: PlaylistFormat) -> Option<String> {
    match format {
        PlaylistFormat::Pls => parse_pls(body),
        PlaylistFormat::M3u => parse_m3u(body),
    }
}

/// Maximum number of chained playlist fetches `resolve_stream_url` will
/// follow. Some Shoutcast/Icecast directories publish a playlist whose
/// first (lowest-numbered/first-listed) entry is itself another playlist —
/// e.g. a `.pls` wrapping a mirrored `.m3u` — so one fetch-and-parse pass
/// doesn't always land on a direct stream. The cap bounds the number of
/// network round-trips so a pathological or self-referential chain can
/// never recurse indefinitely or block the caller forever.
const MAX_PLAYLIST_HOPS: u32 = 3;

/// Resolve a station URL to a directly playable stream URL. If `url` looks
/// like a `.pls`/`.m3u`/`.m3u8` playlist (by extension, or by the response's
/// `Content-Type` once fetched), fetches it and extracts the first stream
/// entry; otherwise returns `url` unchanged. Some directories chain
/// playlists (the extracted entry is itself another playlist), so this
/// repeats the fetch-and-extract step for up to `MAX_PLAYLIST_HOPS` hops,
/// stopping as soon as a hop's result no longer looks like a playlist. If
/// the chain is still unresolved at the cap, that's a clear error rather
/// than silently handing back a playlist URL as if it were a direct stream.
pub async fn resolve_stream_url(client: &reqwest::Client, url: &str) -> Result<String, String> {
    /// Playlist bodies (.pls/.m3u) are always small hand-written text
    /// files; a hostile or broken server returning an unbounded body must
    /// not be read into memory in full.
    const MAX_PLAYLIST_RESPONSE_BYTES: u64 = 1024 * 1024;

    let mut current = url.to_string();
    // One more round than the playlist cap: the round after the last allowed
    // playlist only looks at the entry's Content-Type.
    for _ in 0..=MAX_PLAYLIST_HOPS {
        let extension_hint = sniff_playlist_format(&current, None);
        let response = match client.get(&current).send().await {
            Ok(response) => response,
            // A URL without a playlist extension is probed only to look at
            // its Content-Type; a server that cannot be probed (an old
            // `ICY 200 OK` reply, say) is left for the player to open.
            Err(_) if extension_hint.is_none() => return Ok(current),
            Err(e) => {
                return Err(super::request_error(
                    "Failed to fetch playlist",
                    &current,
                    e,
                ));
            }
        };
        if !response.status().is_success() {
            if extension_hint.is_none() {
                return Ok(current);
            }
            return Err(format!(
                "Failed to fetch playlist: HTTP {}",
                response.status()
            ));
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        // Not a playlist: dropping the response closes the (possibly endless)
        // audio stream without reading it.
        let Some(format) = sniff_playlist_format(&current, content_type.as_deref()) else {
            return Ok(current);
        };
        let bytes = super::read_capped_response(response, MAX_PLAYLIST_RESPONSE_BYTES).await?;
        // Legacy playlists are often Latin-1; only the URL lines matter.
        let body = crate::library::m3u::decode_text(&bytes);
        // An HLS playlist is the stream itself: the player follows it.
        if body.contains("#EXT-X-") {
            return Ok(current);
        }
        let entry = parse_playlist(&body, format)
            .ok_or_else(|| "Playlist contained no stream URL".to_string())?;
        current = url::Url::parse(&current)
            .and_then(|base| base.join(&entry))
            .map_or(entry, String::from);
        // A hostile playlist must not hand `file:`/`rtsp:` URLs to the player.
        super::validate_http_url(&current)
            .map_err(|_| "Playlist entry is not an http(s) URL".to_string())?;
    }
    // Every hop produced another playlist entry; the last one was never
    // looked at, so the chain is as long as the cap allows.
    Err(format!(
        "Playlist resolution exceeded {MAX_PLAYLIST_HOPS} hops without reaching a stream URL"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_published_server_list_keeps_only_directory_hosts() {
        let body = br#"[{"name":"de1.api.radio-browser.info"},{"name":"evil.example.com"},
            {"name":"DE2.api.radio-browser.info"},{"name":"de1.api.radio-browser.info"},
            {"name":"a/b.radio-browser.info"}]"#;
        assert_eq!(
            parse_server_list(body),
            ["de1.api.radio-browser.info", "de2.api.radio-browser.info"]
        );
        assert!(parse_server_list(b"not json").is_empty());
    }

    #[test]
    fn the_last_answering_server_is_tried_first() {
        // Operates on its own copy of the order: the shared list is only
        // touched through `prefer_host`, so use a host unknown to it first.
        *HOSTS.lock() = initial_hosts();
        prefer_host("de2.api.radio-browser.info");
        assert_eq!(known_hosts()[0], "de2.api.radio-browser.info");
        assert_eq!(known_hosts().len(), initial_hosts().len());
        prefer_host("not-listed.radio-browser.info");
        assert_eq!(known_hosts()[0], "de2.api.radio-browser.info");
        *HOSTS.lock() = initial_hosts();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn clicks_are_only_registered_for_uuid_shaped_ids() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // Rejected before any request is made, so this returns at once.
        runtime.block_on(register_click("../../etc"));
        runtime.block_on(register_click(""));
    }

    /// Serves `routes` (path -> (content type, body)) on a local port.
    #[cfg(not(target_arch = "wasm32"))]
    fn serve(routes: Vec<(&'static str, &'static str, String)>) -> u16 {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = String::new();
                BufReader::new(stream.try_clone().unwrap())
                    .read_line(&mut request)
                    .unwrap();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let (ctype, body) = routes
                    .iter()
                    .find(|(p, _, _)| *p == path)
                    .map_or(("text/plain", String::new()), |(_, c, b)| (*c, b.clone()));
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_extensionless_playlist_endpoint_is_resolved_by_content_type() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let port = serve(vec![
            (
                "/listen",
                "audio/x-scpls",
                "[playlist]\nFile1=http://stream.example/live.mp3\n".to_owned(),
            ),
            ("/direct", "audio/mpeg", "not really audio".to_owned()),
            (
                "/evil",
                "audio/x-scpls",
                "[playlist]\nFile1=file:///etc/passwd\n".to_owned(),
            ),
        ]);
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{port}");
        assert_eq!(
            runtime
                .block_on(resolve_stream_url(&client, &format!("{base}/listen")))
                .unwrap(),
            "http://stream.example/live.mp3"
        );
        let direct = format!("{base}/direct");
        assert_eq!(
            runtime
                .block_on(resolve_stream_url(&client, &direct))
                .unwrap(),
            direct
        );
        assert!(
            runtime
                .block_on(resolve_stream_url(&client, &format!("{base}/evil")))
                .is_err(),
            "non-http entries are refused"
        );
    }

    #[test]
    fn sniff_playlist_format_from_extension() {
        assert_eq!(
            sniff_playlist_format("https://x.example/station.pls", None),
            Some(PlaylistFormat::Pls)
        );
        assert_eq!(
            sniff_playlist_format("https://x.example/station.m3u8?x=1", None),
            Some(PlaylistFormat::M3u)
        );
        assert_eq!(sniff_playlist_format("https://x.example/live", None), None);
    }

    #[test]
    fn sniff_playlist_format_from_content_type() {
        assert_eq!(
            sniff_playlist_format(
                "https://x.example/live",
                Some("audio/x-scpls; charset=utf-8")
            ),
            Some(PlaylistFormat::Pls)
        );
        assert_eq!(
            sniff_playlist_format("https://x.example/live", Some("audio/x-mpegurl")),
            Some(PlaylistFormat::M3u)
        );
        assert_eq!(
            sniff_playlist_format("https://x.example/live", Some("audio/mpeg")),
            None
        );
    }

    #[test]
    fn latin1_playlist_still_yields_its_stream_url() {
        let mut bytes = b"[playlist]\nTitle1=Caf".to_vec();
        bytes.push(0xE9);
        bytes.extend_from_slice(b"\nFile1=https://x.example/a.mp3\n");
        let body = crate::library::m3u::decode_text(&bytes);
        assert_eq!(
            parse_playlist(&body, PlaylistFormat::Pls),
            Some("https://x.example/a.mp3".to_string())
        );
    }

    #[test]
    fn parse_pls_picks_lowest_numbered_file_entry() {
        let body = "[playlist]\nNumberOfEntries=2\nFile2=https://x.example/b.mp3\nFile1=https://x.example/a.mp3\nTitle1=A\nVersion=2\n";
        assert_eq!(parse_pls(body), Some("https://x.example/a.mp3".to_string()));
    }

    #[test]
    fn parse_pls_is_case_insensitive_and_ignores_other_keys() {
        let body = "[Playlist]\nfile1=https://x.example/a.mp3\nLength1=-1\n";
        assert_eq!(parse_pls(body), Some("https://x.example/a.mp3".to_string()));
    }

    #[test]
    fn parse_pls_returns_none_without_file_entries() {
        assert_eq!(parse_pls("[playlist]\nNumberOfEntries=0\n"), None);
    }

    #[test]
    fn parse_pls_ignores_multibyte_key_without_panicking() {
        // A hostile/malformed playlist could put multi-byte UTF-8 right
        // before the first 4 bytes of a key; byte-slicing at index 4 would
        // land mid-character and panic. This must just skip the line.
        let body = "fïle1=https://x.example/a.mp3\nFile1=https://x.example/b.mp3\n";
        assert_eq!(parse_pls(body), Some("https://x.example/b.mp3".to_string()));
    }

    #[test]
    fn parse_m3u_skips_comments_and_blank_lines() {
        let body = "#EXTM3U\n#EXTINF:-1,Station Name\n\nhttps://x.example/stream.mp3\n";
        assert_eq!(
            parse_m3u(body),
            Some("https://x.example/stream.mp3".to_string())
        );
    }

    #[test]
    fn parse_m3u_returns_none_for_comments_only() {
        assert_eq!(parse_m3u("#EXTM3U\n#EXTINF:-1,Nothing\n"), None);
    }

    #[test]
    fn radio_browser_json_maps_url_resolved_with_fallback() {
        const BODY: &str = r#"[
            {"name": "Resolved Station", "url": "http://x.example/orig", "url_resolved": "http://x.example/resolved",
             "homepage": "http://x.example", "favicon": "http://x.example/favicon.ico",
             "tags": "jazz,chill", "codec": "MP3", "bitrate": 128},
            {"name": "Unresolved Station", "url": "http://y.example/live", "url_resolved": "",
             "tags": "", "codec": "AAC", "bitrate": 64},
            {"name": "No URL At All", "url": "", "url_resolved": ""}
        ]"#;
        let raw: Vec<StationRaw> = serde_json::from_str(BODY).unwrap();
        let results = map_station_results(raw);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].url, "http://x.example/resolved");
        assert_eq!(results[0].bitrate, 128);
        assert_eq!(results[1].url, "http://y.example/live");
        assert_eq!(results[1].codec, "AAC");
    }

    #[test]
    fn radio_browser_json_maps_full_extended_field_set() {
        const BODY: &str = r#"[
            {"stationuuid": "abc-123", "name": "Full Station", "url": "http://x.example/orig",
             "url_resolved": "http://x.example/resolved", "homepage": "http://x.example",
             "favicon": "http://x.example/favicon.ico", "tags": "jazz,chill", "codec": "MP3",
             "bitrate": 128, "country": "Italy", "countrycode": "IT", "language": "italian",
             "votes": 42, "clickcount": 999}
        ]"#;
        let raw: Vec<StationRaw> = serde_json::from_str(BODY).unwrap();
        let results = map_station_results(raw);
        assert_eq!(results.len(), 1);
        let s = &results[0];
        assert_eq!(s.stationuuid, "abc-123");
        assert_eq!(s.country, "Italy");
        assert_eq!(s.countrycode, "IT");
        assert_eq!(s.language, "italian");
        assert_eq!(s.votes, 42);
        assert_eq!(s.clickcount, 999);
    }

    #[test]
    fn radio_browser_json_defaults_missing_extended_fields() {
        // Older/partial responses that omit the newer fields entirely
        // must still parse, defaulting to empty/zero rather than failing.
        const BODY: &str = r#"[{"name": "Bare Station", "url": "http://x.example/live"}]"#;
        let raw: Vec<StationRaw> = serde_json::from_str(BODY).unwrap();
        let results = map_station_results(raw);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].stationuuid, "");
        assert_eq!(results[0].votes, 0);
        assert_eq!(results[0].clickcount, 0);
    }

    #[test]
    fn build_search_url_omits_empty_params_but_always_has_order_and_limit() {
        let query = StationQuery {
            limit: 25,
            order: SortOrder::Votes,
            ..Default::default()
        };
        let url = build_search_url(&query);
        assert!(url.contains("hidebroken=true"));
        assert!(url.contains("reverse=true"));
        assert!(url.contains("limit=25"));
        assert!(url.contains("order=votes"));
        assert!(!url.contains("name="));
        assert!(!url.contains("tag="));
        assert!(!url.contains("countrycode="));
    }

    #[test]
    fn build_search_url_includes_name_tag_and_countrycode_when_set() {
        let query = StationQuery {
            name: "Radio Paradise".to_string(),
            tag: "chill out".to_string(),
            countrycode: "US".to_string(),
            order: SortOrder::Name,
            limit: 10,
        };
        let url = build_search_url(&query);
        assert!(url.contains("name=Radio%20Paradise"));
        assert!(url.contains("tag=chill%20out"));
        assert!(url.contains("countrycode=US"));
        assert!(url.contains("order=name"));
        // Name sorts A→Z; only numeric orders are reversed.
        assert!(url.contains("reverse=false"));
    }

    #[test]
    fn build_search_url_clamps_zero_limit_to_one() {
        let query = StationQuery {
            limit: 0,
            ..Default::default()
        };
        assert!(build_search_url(&query).contains("limit=1"));
    }

    #[test]
    fn top_click_and_top_vote_paths_hit_the_expected_endpoints() {
        assert_eq!(
            top_click_url(50),
            "/json/stations/topclick/50?hidebroken=true"
        );
        assert_eq!(
            top_vote_url(50),
            "/json/stations/topvote/50?hidebroken=true"
        );
        // Never request a zero-sized list.
        assert!(top_click_url(0).contains("/topclick/1?"));
    }

    #[test]
    fn stream_format_reads_icy_bitrate_and_content_type() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("content-type", "audio/mpeg".parse().unwrap());
        headers.insert("icy-br", "128".parse().unwrap());
        assert_eq!(
            StreamFormat::from_headers(&headers),
            StreamFormat {
                codec: "MP3".into(),
                bitrate_kbps: 128
            }
        );

        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("content-type", "audio/aacp; charset=x".parse().unwrap());
        let format = StreamFormat::from_headers(&headers);
        assert_eq!(format.codec, "AAC+");
        assert_eq!(format.bitrate_kbps, 0);
        assert!(!format.is_unknown());
    }

    #[test]
    fn stream_format_is_unknown_without_audio_headers() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("content-type", "text/html".parse().unwrap());
        assert!(StreamFormat::from_headers(&headers).is_unknown());
        assert_eq!(format_label("aac", 128), "AAC 128");
        assert_eq!(format_label("FLAC", 0), "FLAC");
        assert_eq!(format_label("", 96), "96");
        assert_eq!(format_label("", 0), "");
        assert_eq!(codec_from_content_type("audio/ogg"), "OGG");
        assert_eq!(codec_from_content_type("Audio/FLAC"), "FLAC");
    }
}
