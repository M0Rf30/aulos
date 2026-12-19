// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The HTTP transport `tagcore` (MusicBrainz, AcoustID, Cover Art Archive)
//! sends its requests through: the shared blocking download client (stall
//! and connect timeouts, platform TLS roots) with aulos's `User-Agent`,
//! which MusicBrainz requires and blocks generic ones without. Native only:
//! a browser has no blocking requests, so there tagcore reports that no
//! transport is configured.

use std::sync::Arc;

use tagcore::http::{Headers, MAX_BODY, Response, Transport};

/// Largest cover image accepted from the Cover Art Archive.
const COVER_MAX_BYTES: u64 = 32 * 1024 * 1024;

struct ReqwestTransport;

impl ReqwestTransport {
    fn finish(request: reqwest::blocking::RequestBuilder) -> tagcore::Result<Response> {
        let response = request
            .send()
            .map_err(|e| tagcore::Error::Http(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        // MusicBrainz and AcoustID answer with small JSON; only cover art is
        // big. tagcore's own cap (`MAX_BODY`) is far above what either needs.
        let cap = if content_type.starts_with("image/") {
            COVER_MAX_BYTES
        } else {
            super::API_MAX_BYTES
        }
        .min(MAX_BODY);
        let body = super::read_capped_body(response, cap).map_err(tagcore::Error::Http)?;
        Ok(Response {
            status,
            content_type,
            body,
        })
    }
}

impl Transport for ReqwestTransport {
    fn get(&self, url: &str, headers: Headers<'_>) -> tagcore::Result<Response> {
        let mut request = crate::http::blocking_download().get(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        Self::finish(request)
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> tagcore::Result<Response> {
        let body = form
            .iter()
            .map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        Self::finish(
            crate::http::blocking_download()
                .post(url)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(body),
        )
    }
}

/// Makes tagcore send its requests through the shared client. Call once at
/// startup, before the first tagging job.
pub fn install() {
    tagcore::http::set_transport(Arc::new(ReqwestTransport));
}
