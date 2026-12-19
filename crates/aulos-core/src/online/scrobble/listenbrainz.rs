// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! ListenBrainz backend (`/1/submit-listens`, user-token auth).

use super::{
    CLIENT_NAME, ScrobbleError, ScrobbleTrack, Scrobbler, Service, net_error, requested_wait,
    with_requested_wait,
};
use serde_json::{Value, json};

pub const DEFAULT_BASE_URL: &str = "https://api.listenbrainz.org";

/// The ListenBrainz server to talk to: the configured one (a self-hosted
/// instance) without a trailing slash, or listenbrainz.org when none is set.
pub fn base_url_or_default(configured: &str) -> String {
    match configured.trim().trim_end_matches('/') {
        "" => DEFAULT_BASE_URL.to_string(),
        url => url.to_string(),
    }
}

/// ListenBrainz accepts up to 1000 listens per request; stay well below.
pub const MAX_BATCH: usize = 100;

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
            .post(format!("{}/1/submit-listens", self.base_url))
            .header("Authorization", format!("Token {}", self.token))
            .json(body)
            .send()
            .map_err(net_error)?;
        let status = resp.status().as_u16();
        let wait = requested_wait(resp.headers());
        let text =
            crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES).unwrap_or_default();
        classify_response(status, &text).map_err(|e| with_requested_wait(e, wait))
    }
}

/// `track_metadata` object for one listen.
pub fn track_metadata(t: &ScrobbleTrack) -> Value {
    let mut info = json!({
        "media_player": CLIENT_NAME,
        "submission_client": CLIENT_NAME,
        "submission_client_version": env!("CARGO_PKG_VERSION"),
    });
    if t.duration_secs > 0 {
        info["duration_ms"] = json!(u64::from(t.duration_secs) * 1000);
    }
    if t.track_number > 0 {
        info["tracknumber"] = json!(t.track_number);
    }
    // MusicBrainz ids let ListenBrainz match the listen exactly.
    if !t.recording_mbid.is_empty() {
        info["recording_mbid"] = json!(t.recording_mbid);
    }
    if !t.release_mbid.is_empty() {
        info["release_mbid"] = json!(t.release_mbid);
    }
    if !t.artist_mbids.is_empty() {
        info["artist_mbids"] = json!(t.artist_mbids);
    }
    let mut meta = json!({
        "artist_name": t.artist,
        "track_name": t.title,
        "additional_info": info,
    });
    if !t.album.is_empty() {
        meta["release_name"] = json!(t.album);
    }
    meta
}

/// Request body for a `playing_now` submission (no `listened_at`).
pub fn playing_now_payload(t: &ScrobbleTrack) -> Value {
    json!({
        "listen_type": "playing_now",
        "payload": [{ "track_metadata": track_metadata(t) }],
    })
}

/// Request body for finished listens: `single` for one, `import` for a batch.
pub fn listens_payload(tracks: &[ScrobbleTrack]) -> Value {
    let listen_type = if tracks.len() == 1 {
        "single"
    } else {
        "import"
    };
    let payload: Vec<Value> = tracks
        .iter()
        .map(|t| {
            json!({
                "listened_at": t.timestamp,
                "track_metadata": track_metadata(t),
            })
        })
        .collect();
    json!({ "listen_type": listen_type, "payload": payload })
}

/// Map a ListenBrainz HTTP response to a retry policy.
pub fn classify_response(status: u16, body: &str) -> Result<(), ScrobbleError> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| format!("HTTP {status}"));
    match status {
        401 | 403 => Err(ScrobbleError::Auth(detail)),
        // 408: the request timed out on the way, the same listens may pass
        // next time. (413 stays a refusal: the batch is retried listen by
        // listen, which fits.)
        408 | 429 | 500..=599 => Err(ScrobbleError::Transient(detail)),
        400..=499 => Err(ScrobbleError::Rejected(detail)),
        _ => Err(ScrobbleError::Transient(detail)),
    }
}

/// Validate a user token; returns the ListenBrainz user name.
pub fn validate_token(base_url: &str, token: &str) -> Result<String, ScrobbleError> {
    let resp = crate::http::blocking_service()
        .get(format!("{base_url}/1/validate-token"))
        .header("Authorization", format!("Token {token}"))
        .send()
        .map_err(net_error)?;
    let status = resp.status().as_u16();
    let wait = requested_wait(resp.headers());
    let body = crate::online::read_capped_text(resp, crate::online::API_MAX_BYTES)
        .map_err(super::ScrobbleError::Transient)?;
    parse_validate_response(status, &body).map_err(|e| with_requested_wait(e, wait))
}

pub fn parse_validate_response(status: u16, body: &str) -> Result<String, ScrobbleError> {
    let v: Value = serde_json::from_str(body)
        .map_err(|_| ScrobbleError::Transient(format!("unexpected response (HTTP {status})")))?;
    if v.get("valid").and_then(Value::as_bool) == Some(true) {
        return v
            .get("user_name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| ScrobbleError::Rejected("no user name in response".into()));
    }
    if status == 429 || status >= 500 {
        return Err(ScrobbleError::Transient(format!("HTTP {status}")));
    }
    Err(ScrobbleError::Auth("invalid token".into()))
}

impl Scrobbler for ListenBrainz {
    fn service(&self) -> Service {
        Service::ListenBrainz
    }

    fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError> {
        self.submit_payload(&playing_now_payload(track))
    }

    fn submit(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError> {
        if tracks.is_empty() {
            return Ok(());
        }
        self.submit_payload(&listens_payload(tracks))
    }

    fn max_batch(&self) -> usize {
        MAX_BATCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, ts: i64) -> ScrobbleTrack {
        ScrobbleTrack {
            artist: "Artist".into(),
            title: title.into(),
            album: "Album".into(),
            duration_secs: 200,
            track_number: 2,
            timestamp: ts,
            ..ScrobbleTrack::default()
        }
    }

    #[test]
    fn single_listen_payload() {
        let p = listens_payload(&[t("Song", 1_700_000_000)]);
        assert_eq!(p["listen_type"], "single");
        let l = &p["payload"][0];
        assert_eq!(l["listened_at"], 1_700_000_000);
        assert_eq!(l["track_metadata"]["artist_name"], "Artist");
        assert_eq!(l["track_metadata"]["track_name"], "Song");
        assert_eq!(l["track_metadata"]["release_name"], "Album");
        assert_eq!(
            l["track_metadata"]["additional_info"]["duration_ms"],
            200_000
        );
        assert_eq!(
            l["track_metadata"]["additional_info"]["media_player"],
            "Aulos"
        );
    }

    #[test]
    fn batch_uses_import() {
        let p = listens_payload(&[t("A", 1), t("B", 2)]);
        assert_eq!(p["listen_type"], "import");
        assert_eq!(p["payload"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn playing_now_has_no_timestamp() {
        let p = playing_now_payload(&t("Song", 5));
        assert_eq!(p["listen_type"], "playing_now");
        assert!(p["payload"][0].get("listened_at").is_none());
    }

    #[test]
    fn empty_album_is_omitted() {
        let mut tr = t("Song", 1);
        tr.album.clear();
        assert!(track_metadata(&tr).get("release_name").is_none());
    }

    #[test]
    fn the_configured_server_replaces_the_default() {
        assert_eq!(base_url_or_default(""), DEFAULT_BASE_URL);
        assert_eq!(base_url_or_default("  "), DEFAULT_BASE_URL);
        assert_eq!(
            base_url_or_default(" https://lb.example.org/ "),
            "https://lb.example.org"
        );
    }

    #[test]
    fn musicbrainz_ids_ride_along_when_known() {
        let mut tr = t("Song", 1);
        assert!(
            track_metadata(&tr)["additional_info"]
                .get("recording_mbid")
                .is_none()
        );
        tr.recording_mbid = "rec".into();
        tr.release_mbid = "rel".into();
        tr.artist_mbids = vec!["a1".into(), "a2".into()];
        let info = &track_metadata(&tr)["additional_info"];
        assert_eq!(info["recording_mbid"], "rec");
        assert_eq!(info["release_mbid"], "rel");
        assert_eq!(info["artist_mbids"][1], "a2");
    }

    #[test]
    fn response_classification() {
        assert!(matches!(
            classify_response(408, ""),
            Err(ScrobbleError::Transient(_))
        ));
        assert!(classify_response(200, "{}").is_ok());
        assert!(matches!(
            classify_response(401, r#"{"error":"Invalid authorization token."}"#),
            Err(ScrobbleError::Auth(_))
        ));
        assert!(matches!(
            classify_response(429, ""),
            Err(ScrobbleError::Transient(_))
        ));
        assert!(matches!(
            classify_response(503, ""),
            Err(ScrobbleError::Transient(_))
        ));
        assert!(matches!(
            classify_response(400, r#"{"error":"bad payload"}"#),
            Err(ScrobbleError::Rejected(m)) if m == "bad payload"
        ));
    }

    #[test]
    fn token_validation_parsing() {
        assert_eq!(
            parse_validate_response(
                200,
                r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"alice"}"#
            ),
            Ok("alice".to_string())
        );
        assert!(matches!(
            parse_validate_response(200, r#"{"code":200,"valid":false}"#),
            Err(ScrobbleError::Auth(_))
        ));
    }
}
