// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Podcast feed fetching (via `feed-rs`) and the iTunes podcast directory
//! search used by the "Add podcast" search field, plus the blocking
//! subscribe / refresh / unsubscribe / download operations that combine them
//! with the [`OnlineStore`]. Network calls are async (so they run in the
//! browser too) and store access runs on the blocking pool; only
//! [`download_episode`] blocks and is native-only in practice.

use super::store::{Episode, FeedValidators, OnlineStore, Podcast};
use feed_rs::model::{Entry, Feed};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};

/// Podcast-level metadata extracted from a feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodcastMeta {
    pub title: String,
    pub description: String,
    pub image_url: String,
    pub author: String,
}

/// A single episode extracted from a feed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeMeta {
    pub guid: String,
    pub title: String,
    pub enclosure_url: String,
    pub mime: String,
    pub duration_secs: i64,
    pub pub_date: i64,
    pub description: String,
}

/// Cap on a fetched podcast feed body. Legitimate feeds (even
/// long-running shows with thousands of episodes) are well under this; a
/// hostile or broken server serving an unbounded body must not be read
/// into memory in full.
const MAX_FEED_RESPONSE_BYTES: u64 = 20 * 1024 * 1024;

/// Cap on the number of episodes kept from a single feed fetch, as a
/// second line of defense against a pathological feed with an enormous
/// entry count (bounding memory and the size of the follow-up DB upsert).
const MAX_EPISODES_PER_FEED: usize = 5_000;

/// A feed as fetched: its metadata, episodes and what to remember for the
/// next conditional request.
pub struct FetchedFeed {
    pub meta: PodcastMeta,
    pub episodes: Vec<EpisodeMeta>,
    pub validators: FeedValidators,
    /// The address the show announced it moved to (`itunes:new-feed-url`).
    pub new_feed_url: Option<String>,
}

/// The answer to a conditional feed request.
pub enum FeedFetch {
    /// The server confirmed our copy is current (HTTP 304).
    NotModified,
    Fresh(Box<FetchedFeed>),
}

/// Fetches and parses a feed unconditionally.
pub async fn fetch_feed(client: &reqwest::Client, feed_url: &str) -> Result<FetchedFeed, String> {
    match fetch_feed_conditional(client, feed_url, &FeedValidators::default()).await? {
        FeedFetch::Fresh(feed) => Ok(*feed),
        FeedFetch::NotModified => {
            Err("Feed server answered 304 to an unconditional request".into())
        }
    }
}

/// Fetches a feed, sending `validators` so an unchanged one costs no body.
pub async fn fetch_feed_conditional(
    client: &reqwest::Client,
    feed_url: &str,
    validators: &FeedValidators,
) -> Result<FeedFetch, String> {
    let mut request = client.get(feed_url).header(
        reqwest::header::ACCEPT,
        "application/rss+xml, application/atom+xml, application/xml;q=0.9, text/xml;q=0.8, */*;q=0.5",
    );
    if !validators.etag.is_empty() {
        request = request.header(reqwest::header::IF_NONE_MATCH, validators.etag.as_str());
    }
    if !validators.last_modified.is_empty() {
        request = request.header(
            reqwest::header::IF_MODIFIED_SINCE,
            validators.last_modified.as_str(),
        );
    }
    let response = request
        .send()
        .await
        .map_err(|e| super::request_error("Failed to fetch feed", feed_url, e))?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(FeedFetch::NotModified);
    }
    if !response.status().is_success() {
        return Err(format!("Failed to fetch feed: HTTP {}", response.status()));
    }
    let header = |name: reqwest::header::HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let validators = FeedValidators {
        etag: header(reqwest::header::ETAG),
        last_modified: header(reqwest::header::LAST_MODIFIED),
    };
    let bytes = super::read_capped_response(response, MAX_FEED_RESPONSE_BYTES).await?;
    let feed = parse_feed(&bytes)?;

    let meta = feed_to_podcast_meta(&feed);
    let episodes = feed
        .entries
        .iter()
        .filter_map(entry_to_episode_meta)
        .take(MAX_EPISODES_PER_FEED)
        .collect();
    let new_feed_url = announced_feed_url(&bytes).filter(|new| new != feed_url);
    Ok(FeedFetch::Fresh(Box::new(FetchedFeed {
        meta,
        episodes,
        validators,
        new_feed_url,
    })))
}

/// Parses a feed. An item with neither a `<guid>` nor a link is left without
/// an id: feed-rs would make up a random one on every parse, so each refresh
/// would list the episode again. [`resolve_guid`] keys it by its enclosure.
fn parse_feed(xml: &[u8]) -> Result<Feed, String> {
    feed_rs::parser::Builder::new()
        .id_generator(|links, title, _| {
            links.first().map_or_else(String::new, |link| {
                feed_rs::parser::generate_id_from_link_and_title(link, title)
            })
        })
        .build()
        .parse(xml)
        .map_err(|e| format!("Failed to parse feed: {e}"))
}

/// The `<itunes:new-feed-url>` a show uses to announce its move, if it names
/// an http(s) address. Only the head of the document is searched: the tag
/// belongs to the channel header.
fn announced_feed_url(xml: &[u8]) -> Option<String> {
    const TAG: &str = "<itunes:new-feed-url>";
    let head = String::from_utf8_lossy(&xml[..xml.len().min(64 * 1024)]);
    let lower = head.to_ascii_lowercase();
    let start = lower.find(TAG)? + TAG.len();
    let rest = head.get(start..)?.trim_start();
    // Feeds often wrap the address in CDATA.
    let url = match rest.strip_prefix("<![CDATA[") {
        Some(cdata) => cdata[..cdata.find("]]>")?].trim().to_owned(),
        // Outside CDATA the `&` between query parameters is escaped.
        None => rest[..rest.find('<')?].trim().replace("&amp;", "&"),
    };
    super::validate_http_url(&url).ok()?;
    Some(url)
}

/// Map a parsed [`Feed`] to podcast-level metadata.
pub fn feed_to_podcast_meta(feed: &Feed) -> PodcastMeta {
    PodcastMeta {
        title: feed
            .title
            .as_ref()
            .map(|t| t.content.clone())
            .unwrap_or_default(),
        description: feed
            .description
            .as_ref()
            .map(|t| t.content.clone())
            .unwrap_or_default(),
        image_url: feed
            .logo
            .as_ref()
            .map(|i| i.uri.clone())
            .or_else(|| feed.icon.as_ref().map(|i| i.uri.clone()))
            .unwrap_or_default(),
        author: feed
            .authors
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_default(),
    }
}

/// Locate the audio enclosure for an entry: first from a MediaRSS/itunes
/// `media:content` object (how feed-rs represents RSS2 `<enclosure>` and
/// `<itunes:duration>`), falling back to an Atom `<link rel="enclosure">`.
/// Returns `(url, mime, duration_secs)`.
fn find_enclosure(entry: &Entry) -> Option<(String, String, i64)> {
    // Feeds may list artwork or video as `media:content` before the audio:
    // take the first audio-looking item, then any non-image one.
    let mut fallback = None;
    for media in &entry.media {
        for content in &media.content {
            let Some(url) = &content.url else { continue };
            let mime = content
                .content_type
                .as_ref()
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            // `try_into` + clamp instead of a raw `as` cast: an
            // absurd/hostile `<itunes:duration>` value near u64::MAX
            // would otherwise wrap around to a negative duration.
            let duration = media
                .duration
                .map(|d| d.as_secs().try_into().unwrap_or(i64::MAX))
                .unwrap_or(0);
            let found = (url.to_string(), mime.clone(), duration);
            if mime.to_ascii_lowercase().starts_with("audio/") || has_audio_extension(url.as_str())
            {
                return Some(found);
            }
            if !mime.to_ascii_lowercase().starts_with("image/") && fallback.is_none() {
                fallback = Some(found);
            }
        }
    }
    fallback.or_else(|| {
        entry
            .links
            .iter()
            .find(|link| link.rel.as_deref() == Some("enclosure"))
            .map(|link| {
                (
                    link.href.clone(),
                    link.media_type.clone().unwrap_or_default(),
                    0,
                )
            })
    })
}

/// Extensions an episode file may be saved with (anything else becomes mp3,
/// so a hostile URL cannot pick `.exe` or a ten-kilobyte "extension").
const EPISODE_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "ogg", "oga", "opus", "flac", "wav", "mp4", "webm",
];

fn url_extension(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

fn has_audio_extension(url: &str) -> bool {
    url_extension(url).is_some_and(|e| EPISODE_EXTENSIONS.contains(&e.as_str()))
}

/// `entry.id` when present (the `<guid>`, or a hash of the item's link and
/// title), otherwise the enclosure URL (see [`parse_feed`]).
fn resolve_guid(entry_id: &str, enclosure_url: &str) -> String {
    if entry_id.is_empty() {
        enclosure_url.to_string()
    } else {
        entry_id.to_string()
    }
}

/// Map a feed [`Entry`] to episode metadata. Returns `None` when the entry
/// has no usable audio enclosure.
pub fn entry_to_episode_meta(entry: &Entry) -> Option<EpisodeMeta> {
    let (enclosure_url, mime, duration_secs) = find_enclosure(entry)?;
    if enclosure_url.is_empty() {
        return None;
    }
    let guid = resolve_guid(&entry.id, &enclosure_url);
    let title = entry
        .title
        .as_ref()
        .map(|t| t.content.clone())
        .unwrap_or_default();
    let description = entry
        .summary
        .as_ref()
        .map(|t| t.content.clone())
        .or_else(|| entry.content.as_ref().and_then(|c| c.body.clone()))
        .unwrap_or_default();
    let pub_date = entry
        .published
        .or(entry.updated)
        .map(|d| d.timestamp())
        .unwrap_or(0);

    Some(EpisodeMeta {
        guid,
        title,
        enclosure_url,
        mime,
        duration_secs,
        pub_date,
        description,
    })
}

/// A podcast directory search result from the iTunes Search API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodcastSearchResult {
    pub title: String,
    pub feed_url: String,
    pub image: String,
    pub author: String,
}

#[derive(Debug, Deserialize)]
struct ItunesResponse {
    #[serde(default)]
    results: Vec<ItunesResultRaw>,
}

#[derive(Debug, Deserialize)]
struct ItunesResultRaw {
    #[serde(default, rename = "collectionName")]
    collection_name: String,
    #[serde(default, rename = "feedUrl")]
    feed_url: Option<String>,
    #[serde(default, rename = "artworkUrl600")]
    artwork_url_600: Option<String>,
    #[serde(default, rename = "artworkUrl100")]
    artwork_url_100: Option<String>,
    #[serde(default, rename = "artistName")]
    artist_name: String,
}

/// Cap on the iTunes Search API JSON response.
const MAX_ITUNES_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// Search the iTunes podcast directory. Results without a `feedUrl` are
/// skipped since they can't be subscribed to.
pub async fn search_itunes(
    client: &reqwest::Client,
    query: &str,
) -> Result<Vec<PodcastSearchResult>, String> {
    let url = format!(
        "https://itunes.apple.com/search?media=podcast&term={}",
        urlencoding::encode(query)
    );
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| super::request_error("iTunes search failed", &url, e))?;
    if !response.status().is_success() {
        return Err(format!("iTunes search returned HTTP {}", response.status()));
    }
    let bytes = super::read_capped_response(response, MAX_ITUNES_RESPONSE_BYTES).await?;
    let body: ItunesResponse =
        serde_json::from_slice(&bytes).map_err(|e| format!("iTunes response parse failed: {e}"))?;
    Ok(map_itunes_results(body.results))
}

/// Searches the iTunes podcast directory with the shared HTTP client.
pub async fn search(query: &str) -> Result<Vec<PodcastSearchResult>, String> {
    search_itunes(crate::http::api(), query).await
}

/// Loads the subscribed podcasts from the online store. A store error is
/// logged and reads as "no podcasts" so a broken database never blocks the
/// page from rendering.
#[must_use]
pub fn load_subscriptions() -> Vec<Podcast> {
    OnlineStore::open_default()
        .and_then(|store| store.list_podcasts())
        .unwrap_or_else(|e| {
            tracing::warn!("list_podcasts failed: {e}");
            Vec::new()
        })
}

/// Loads a podcast's episodes from the online store; errors are logged and
/// read as "no episodes" (see [`load_subscriptions`]).
#[must_use]
pub fn load_episodes(podcast_id: i64) -> Vec<Episode> {
    OnlineStore::open_default()
        .and_then(|store| store.list_episodes(podcast_id))
        .unwrap_or_else(|e| {
            tracing::warn!("list_episodes failed: {e}");
            Vec::new()
        })
}

/// Persists an episode's playback position and, when `played` is given, its
/// played marker.
pub fn save_episode_position(
    episode_id: i64,
    position_ms: i64,
    played: Option<bool>,
) -> Result<(), String> {
    OnlineStore::open_default()
        .and_then(|store| store.save_episode_position(episode_id, position_ms, played))
}

/// Subscribes to the podcast at `feed_url`: fetches and parses the feed,
/// then upserts the show and its episodes into the online store. Returns
/// the show's title for the confirmation toast.
pub async fn subscribe(feed_url: &str) -> Result<String, String> {
    let feed = fetch_feed(crate::http::api(), feed_url).await?;
    let feed_url = feed_url.to_owned();
    OnlineStore::run(move |store| {
        let id = store.add_podcast(&feed_url, &feed.meta)?;
        store.upsert_episodes(id, &feed.episodes)?;
        store.touch_podcast_refresh(id, &feed.meta, crate::unix_now())?;
        store.set_feed_validators(id, &feed.validators)?;
        Ok(feed.meta.title)
    })
    .await
}

/// Feeds fetched at the same time by [`refresh`].
const REFRESH_CONCURRENCY: usize = 4;

/// Re-fetches a subscribed podcast's feed and updates its metadata and
/// episodes in the online store. A feed the server reports unchanged costs
/// no body and only moves the "last refreshed" time; a show that announces a
/// new address (`itunes:new-feed-url`) is moved to it.
pub async fn refresh(id: i64, feed_url: &str) -> Result<(), String> {
    // "Refresh all" starts every show at once: only a few feeds are fetched
    // and parsed at a time.
    static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(REFRESH_CONCURRENCY);
    let _permit = GATE.acquire().await.map_err(|e| e.to_string())?;
    let validators = OnlineStore::run(move |store| store.feed_validators(id))
        .await
        .unwrap_or_default();
    match fetch_feed_conditional(crate::http::api(), feed_url, &validators).await? {
        FeedFetch::NotModified => {
            OnlineStore::run(move |store| store.mark_podcast_checked(id, crate::unix_now())).await
        }
        FeedFetch::Fresh(feed) => {
            OnlineStore::run(move |store| {
                store.touch_podcast_refresh(id, &feed.meta, crate::unix_now())?;
                store.upsert_episodes(id, &feed.episodes)?;
                store.set_feed_validators(id, &feed.validators)?;
                if let Some(new_url) = &feed.new_feed_url
                    && let Err(e) = store.set_feed_url(id, new_url)
                {
                    tracing::warn!("Could not follow the feed's new address: {e}");
                }
                Ok(())
            })
            .await
        }
    }
}

/// Unsubscribes from a podcast: deletes its downloaded episode files, then
/// the podcast itself (its episodes cascade away in the store). Files in the
/// download directory are matched by episode id, so a transfer still in
/// flight (not yet recorded in the store) leaves nothing behind either; one
/// that finishes after the removal is deleted by [`download_episode`].
pub fn unsubscribe(id: i64) -> Result<(), String> {
    let store = OnlineStore::open_default()?;
    let episodes = store.list_episodes(id)?;
    for episode in &episodes {
        if !episode.downloaded_path.is_empty() {
            let _ = std::fs::remove_file(&episode.downloaded_path);
        }
    }
    store.remove_podcast(id)?;
    let ids: Vec<i64> = episodes.iter().map(|e| e.id).collect();
    remove_download_files(&crate::paths::data_dir().join("podcast_downloads"), &ids);
    Ok(())
}

/// Removes every `<episode id>.<ext>` file of `episode_ids` from `dir`.
fn remove_download_files(dir: &std::path::Path, episode_ids: &[i64]) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // `7.mp3` and `7.mp3.part` both belong to episode 7.
        let is_episode_file = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.split('.').next())
            .and_then(|s| s.parse::<i64>().ok())
            .is_some_and(|id| episode_ids.contains(&id));
        if is_episode_file {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Infers the file extension for a downloaded episode from its MIME type,
/// falling back to the enclosure URL's own extension, then `mp3`.
fn episode_file_extension(mime: &str, enclosure_url: &str) -> String {
    let essence = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let from_mime = match essence.as_str() {
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/mp4" | "audio/x-m4a" | "audio/m4a" => Some("m4a"),
        "audio/aac" | "audio/x-aac" => Some("aac"),
        "audio/ogg" => Some("ogg"),
        "audio/opus" => Some("opus"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        "audio/webm" | "video/webm" => Some("webm"),
        "video/mp4" => Some("mp4"),
        _ => None,
    };
    if let Some(ext) = from_mime {
        return ext.to_owned();
    }
    url_extension(enclosure_url)
        .filter(|e| EPISODE_EXTENSIONS.contains(&e.as_str()))
        .unwrap_or_else(|| "mp3".to_owned())
}

/// Downloads `url` into `part`, continuing a partial file from an earlier
/// attempt when the server supports `Range`.
fn download_to_part(
    url: &str,
    part: &std::path::Path,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    let request_error = |e: crate::http::Error| {
        DownloadError::Failed(format!("Download request error: {}", e.without_url()))
    };
    let mut have = std::fs::metadata(part).map_or(0, |m| m.len());
    let mut response = loop {
        let mut request = crate::http::blocking_download().get(url);
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let response = request.send().map_err(request_error)?;
        let status = response.status();
        if have > 0 && status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            // The partial file is not part of what the server has now.
            let _ = std::fs::remove_file(part);
            have = 0;
            continue;
        }
        let response = response.error_for_status().map_err(|e| {
            DownloadError::Failed(format!("Download response error: {}", e.without_url()))
        })?;
        // Only a 206 that continues exactly where the file ends is appended.
        let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT
            && content_range_start(&response) == Some(have);
        if have > 0 && !resumed {
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                // Some other range is only a piece of the file: ask again
                // for all of it.
                let _ = std::fs::remove_file(part);
                have = 0;
                continue;
            }
            // The server ignored the range: start over.
            have = 0;
        }
        break response;
    };
    let total = response
        .content_length()
        .filter(|&n| n > 0)
        .map(|n| n + have);
    let mut file = if have > 0 {
        std::fs::OpenOptions::new().append(true).open(part)
    } else {
        std::fs::File::create(part)
    }
    .map_err(|e| DownloadError::Failed(format!("Create download file error: {e}")))?;
    copy_with_progress(&mut response, &mut file, have, total, cancel, on_progress)?;
    file.sync_all()
        .map_err(|e| DownloadError::Failed(format!("Write download error: {e}")))
}

/// The first byte a `206` response's `Content-Range: bytes <start>-…` starts at.
fn content_range_start(response: &crate::http::blocking::Response) -> Option<u64> {
    let value = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    value
        .strip_prefix("bytes ")?
        .split(['-', '/'])
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Moves the finished `.part` file into place, and only then records the
/// path with `record` (so a failed rename can never leave the library
/// pointing at a file that does not exist). If nothing may refer to the file
/// any more (`record` returned `false` or failed), it is removed again.
fn finish_download(
    part: &std::path::Path,
    dest: &std::path::Path,
    record: impl FnOnce(&str) -> Result<bool, String>,
) -> Result<(), DownloadError> {
    if let Err(e) = std::fs::rename(part, dest) {
        let _ = std::fs::remove_file(part);
        return Err(DownloadError::Failed(format!(
            "Finalize download error: {e}"
        )));
    }
    match record(&dest.to_string_lossy()) {
        Ok(true) => Ok(()),
        Ok(false) => {
            // The show was unsubscribed mid-transfer: nothing refers to the file.
            let _ = std::fs::remove_file(dest);
            Err(DownloadError::Failed(
                "Download discarded: the episode is no longer subscribed".to_owned(),
            ))
        }
        Err(e) => {
            let _ = std::fs::remove_file(dest);
            Err(DownloadError::Failed(e))
        }
    }
}

/// Why [`download_episode`] did not produce a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    /// The caller's cancel flag was raised mid-transfer; the partial file is
    /// gone. (A transfer that *fails* keeps its partial file for resuming.)
    Cancelled,
    Failed(String),
}

/// Hard cap on one episode download (2 GiB).
const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Smallest number of bytes between two progress reports.
const PROGRESS_STEP_BYTES: u64 = 128 * 1024;

/// Downloads an episode's enclosure to `<data dir>/podcast_downloads` for
/// offline playback and records the resulting path in the online store. The
/// transfer goes to `<file>.part`, renamed into place only once complete, so a
/// failure or cancellation never touches an already downloaded file. `on_progress` gets
/// `(bytes received, total bytes if the server announced them)` after every
/// [`PROGRESS_STEP_BYTES`]; raising `cancel` stops the transfer at the next
/// chunk. Returns the downloaded file's path.
pub fn download_episode(
    episode: &Episode,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<String, DownloadError> {
    let dir = crate::paths::data_dir().join("podcast_downloads");
    std::fs::create_dir_all(&dir)
        .map_err(|e| DownloadError::Failed(format!("Create download dir error: {e}")))?;
    let ext = episode_file_extension(&episode.mime, &episode.enclosure_url);
    let dest = dir.join(format!("{}.{ext}", episode.id));
    let part = dir.join(format!("{}.{ext}.part", episode.id));

    let write_result = download_to_part(&episode.enclosure_url, &part, cancel, &mut on_progress);
    match write_result {
        Ok(()) => {}
        // A cancelled transfer leaves nothing behind; a failed one keeps its
        // `.part` so the next attempt resumes instead of starting over.
        Err(DownloadError::Cancelled) => {
            let _ = std::fs::remove_file(&part);
            return Err(DownloadError::Cancelled);
        }
        Err(e) => return Err(e),
    }

    let path = dest.to_string_lossy().into_owned();
    finish_download(&part, &dest, |path| {
        OnlineStore::open_default()
            .and_then(|store| store.set_episode_downloaded_path(episode.id, path))
    })
    .map(|()| path)
}

/// Copies `reader` to `writer` in chunks, reporting progress and honouring
/// `cancel` between chunks.
fn copy_with_progress(
    reader: &mut impl std::io::Read,
    writer: &mut impl std::io::Write,
    already: u64,
    total: Option<u64>,
    cancel: &AtomicBool,
    on_progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<(), DownloadError> {
    let mut buf = [0u8; 32 * 1024];
    let mut received = already;
    let mut reported = already;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| DownloadError::Failed(format!("Read download error: {e}")))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| DownloadError::Failed(format!("Write download error: {e}")))?;
        received += n as u64;
        if received > MAX_DOWNLOAD_BYTES {
            return Err(DownloadError::Failed(format!(
                "Download exceeded the {MAX_DOWNLOAD_BYTES} byte limit"
            )));
        }
        if received - reported >= PROGRESS_STEP_BYTES {
            reported = received;
            on_progress(received, total);
        }
    }
    on_progress(received, total.or(Some(received)));
    Ok(())
}

/// Deletes a downloaded episode file (if still present) and clears its
/// recorded path in the online store.
pub fn delete_download(episode_id: i64, path: &str) -> Result<(), String> {
    let _ = std::fs::remove_file(path);
    OnlineStore::open_default()?
        .set_episode_downloaded_path(episode_id, "")
        .map(|_| ())
}

fn map_itunes_results(results: Vec<ItunesResultRaw>) -> Vec<PodcastSearchResult> {
    results
        .into_iter()
        .filter_map(|r| {
            let feed_url = r.feed_url?;
            Some(PodcastSearchResult {
                title: r.collection_name,
                feed_url,
                image: r.artwork_url_600.or(r.artwork_url_100).unwrap_or_default(),
                author: r.artist_name,
            })
        })
        .collect()
}

/// Which of the two Podcasts tabs is shown. Kept in `AppModel` for the
/// session (not persisted to disk).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PodcastTab {
    #[default]
    Subscriptions,
    Discover,
}

/// Episode-list category filter, applied alongside the free-text filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EpisodeFilter {
    #[default]
    All,
    Unplayed,
    Downloaded,
}

impl Episode {
    /// Whether the episode passes the category filter and the free-text
    /// filter (case-insensitive match on title or description).
    #[must_use]
    pub fn matches(&self, filter: EpisodeFilter, text: &str) -> bool {
        let category_ok = match filter {
            EpisodeFilter::All => true,
            EpisodeFilter::Unplayed => !self.played,
            EpisodeFilter::Downloaded => !self.downloaded_path.is_empty(),
        };
        if !category_ok {
            return false;
        }
        let needle = text.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        self.search_key.contains(&needle)
    }

    /// Progress fraction (0.0-1.0) for the playback progress bar.
    /// Fully played episodes always report 1.0 regardless of the last saved
    /// position; an unknown/zero duration (missing feed metadata) always
    /// reports 0.0 rather than dividing by zero.
    #[must_use]
    pub fn progress_fraction(&self) -> f32 {
        if self.played {
            return 1.0;
        }
        if self.duration_secs <= 0 || self.position_ms <= 0 {
            return 0.0;
        }
        let duration_ms = self.duration_secs as f64 * 1000.0;
        ((self.position_ms as f64) / duration_ms).clamp(0.0, 1.0) as f32
    }

    /// Whether the episode has a meaningful saved position to resume from
    /// (partway through, not already marked played).
    #[must_use]
    pub fn should_show_resume(&self) -> bool {
        !self.played && self.position_ms > 0
    }

    /// `pub_date` (epoch seconds) as `YYYY-MM-DD`, or an empty string when unset.
    #[must_use]
    pub fn formatted_pub_date(&self) -> String {
        format_epoch_date(self.pub_date).unwrap_or_default()
    }
}

/// Pick the episode the hero's primary button acts on: the most recent
/// partly-played one ("Continue listening"), else the newest episode
/// ("Play latest").
#[must_use]
pub fn primary_episode(episodes: &[Episode]) -> Option<(&Episode, bool)> {
    episodes
        .iter()
        .find(|e| e.should_show_resume())
        .map(|e| (e, true))
        .or_else(|| episodes.first().map(|e| (e, false)))
}

/// How often a show publishes, derived from its episode dates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    Daily,
    TwiceWeekly,
    Weekly,
    Biweekly,
    Monthly,
}

/// How many of the newest episodes [`Cadence::from_pub_dates`] looks at.
pub const CADENCE_SAMPLE: usize = 12;

impl Cadence {
    /// The cadence of a show whose episodes were published at `pub_dates`
    /// (epoch seconds, any order, `0` = unknown and ignored): the median gap
    /// between the newest [`CADENCE_SAMPLE`] episodes, snapped to the
    /// nearest regular schedule. `None` with fewer than three dated
    /// episodes or an irregular schedule.
    #[must_use]
    pub fn from_pub_dates(pub_dates: &[i64]) -> Option<Self> {
        const DAY: f64 = 86_400.0;
        let mut dates: Vec<i64> = pub_dates.iter().copied().filter(|&d| d > 0).collect();
        dates.sort_unstable_by(|a, b| b.cmp(a));
        dates.truncate(CADENCE_SAMPLE);
        if dates.len() < 3 {
            return None;
        }
        let mut gaps: Vec<i64> = dates.windows(2).map(|w| w[0] - w[1]).collect();
        gaps.sort_unstable();
        let mid = gaps.len() / 2;
        let median = if gaps.len() % 2 == 1 {
            gaps[mid] as f64
        } else {
            (gaps[mid - 1] + gaps[mid]) as f64 / 2.0
        } / DAY;
        match median {
            d if d < 0.5 => None,
            d if d <= 1.5 => Some(Self::Daily),
            d if (2.0..=4.5).contains(&d) => Some(Self::TwiceWeekly),
            d if (5.5..=9.0).contains(&d) => Some(Self::Weekly),
            d if (11.0..=17.0).contains(&d) => Some(Self::Biweekly),
            d if (26.0..=35.0).contains(&d) => Some(Self::Monthly),
            _ => None,
        }
    }
}

/// A subscribed show's `last_refreshed` (epoch seconds), formatted as a
/// localized "Updated <date>" caption, or "Never updated" when it hasn't
/// been refreshed yet.
#[must_use]
pub fn format_last_refreshed(epoch_secs: i64) -> String {
    match format_epoch_date(epoch_secs) {
        Some(date) => crate::fl!("podcast-updated-at", when = date),
        None => crate::fl!("podcast-never-updated"),
    }
}

/// Epoch seconds to `YYYY-MM-DD`; `None` for a non-positive/unset epoch.
fn format_epoch_date(epoch_secs: i64) -> Option<String> {
    if epoch_secs <= 0 {
        return None;
    }
    chrono::DateTime::from_timestamp(epoch_secs, 0).map(|dt| dt.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every request on a local port with `handler(request head)`.
    fn serve(handler: impl Fn(&str) -> Vec<u8> + Send + 'static) -> u16 {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let _ = stream.write_all(&handler(&String::from_utf8_lossy(&head)));
            }
        });
        port
    }

    #[cfg(not(target_arch = "wasm32"))]
    const FEED: &str = r#"<?xml version="1.0"?><rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
        <channel><title>S</title><itunes:new-feed-url><![CDATA[https://new.example/rss]]></itunes:new-feed-url>
        <item><title>E</title><guid>g</guid><enclosure url="https://h/e.mp3" type="audio/mpeg" length="1"/></item>
        </channel></rss>"#;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_unchanged_feed_is_answered_with_304_and_costs_no_parse() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let port = serve(|head| {
            if head.to_ascii_lowercase().contains("if-none-match: \"v1\"") {
                b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_vec()
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nLast-Modified: Wed, 01 Jan 2025 00:00:00 GMT\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{FEED}",
                    FEED.len()
                )
                .into_bytes()
            }
        });
        let url = format!("http://127.0.0.1:{port}/rss");
        let client = reqwest::Client::new();
        let first = runtime
            .block_on(fetch_feed_conditional(
                &client,
                &url,
                &FeedValidators::default(),
            ))
            .unwrap();
        let FeedFetch::Fresh(feed) = first else {
            panic!("the first fetch must return the feed");
        };
        assert_eq!(feed.validators.etag, "\"v1\"");
        assert_eq!(
            feed.validators.last_modified,
            "Wed, 01 Jan 2025 00:00:00 GMT"
        );
        assert_eq!(feed.episodes.len(), 1);
        assert_eq!(
            feed.new_feed_url.as_deref(),
            Some("https://new.example/rss")
        );

        let second = runtime
            .block_on(fetch_feed_conditional(&client, &url, &feed.validators))
            .unwrap();
        assert!(matches!(second, FeedFetch::NotModified));
    }

    #[test]
    fn only_an_http_new_feed_url_in_the_header_is_followed() {
        assert_eq!(
            announced_feed_url(b"<itunes:new-feed-url> http://a.example/f </itunes:new-feed-url>"),
            Some("http://a.example/f".to_owned())
        );
        assert_eq!(
            announced_feed_url(b"<itunes:new-feed-url>file:///etc/passwd</itunes:new-feed-url>"),
            None
        );
        assert_eq!(
            announced_feed_url(
                b"<itunes:new-feed-url>http://a.example/f?a=1&amp;b=2</itunes:new-feed-url>"
            ),
            Some("http://a.example/f?a=1&b=2".to_owned())
        );
        assert_eq!(announced_feed_url(b"<rss></rss>"), None);
    }

    #[test]
    fn a_partial_download_resumes_with_a_range_request() {
        let body: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let served = body.clone();
        let port = serve(move |head| {
            let range = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("range: bytes=")
                        .map(str::to_owned)
                })
                .and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
            let mut out = match range {
                Some(from) => format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    served.len() - 1,
                    served.len(),
                    served.len() - from
                )
                .into_bytes(),
                None => format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    served.len()
                )
                .into_bytes(),
            };
            out.extend_from_slice(&served[range.unwrap_or(0)..]);
            out
        });
        let dir = std::env::temp_dir().join(format!("aulos-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("1.mp3.part");
        std::fs::write(&part, &body[..2000]).unwrap();
        let cancel = AtomicBool::new(false);
        let mut last = (0, None);
        download_to_part(
            &format!("http://127.0.0.1:{port}/e.mp3"),
            &part,
            &cancel,
            &mut |got, total| last = (got, total),
        )
        .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        assert_eq!(last, (5000, Some(5000)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_partial_answer_for_another_range_is_not_taken_for_the_whole_file() {
        let body: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
        let served = body.clone();
        let port = serve(move |head| {
            let (status, sent) = if head.to_ascii_lowercase().contains("range: bytes=") {
                (
                    "206 Partial Content\r\nContent-Range: bytes 0-9/5000",
                    &served[..10],
                )
            } else {
                ("200 OK", &served[..])
            };
            let mut out = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                sent.len()
            )
            .into_bytes();
            out.extend_from_slice(sent);
            out
        });
        let dir = std::env::temp_dir().join(format!("aulos-misrange-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("1.mp3.part");
        std::fs::write(&part, &body[..2000]).unwrap();
        let cancel = AtomicBool::new(false);
        download_to_part(
            &format!("http://127.0.0.1:{port}/e.mp3"),
            &part,
            &cancel,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(&part).unwrap(), body);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn episode_extensions_are_whitelisted() {
        assert_eq!(episode_file_extension("audio/mpeg; charset=x", "u"), "mp3");
        assert_eq!(episode_file_extension("AUDIO/X-M4A", "u"), "m4a");
        assert_eq!(
            episode_file_extension("", "https://h/a/ep.OPUS?x=1"),
            "opus"
        );
        assert_eq!(episode_file_extension("", "https://h/a/setup.exe"), "mp3");
        assert_eq!(
            episode_file_extension("", "https://h/a/ep.mp3:stream"),
            "mp3"
        );
        assert_eq!(episode_file_extension("", "https://h/a/noext"), "mp3");
    }

    #[test]
    fn the_audio_enclosure_wins_over_artwork_and_other_media() {
        let feed = feed_rs::parser::parse(
            br#"<?xml version="1.0"?><rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/">
            <channel><title>S</title><item><title>E</title><guid>g</guid>
            <media:content url="https://h/cover.jpg" type="image/jpeg"/>
            <media:content url="https://h/ep.mp3" type="audio/mpeg"/>
            </item></channel></rss>"#
                .as_slice(),
        )
        .unwrap();
        let (url, mime, _) = find_enclosure(&feed.entries[0]).unwrap();
        assert_eq!(url, "https://h/ep.mp3");
        assert_eq!(mime, "audio/mpeg");
    }

    #[test]
    fn a_failed_rename_leaves_no_recorded_path() {
        let dir = std::env::temp_dir().join(format!("aulos-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut recorded = false;
        // The part file does not exist, so the rename fails.
        let result = finish_download(&dir.join("1.mp3.part"), &dir.join("1.mp3"), |_| {
            recorded = true;
            Ok(true)
        });
        assert!(result.is_err());
        assert!(
            !recorded,
            "the path must not be recorded before the file is in place"
        );

        // An unsubscribed show: the moved file is removed again.
        std::fs::write(dir.join("2.mp3.part"), b"x").unwrap();
        let result = finish_download(&dir.join("2.mp3.part"), &dir.join("2.mp3"), |_| Ok(false));
        assert!(result.is_err());
        assert!(!dir.join("2.mp3").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ep(
        played: bool,
        position_ms: i64,
        duration_secs: i64,
        downloaded_path: &str,
        title: &str,
        description: &str,
    ) -> Episode {
        Episode {
            id: 1,
            podcast_id: 1,
            guid: "guid".to_string(),
            title: title.to_string(),
            enclosure_url: String::new(),
            mime: String::new(),
            duration_secs,
            pub_date: 0,
            description: description.to_string(),
            position_ms,
            played,
            downloaded_path: downloaded_path.to_string(),
            search_key: format!("{title}\n{description}").to_lowercase(),
        }
    }

    #[test]
    fn progress_fraction_is_zero_for_untouched_episode() {
        assert_eq!(ep(false, 0, 600, "", "t", "").progress_fraction(), 0.0);
    }

    #[test]
    fn progress_fraction_reflects_partial_position() {
        let e = ep(false, 150_000, 600, "", "t", ""); // 150s of 600s = 25%
        assert!((e.progress_fraction() - 0.25).abs() < 0.001);
    }

    #[test]
    fn progress_fraction_clamps_when_position_exceeds_duration() {
        let e = ep(false, 900_000, 600, "", "t", "");
        assert_eq!(e.progress_fraction(), 1.0);
    }

    #[test]
    fn progress_fraction_is_one_when_marked_played_even_with_no_position() {
        assert_eq!(ep(true, 0, 600, "", "t", "").progress_fraction(), 1.0);
    }

    #[test]
    fn progress_fraction_is_zero_for_unknown_duration() {
        assert_eq!(ep(false, 1000, 0, "", "t", "").progress_fraction(), 0.0);
    }

    #[test]
    fn should_show_resume_true_only_when_partway_and_not_played() {
        assert!(ep(false, 1000, 600, "", "t", "").should_show_resume());
        assert!(!ep(true, 1000, 600, "", "t", "").should_show_resume());
        assert!(!ep(false, 0, 600, "", "t", "").should_show_resume());
    }

    #[test]
    fn matches_filters_by_category() {
        let unplayed = ep(false, 0, 600, "", "Title", "desc");
        let played = ep(true, 0, 600, "", "Title", "desc");
        let downloaded = ep(false, 0, 600, "/tmp/x.mp3", "Title", "desc");
        assert!(unplayed.matches(EpisodeFilter::All, ""));
        assert!(unplayed.matches(EpisodeFilter::Unplayed, ""));
        assert!(!played.matches(EpisodeFilter::Unplayed, ""));
        assert!(downloaded.matches(EpisodeFilter::Downloaded, ""));
        assert!(!unplayed.matches(EpisodeFilter::Downloaded, ""));
    }

    #[test]
    fn matches_filters_by_text_case_insensitively() {
        let e = ep(false, 0, 600, "", "Rust Talk Show", "About programming");
        assert!(e.matches(EpisodeFilter::All, "rust"));
        assert!(e.matches(EpisodeFilter::All, "PROGRAMMING"));
        assert!(!e.matches(EpisodeFilter::All, "python"));
    }

    #[test]
    fn matches_combines_category_and_text_filters() {
        let played_match = ep(true, 0, 600, "", "Rust Talk", "");
        assert!(!played_match.matches(EpisodeFilter::Unplayed, "rust"));
    }

    #[test]
    fn formatted_pub_date_formats_epoch_seconds_or_empty() {
        let mut e = ep(false, 0, 600, "", "t", "");
        e.pub_date = 1704067200;
        assert_eq!(e.formatted_pub_date(), "2024-01-01");
        e.pub_date = 0;
        assert_eq!(e.formatted_pub_date(), "");
        e.pub_date = -10;
        assert_eq!(e.formatted_pub_date(), "");
    }

    #[test]
    fn format_epoch_date_reports_none_when_unset_or_negative() {
        assert_eq!(format_epoch_date(0), None);
        assert_eq!(format_epoch_date(-5), None);
        assert_eq!(
            format_epoch_date(1704067200),
            Some("2024-01-01".to_string())
        );
    }

    const FEED_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd">
  <channel>
    <title>Test Podcast</title>
    <description>A show about tests</description>
    <image><url>https://example.com/art.png</url></image>
    <itunes:author>Test Author</itunes:author>
    <item>
      <title>Episode One</title>
      <guid>ep-1-guid</guid>
      <pubDate>Mon, 01 Jan 2024 00:00:00 GMT</pubDate>
      <description>First episode</description>
      <enclosure url="https://example.com/ep1.mp3" type="audio/mpeg" length="123456" />
      <itunes:duration>01:02:03</itunes:duration>
    </item>
    <item>
      <title>Episode Two (no guid)</title>
      <pubDate>Tue, 02 Jan 2024 00:00:00 GMT</pubDate>
      <enclosure url="https://example.com/ep2.mp3" type="audio/mpeg" length="654321" />
    </item>
  </channel>
</rss>"#;

    #[test]
    fn feed_metadata_maps_title_description_image_and_author() {
        let feed = feed_rs::parser::parse(FEED_XML.as_bytes()).unwrap();
        let meta = feed_to_podcast_meta(&feed);
        assert_eq!(meta.title, "Test Podcast");
        assert_eq!(meta.description, "A show about tests");
        assert_eq!(meta.image_url, "https://example.com/art.png");
        assert_eq!(meta.author, "Test Author");
    }

    #[test]
    fn entry_maps_enclosure_guid_and_itunes_duration() {
        let feed = feed_rs::parser::parse(FEED_XML.as_bytes()).unwrap();
        let ep = entry_to_episode_meta(&feed.entries[0]).expect("enclosure present");
        assert_eq!(ep.guid, "ep-1-guid");
        assert_eq!(ep.title, "Episode One");
        assert_eq!(ep.enclosure_url, "https://example.com/ep1.mp3");
        assert_eq!(ep.mime, "audio/mpeg");
        // 01:02:03 -> 3723 seconds.
        assert_eq!(ep.duration_secs, 3723);
        assert_eq!(ep.pub_date, 1704067200);
        assert_eq!(ep.description, "First episode");
    }

    #[test]
    fn resolve_guid_falls_back_to_enclosure_url_when_id_is_empty() {
        assert_eq!(
            resolve_guid("", "https://example.com/ep2.mp3"),
            "https://example.com/ep2.mp3"
        );
        assert_eq!(
            resolve_guid("ep-1-guid", "https://example.com/ep1.mp3"),
            "ep-1-guid"
        );
    }

    #[test]
    fn an_item_without_guid_or_link_is_keyed_by_its_enclosure() {
        // The same key on every refresh, so the episode is listed once.
        let feed = parse_feed(FEED_XML.as_bytes()).unwrap();
        let ep = entry_to_episode_meta(&feed.entries[1]).expect("enclosure present");
        assert_eq!(ep.guid, "https://example.com/ep2.mp3");
        assert_eq!(ep.duration_secs, 0);
    }

    #[test]
    fn episode_extension_prefers_mime_then_url_then_mp3() {
        assert_eq!(
            episode_file_extension("audio/x-m4a", "https://x/a.mp3"),
            "m4a"
        );
        assert_eq!(
            episode_file_extension("application/octet-stream", "https://x/a.ogg?token=1#t"),
            "ogg"
        );
        assert_eq!(episode_file_extension("", "https://x/stream"), "mp3");
    }

    #[test]
    fn itunes_results_without_feed_url_are_skipped() {
        const BODY: &str = r#"{
            "resultCount": 2,
            "results": [
                {"collectionName": "Has Feed", "feedUrl": "https://feed.example/rss",
                 "artworkUrl600": "https://example.com/600.png", "artistName": "Alice"},
                {"collectionName": "No Feed", "artistName": "Bob"}
            ]
        }"#;
        let parsed: ItunesResponse = serde_json::from_str(BODY).unwrap();
        let results = map_itunes_results(parsed.results);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].title, "Has Feed");
        assert_eq!(results[0].feed_url, "https://feed.example/rss");
        assert_eq!(results[0].image, "https://example.com/600.png");
        assert_eq!(results[0].author, "Alice");
    }

    fn dates_every(days: f64, n: usize) -> Vec<i64> {
        (0..n)
            .map(|i| 1_700_000_000 + (i as f64 * days * 86_400.0) as i64)
            .collect()
    }

    #[test]
    fn cadence_snaps_to_regular_schedules() {
        assert_eq!(
            Cadence::from_pub_dates(&dates_every(1.0, 10)),
            Some(Cadence::Daily)
        );
        assert_eq!(
            Cadence::from_pub_dates(&dates_every(3.5, 10)),
            Some(Cadence::TwiceWeekly)
        );
        assert_eq!(
            Cadence::from_pub_dates(&dates_every(7.0, 10)),
            Some(Cadence::Weekly)
        );
        assert_eq!(
            Cadence::from_pub_dates(&dates_every(14.0, 6)),
            Some(Cadence::Biweekly)
        );
        assert_eq!(
            Cadence::from_pub_dates(&dates_every(30.0, 6)),
            Some(Cadence::Monthly)
        );
    }

    #[test]
    fn cadence_tolerates_a_missed_week_and_any_order() {
        // Weekly with one skipped week: the median gap is still seven days.
        let mut dates = dates_every(7.0, 8);
        dates.remove(3);
        dates.reverse();
        assert_eq!(Cadence::from_pub_dates(&dates), Some(Cadence::Weekly));
    }

    #[test]
    fn cadence_needs_enough_dated_regular_episodes() {
        assert_eq!(Cadence::from_pub_dates(&dates_every(7.0, 2)), None);
        assert_eq!(Cadence::from_pub_dates(&[0, 0, 0, 0]), None);
        assert_eq!(Cadence::from_pub_dates(&dates_every(60.0, 6)), None);
    }

    #[test]
    fn cadence_only_samples_the_newest_episodes() {
        // Old monthly archive, recent weekly releases.
        let mut dates = dates_every(30.0, 20);
        let newest = dates[19];
        dates.extend((1..=12).map(|i| newest + i * 7 * 86_400));
        assert_eq!(Cadence::from_pub_dates(&dates), Some(Cadence::Weekly));
    }

    #[test]
    fn copy_reports_progress_and_honours_cancel() {
        let data = vec![7u8; 300 * 1024];
        let mut out = Vec::new();
        let mut seen = Vec::new();
        let cancel = AtomicBool::new(false);
        copy_with_progress(
            &mut &data[..],
            &mut out,
            0,
            Some(data.len() as u64),
            &cancel,
            &mut |got, total| seen.push((got, total)),
        )
        .unwrap();
        assert_eq!(out.len(), data.len());
        let last = *seen.last().unwrap();
        assert_eq!(last, (data.len() as u64, Some(data.len() as u64)));
        assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0));

        cancel.store(true, Ordering::Relaxed);
        let result = copy_with_progress(
            &mut &data[..],
            &mut Vec::new(),
            0,
            None,
            &cancel,
            &mut |_, _| {},
        );
        assert_eq!(result, Err(DownloadError::Cancelled));
    }

    #[test]
    fn unsubscribe_cleanup_removes_only_the_shows_episode_files() {
        let dir = std::env::temp_dir().join(format!("aulos-dl-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["1.mp3", "2.m4a", "3.mp3", "notes.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        remove_download_files(&dir, &[1, 2]);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, ["3.mp3", "notes.txt"]);
    }
}
