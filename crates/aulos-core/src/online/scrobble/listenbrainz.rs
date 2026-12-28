// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! ListenBrainz backend (`/1/submit-listens`, user-token auth).

use super::{
    CLIENT_NAME, ScrobbleError, ScrobbleTrack, Scrobbler, Service, net_error, requested_wait,
    with_requested_wait,
};
use serde_json::Value;
use tagcore::scrobble::Client;
use tagcore::scrobble::listenbrainz as shared;
pub use tagcore::scrobble::listenbrainz::{DEFAULT_BASE_URL, base_url_or_default};

/// How this app identifies itself in submitted listens.
const CLIENT: Client<'static> = Client {
    name: CLIENT_NAME,
    version: env!("CARGO_PKG_VERSION"),
};

pub struct ListenBrainz {
    base_url: String,
    token: String,
}

impl ListenBrainz {
    pub fn new(token: String) -> Self {
        Self::with_base_url(DEFAULT_BASE_URL.to_string(), token)
    }

    pub fn with_base_url(base_url: String, token: String) -> Self {
        Self { base_url, token }
    }

    fn submit_payload(&self, body: &Value) -> Result<(), ScrobbleError> {
        let resp = crate::http::blocking_service()
            .post(shared::submit_url(&self.base_url))
            .header("Authorization", shared::authorization(&self.token))
            .json(body)
            .send()
            .map_err(net_error)?;
        let status = resp.status().as_u16();
        let wait = requested_wait(status, resp.headers());
        let text =
            crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES).unwrap_or_default();
        shared::classify_response(status, &text).map_err(|e| with_requested_wait(e.into(), wait))
    }
}

/// Validate a user token; returns the ListenBrainz user name.
pub fn validate_token(base_url: &str, token: &str) -> Result<String, ScrobbleError> {
    let resp = crate::http::blocking_service()
        .get(shared::validate_token_url(base_url))
        .header("Authorization", shared::authorization(token))
        .send()
        .map_err(net_error)?;
    let status = resp.status().as_u16();
    let wait = requested_wait(status, resp.headers());
    let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)
        .map_err(ScrobbleError::Transient)?;
    shared::parse_validate_response(status, &body).map_err(|e| with_requested_wait(e.into(), wait))
}

impl Scrobbler for ListenBrainz {
    fn service(&self) -> Service {
        Service::ListenBrainz
    }

    fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError> {
        self.submit_payload(&shared::playing_now_payload(track, CLIENT))
    }

    fn submit(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError> {
        if tracks.is_empty() {
            return Ok(());
        }
        self.submit_payload(&shared::listens_payload(tracks, CLIENT))
    }

    fn max_batch(&self) -> usize {
        shared::MAX_BATCH
    }
}
