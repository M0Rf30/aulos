// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The listen sources of a history import: ListenBrainz and Last.fm / Libre.fm.

#[allow(clippy::wildcard_imports)]
use super::*;
use tagcore::scrobble::Failure;
use tagcore::scrobble::audioscrobbler as shared;
use tagcore::scrobble::listenbrainz as lb;

// ---------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------

/// A paged, newest-first stream of listens.
pub trait ListenSource {
    /// Total number of listens, if the service can tell cheaply.
    fn total(&mut self, _cancel: &AtomicBool) -> Option<u64> {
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
    /// The listen count, once asked for.
    total: Option<Option<u64>>,
}

impl ListenBrainzSource {
    pub fn new(base_url: &str, user: &str, token: Option<String>) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            user: user.to_string(),
            token: token.filter(|t| !t.is_empty()),
            max_ts: None,
            done: false,
            total: None,
        }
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
            let body = crate::online::read_capped_text(resp, LB_MAX_BYTES)?;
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

impl ListenSource for ListenBrainzSource {
    fn total(&mut self, cancel: &AtomicBool) -> Option<u64> {
        if let Some(total) = self.total {
            return total;
        }
        let url = lb::user_url(&self.base_url, &self.user, "listen-count");
        let total = self
            .get(&url, cancel)
            .ok()
            .and_then(|v| lb::parse_listen_count(&v));
        // Asked once: a server without this endpoint would cost the retries
        // again after every page.
        self.total = Some(total);
        total
    }

    fn next_page(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
        if self.done {
            return Ok(None);
        }
        let url = lb::listens_url(&self.base_url, &self.user, LB_PAGE_SIZE, self.max_ts);
        let v = self.get(&url, cancel)?;
        let (listens, oldest, user_oldest) = lb::parse_listens(&v);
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
        let url = shared::recent_tracks_url(
            self.endpoint.url,
            &self.api_key,
            &self.user,
            self.page,
            LASTFM_PAGE_SIZE,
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
            match shared::parse_response(status, &body) {
                Ok(v) => return Ok(v),
                Err(Failure::Transient(m)) => {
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

impl ListenSource for AudioscrobblerSource {
    fn total(&mut self, _cancel: &AtomicBool) -> Option<u64> {
        // Learned from the first page; the driver asks again afterwards.
        self.total
    }

    fn next_page(&mut self, cancel: &AtomicBool) -> Result<Option<Vec<Listen>>, String> {
        if self.total_pages.is_some_and(|n| self.page > n) {
            return Ok(None);
        }
        let v = self.fetch(cancel)?;
        let (listens, total_pages, total) = shared::parse_recent_tracks(&v);
        self.total_pages = Some(total_pages);
        self.total = total;
        self.page += 1;
        Ok(Some(listens))
    }
}
