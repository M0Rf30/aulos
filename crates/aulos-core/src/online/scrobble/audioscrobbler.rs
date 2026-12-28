// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Audioscrobbler 2.0 backend, shared by Last.fm and Libre.fm.
//!
//! Auth uses the desktop flow: `auth.getToken` → the user authorises the
//! token in a browser → `auth.getSession` yields a permanent session key.

use super::{
    ScrobbleError, ScrobbleTrack, Scrobbler, Service, net_error, requested_wait,
    with_requested_wait,
};
use serde_json::Value;
use tagcore::scrobble::audioscrobbler as shared;
use tagcore::scrobble::loved::{FeedError, LovedFeed, LovedService};

/// Static description of an Audioscrobbler-compatible service.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub service: Service,
    pub url: &'static str,
    pub auth_url: &'static str,
}

impl Endpoint {
    pub fn for_service(service: Service) -> Option<Self> {
        match service {
            Service::LastFm => Some(Self {
                service,
                url: shared::LASTFM_ENDPOINT,
                auth_url: shared::LASTFM_AUTH_URL,
            }),
            Service::LibreFm => Some(Self {
                service,
                url: shared::LIBREFM_ENDPOINT,
                auth_url: shared::LIBREFM_AUTH_URL,
            }),
            Service::ListenBrainz => None,
        }
    }
}

/// API credentials for a service. Libre.fm uses fixed placeholders.
pub fn api_credentials(
    service: Service,
    lastfm_key: &str,
    lastfm_secret: &str,
) -> (String, String) {
    match service {
        Service::LibreFm => (
            shared::LIBREFM_API_KEY.to_string(),
            shared::LIBREFM_API_SECRET.to_string(),
        ),
        _ => (lastfm_key.to_string(), lastfm_secret.to_string()),
    }
}

/// URL the user must visit to authorise `token`.
pub fn auth_page_url(endpoint: &Endpoint, api_key: &str, token: &str) -> String {
    shared::auth_page_url(endpoint.auth_url, api_key, token)
}

pub struct Audioscrobbler {
    endpoint: Endpoint,
    api_key: String,
    api_secret: String,
    session_key: String,
}

impl Audioscrobbler {
    pub fn new(
        endpoint: Endpoint,
        api_key: String,
        api_secret: String,
        session_key: String,
    ) -> Self {
        Self {
            endpoint,
            api_key,
            api_secret,
            session_key,
        }
    }

    /// Signed POST; `params` must not yet contain `api_key`/`api_sig`/`format`.
    fn call(&self, method: &str, params: Vec<(String, String)>) -> Result<Value, ScrobbleError> {
        let sk = (!self.session_key.is_empty()).then_some(self.session_key.as_str());
        post(
            &self.endpoint,
            &self.api_key,
            &self.api_secret,
            method,
            params,
            sk,
        )
    }
}

/// Perform a signed Audioscrobbler call.
fn post(
    endpoint: &Endpoint,
    api_key: &str,
    api_secret: &str,
    method: &str,
    params: Vec<(String, String)>,
    session_key: Option<&str>,
) -> Result<Value, ScrobbleError> {
    if api_key.is_empty() || api_secret.is_empty() {
        return Err(ScrobbleError::Auth(format!(
            "{} API key/secret not configured",
            endpoint.service.display_name()
        )));
    }
    let form = shared::signed_form(method, api_key, api_secret, session_key, params);
    let resp = crate::http::blocking_service()
        .post(endpoint.url)
        .header(
            "Content-Type",
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .body(shared::encode_form(&form))
        .send()
        .map_err(net_error)?;
    let status = resp.status().as_u16();
    let wait = requested_wait(status, resp.headers());
    let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)
        .map_err(ScrobbleError::Transient)?;
    shared::parse_response(status, &body).map_err(|e| with_requested_wait(e.into(), wait))
}

impl Scrobbler for Audioscrobbler {
    fn service(&self) -> Service {
        self.endpoint.service
    }

    fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError> {
        self.call("track.updateNowPlaying", shared::now_playing_params(track))
            .map(|_| ())
    }

    fn submit(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError> {
        if tracks.is_empty() {
            return Ok(());
        }
        self.call("track.scrobble", shared::scrobble_params(tracks))
            .map(|_| ())
    }

    fn max_batch(&self) -> usize {
        shared::MAX_BATCH
    }

    fn supports_love(&self) -> bool {
        true
    }

    fn set_loved(&self, artist: &str, title: &str, loved: bool) -> Result<(), ScrobbleError> {
        let method = if loved { "track.love" } else { "track.unlove" };
        self.call(method, shared::love_params(artist, title))
            .map(|_| ())
    }
}

/// Step 1 of the auth flow: fetch a request token.
pub fn get_token(
    endpoint: &Endpoint,
    api_key: &str,
    api_secret: &str,
) -> Result<String, ScrobbleError> {
    let v = post(
        endpoint,
        api_key,
        api_secret,
        "auth.getToken",
        Vec::new(),
        None,
    )?;
    Ok(shared::parse_token(&v)?)
}

/// Step 3 of the auth flow: exchange the authorised token for
/// `(user name, session key)`.
pub fn get_session(
    endpoint: &Endpoint,
    api_key: &str,
    api_secret: &str,
    token: &str,
) -> Result<(String, String), ScrobbleError> {
    let v = post(
        endpoint,
        api_key,
        api_secret,
        "auth.getSession",
        vec![("token".into(), token.into())],
        None,
    )?;
    Ok(shared::parse_session(&v)?)
}

/// Fetch the `(artist, title)` pairs a Last.fm user has loved (unsigned,
/// public call; at most `max_pages` pages of 1000).
pub fn get_loved_tracks(
    endpoint: &Endpoint,
    api_key: &str,
    user: &str,
    max_pages: u32,
) -> Result<Vec<(String, String)>, ScrobbleError> {
    const PAGE: u32 = 1000;
    let service = LovedService::Audioscrobbler {
        url: endpoint.url,
        key: api_key,
    };
    let mut feed = LovedFeed::new(service, user, max_pages.saturating_mul(PAGE), PAGE).map_err(
        |e| match e {
            FeedError::NoKey => ScrobbleError::Auth(format!(
                "{} API key not configured",
                endpoint.service.display_name()
            )),
            FeedError::BadUser(_) => ScrobbleError::Rejected(e.to_string()),
        },
    )?;
    while let Some(url) = feed.next_url() {
        let resp = crate::http::blocking_service()
            .get(url)
            .send()
            .map_err(net_error)?;
        let status = resp.status().as_u16();
        let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)
            .map_err(ScrobbleError::Transient)?;
        let v = shared::parse_response(status, &body)?;
        feed.accept(&v).map_err(ScrobbleError::Rejected)?;
    }
    Ok(feed
        .into_tracks()
        .into_iter()
        .map(|t| (t.artist, t.title))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn librefm_uses_fixed_credentials() {
        let (k, s) = api_credentials(Service::LibreFm, "mine", "mysecret");
        assert_eq!(k, shared::LIBREFM_API_KEY);
        assert_eq!(s, shared::LIBREFM_API_SECRET);
        assert_eq!(k.len(), 32);
        let (k, s) = api_credentials(Service::LastFm, "mine", "mysecret");
        assert_eq!((k.as_str(), s.as_str()), ("mine", "mysecret"));
    }

    #[test]
    fn auth_url_encodes_params() {
        let ep = Endpoint::for_service(Service::LastFm).unwrap();
        assert_eq!(
            auth_page_url(&ep, "k e", "tok"),
            "https://www.last.fm/api/auth/?api_key=k%20e&token=tok"
        );
    }
}
