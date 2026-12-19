// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The listen sources of a history import: ListenBrainz and Last.fm / Libre.fm.

#[allow(clippy::wildcard_imports)]
use super::*;

// ---------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------

/// A paged, newest-first stream of listens.
pub trait ListenSource {
    /// Total number of listens, if the service can tell cheaply.
    fn total(&mut self) -> Option<u64> {
        None
    }

    /// Next page, or `None` once the history is exhausted.
    fn next_page(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<Listen>>, String>;
}

/// Sleep `d`, waking early when `cancel` is set. Returns `false` if
/// cancelled.
pub(super) fn sleep_cancellable(d: Duration, cancel: &AtomicBool) -> bool {
    let step = Duration::from_millis(100);
    let mut left = d;
    while !left.is_zero() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let nap = left.min(step);
        crate::online::block_for(nap);
        left -= nap;
    }
    !cancel.load(Ordering::Relaxed)
}

/// How long to wait before the next ListenBrainz request, from the
/// `X-RateLimit-Remaining` / `X-RateLimit-Reset-In` headers: nothing while
/// requests remain, the reset time once the budget is used up.
pub fn rate_limit_delay(remaining: Option<i64>, reset_in: Option<u64>) -> Option<Duration> {
    match (remaining, reset_in) {
        (Some(r), Some(reset)) if r <= 1 => {
            Some(Duration::from_secs(reset.saturating_add(1)).min(MAX_RATE_WAIT))
        }
        _ => None,
    }
}

pub(super) fn header_num<T: std::str::FromStr>(
    resp: &crate::http::blocking::Response,
    name: &str,
) -> Option<T> {
    resp.headers().get(name)?.to_str().ok()?.trim().parse().ok()
}

/// ListenBrainz listens of one user.
pub struct ListenBrainzSource {
    base_url: String,
    user: String,
    token: Option<String>,
    /// `listened_at` upper bound (exclusive) of the next page.
    max_ts: Option<i64>,
    done: bool,
}

impl ListenBrainzSource {
    pub fn new(base_url: &str, user: &str, token: Option<String>) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            user: user.to_string(),
            token: token.filter(|t| !t.is_empty()),
            max_ts: None,
            done: false,
        }
    }

    fn user_url(&self, suffix: &str) -> String {
        format!(
            "{}/1/user/{}/{suffix}",
            self.base_url,
            urlencoding::encode(&self.user)
        )
    }

    /// GET with retries, honouring `Retry`/rate-limit headers.
    fn get(&self, url: &str, cancel: &AtomicBool) -> Result<Value, String> {
        let mut last_error = String::from("request failed");
        for attempt in 0..MAX_ATTEMPTS {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let mut req = crate::http::blocking_service().get(url);
            if let Some(t) = &self.token {
                req = req.header("Authorization", format!("Token {t}"));
            }
            let resp = match req.send() {
                Ok(r) => r,
                Err(e) => {
                    last_error = net_error(e).to_string();
                    if !sleep_cancellable(Duration::from_secs(2 * u64::from(attempt + 1)), cancel) {
                        return Err("cancelled".into());
                    }
                    continue;
                }
            };
            let status = resp.status().as_u16();
            let delay = rate_limit_delay(
                header_num(&resp, "X-RateLimit-Remaining"),
                header_num(&resp, "X-RateLimit-Reset-In"),
            );
            let reset_in: Option<u64> = header_num(&resp, "X-RateLimit-Reset-In");
            let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)?;
            match status {
                200 => {
                    let v = serde_json::from_str(&body)
                        .map_err(|_| "unexpected response from ListenBrainz".to_string())?;
                    if let Some(d) = delay {
                        sleep_cancellable(d, cancel);
                    }
                    return Ok(v);
                }
                404 => return Err(format!("ListenBrainz user '{}' not found", self.user)),
                401 | 403 => return Err("ListenBrainz refused the request (token?)".into()),
                429 => {
                    last_error = "rate limited by ListenBrainz".into();
                    let wait = Duration::from_secs(reset_in.unwrap_or(5).saturating_add(1))
                        .min(MAX_RATE_WAIT);
                    if !sleep_cancellable(wait, cancel) {
                        return Err("cancelled".into());
                    }
                }
                _ => {
                    last_error = format!("ListenBrainz HTTP {status}");
                    if !sleep_cancellable(Duration::from_secs(2 * u64::from(attempt + 1)), cancel) {
                        return Err("cancelled".into());
                    }
                }
            }
        }
        Err(last_error)
    }
}

/// Listens of a `GET /1/user/{user}/listens` response, plus the oldest
/// `listened_at` seen and the user's overall oldest listen (when given).
pub fn parse_lb_listens(v: &Value) -> (Vec<Listen>, Option<i64>, Option<i64>) {
    let payload = v.get("payload");
    let mut oldest: Option<i64> = None;
    let mut listens = Vec::new();
    if let Some(items) = payload
        .and_then(|p| p.get("listens"))
        .and_then(Value::as_array)
    {
        for item in items {
            let Some(ts) = item.get("listened_at").and_then(Value::as_i64) else {
                continue;
            };
            oldest = Some(oldest.map_or(ts, |o| o.min(ts)));
            let meta = item.get("track_metadata");
            let text = |key: &str| {
                meta.and_then(|m| m.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            let (artist, title) = (text("artist_name"), text("track_name"));
            if artist.is_empty() || title.is_empty() {
                continue;
            }
            listens.push(Listen {
                artist,
                title,
                album: text("release_name"),
                timestamp: ts,
            });
        }
    }
    let user_oldest = payload
        .and_then(|p| p.get("oldest_listen_ts"))
        .and_then(Value::as_i64);
    (listens, oldest, user_oldest)
}

impl ListenSource for ListenBrainzSource {
    fn total(&mut self) -> Option<u64> {
        let cancel = AtomicBool::new(false);
        let v = self.get(&self.user_url("listen-count"), &cancel).ok()?;
        v.get("payload")?.get("count")?.as_u64()
    }

    fn next_page(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
        if self.done {
            return Ok(None);
        }
        let mut query = format!("count={LB_PAGE_SIZE}");
        if let Some(ts) = self.max_ts {
            query.push_str(&format!("&max_ts={ts}"));
        }
        let v = self.get(&self.user_url(&format!("listens?{query}")), cancel)?;
        let (listens, oldest, user_oldest) = parse_lb_listens(&v);
        match oldest {
            None => {
                self.done = true;
                return Ok(None);
            }
            Some(o) => {
                // `max_ts` is exclusive: the next page starts below `o`.
                if self.max_ts.is_some_and(|m| o >= m) || user_oldest.is_some_and(|u| o <= u) {
                    self.done = true;
                }
                self.max_ts = Some(o);
            }
        }
        Ok(Some(listens))
    }
}

/// `user.getRecentTracks` of a Last.fm-compatible service.
pub struct AudioscrobblerSource {
    endpoint: Endpoint,
    api_key: String,
    user: String,
    /// Next page to fetch (1-based).
    page: u32,
    total_pages: Option<u32>,
    total: Option<u64>,
    first_request: bool,
}

impl AudioscrobblerSource {
    pub fn new(endpoint: Endpoint, api_key: &str, user: &str) -> Self {
        Self {
            endpoint,
            api_key: api_key.to_string(),
            user: user.to_string(),
            page: 1,
            total_pages: None,
            total: None,
            first_request: true,
        }
    }

    fn fetch(&mut self, cancel: &AtomicBool) -> Result<Value, String> {
        let url = format!(
            "{}?{}",
            self.endpoint.url,
            encode_form(&[
                ("method".to_string(), "user.getRecentTracks".to_string()),
                ("user".to_string(), self.user.clone()),
                ("api_key".to_string(), self.api_key.clone()),
                ("format".to_string(), "json".to_string()),
                ("limit".to_string(), LASTFM_PAGE_SIZE.to_string()),
                ("page".to_string(), self.page.to_string()),
            ])
        );
        let mut last_error = String::from("request failed");
        for attempt in 0..MAX_ATTEMPTS {
            if !self.first_request && !sleep_cancellable(LASTFM_PACE, cancel) {
                return Err("cancelled".into());
            }
            self.first_request = false;
            let resp = match crate::http::blocking_service().get(&url).send() {
                Ok(r) => r,
                Err(e) => {
                    last_error = net_error(e).to_string();
                    if !sleep_cancellable(Duration::from_secs(2 * u64::from(attempt + 1)), cancel) {
                        return Err("cancelled".into());
                    }
                    continue;
                }
            };
            let status = resp.status().as_u16();
            let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)?;
            match audioscrobbler::parse_response(status, &body) {
                Ok(v) => return Ok(v),
                Err(ScrobbleError::Transient(m)) => {
                    last_error = m;
                    if !sleep_cancellable(Duration::from_secs(2 * u64::from(attempt + 1)), cancel) {
                        return Err("cancelled".into());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(last_error)
    }
}

/// Listens, total page count and total listen count of a
/// `user.getRecentTracks` response. The "now playing" entry (no date) is
/// skipped; a single-track page arrives as a bare object.
pub fn parse_recent_tracks(v: &Value) -> (Vec<Listen>, u32, Option<u64>) {
    let recent = v.get("recenttracks");
    let attr = recent.and_then(|r| r.get("@attr"));
    let num = |key: &str| -> Option<u64> {
        let n = attr?.get(key)?;
        n.as_u64().or_else(|| n.as_str()?.parse().ok())
    };
    let total_pages = num("totalPages").unwrap_or(1) as u32;
    let total = num("total");
    let tracks = match recent.and_then(|r| r.get("track")) {
        Some(Value::Array(a)) => a.clone(),
        Some(o @ Value::Object(_)) => vec![o.clone()],
        _ => Vec::new(),
    };
    let text = |v: Option<&Value>| -> String {
        v.and_then(|x| x.get("#text").or_else(|| x.get("name")))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let listens = tracks
        .iter()
        .filter_map(|t| {
            let ts = t
                .get("date")
                .and_then(|d| d.get("uts"))
                .and_then(|u| u.as_i64().or_else(|| u.as_str()?.parse().ok()))?;
            let title = t.get("name")?.as_str()?.to_string();
            let artist = text(t.get("artist"));
            (!artist.is_empty() && !title.is_empty()).then(|| Listen {
                artist,
                title,
                album: text(t.get("album")),
                timestamp: ts,
            })
        })
        .collect();
    (listens, total_pages, total)
}

impl ListenSource for AudioscrobblerSource {
    fn total(&mut self) -> Option<u64> {
        // Learned from the first page; the driver asks again afterwards.
        self.total
    }

    fn next_page(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
        if self.total_pages.is_some_and(|n| self.page > n) {
            return Ok(None);
        }
        let v = self.fetch(cancel)?;
        let (listens, total_pages, total) = parse_recent_tracks(&v);
        self.total_pages = Some(total_pages);
        self.total = total;
        self.page += 1;
        Ok(Some(listens))
    }
}
