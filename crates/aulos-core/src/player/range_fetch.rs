// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The transport of [`playcore::range::RangeReader`]: aulos's blocking HTTP client.

use std::io;

use playcore::range::{FetchError, Fetched, RangeFetch};
use reqwest::header::{ACCEPT_RANGES, CONTENT_RANGE, CONTENT_TYPE, RANGE};

/// A [`RangeFetch`] over a blocking client (so its certificate and proxy settings apply).
pub struct ClientFetch(pub crate::http::blocking::Client);

fn header(
    response: &crate::http::blocking::Response,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

impl RangeFetch for ClientFetch {
    fn get(&self, url: &str, offset: u64) -> Result<Fetched, FetchError> {
        let mut request = self.0.get(url);
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let response = request.send().map_err(|e| {
            let kind = if e.is_timeout() {
                io::ErrorKind::TimedOut
            } else {
                io::ErrorKind::Other
            };
            FetchError::new(kind, format!("HTTP request failed: {}", e.without_url()))
        })?;
        Ok(Fetched {
            status: response.status().as_u16(),
            accept_ranges: header(&response, ACCEPT_RANGES),
            content_range: header(&response, CONTENT_RANGE),
            content_length: response.content_length(),
            content_type: header(&response, CONTENT_TYPE),
            body: Box::new(response),
        })
    }
}
