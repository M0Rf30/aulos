// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Signed stream URLs of Subsonic tracks.
//!
//! A track holds only the song id; the URL, which carries the user name and a
//! login token, is signed when the player asks for it.

use super::SubsonicConfig;
use crate::library::{Track, TrackSource};
use opensubsonic::Client;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, Weak};

/// Signs a provider's stream URLs when a track is played. A track holds only
/// the song id (in `path`): the signed URL carries the user name and a login
/// token that stays valid as long as the password does, so it is never stored
/// in a [`Track`], the library database or a queue.
pub(super) struct StreamSigner {
    client: Client,
    options: opensubsonic::StreamOptions,
    /// What tells the decoder the container of the stream.
    format: StreamFormat,
    /// The provider's "accept invalid certificates" option, which the player
    /// needs to open the stream of a self-signed server.
    accept_invalid_certs: bool,
}

/// How the player learns the container of a streamed song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StreamFormat {
    /// Original quality: the song's own suffix.
    Song,
    /// The server converts to this format (a file extension: `"opus"`).
    Transcoded(String),
    /// The server converts, in a format of its own choosing (only a bitrate
    /// limit is set): the response's content type says which.
    Unknown,
}

/// The `stream` parameters and the matching decoder hint for a server's
/// transcoding settings.
///
/// A converted stream has no exact length, so `estimateContentLength` is
/// asked for whenever the server converts: the player then sees a length
/// (for the duration and the seek bar) instead of a chunked body. A server
/// that cannot serve ranges for the conversion in progress (Navidrome until
/// it is cached) gets that length withheld from the format probe, see
/// `playcore::range::RangeReader::probe_length`.
/// `raw` as the format means no conversion (the Subsonic API's own word for
/// it); a zero bitrate means no limit.
pub(super) fn stream_options(
    config: &SubsonicConfig,
) -> (opensubsonic::StreamOptions, StreamFormat) {
    let format = config
        .transcoding_format
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty());
    let converted = format.filter(|f| !f.eq_ignore_ascii_case("raw"));
    let bitrate = config.transcoding_max_bitrate.filter(|&b| b > 0);

    let mut options = opensubsonic::StreamOptions::new();
    if let Some(bitrate) = bitrate {
        options = options.max_bit_rate(i32::try_from(bitrate).unwrap_or(i32::MAX));
    }
    if let Some(format) = format {
        options = options.format(format);
    }
    if converted.is_some() || bitrate.is_some() {
        options = options.estimate_content_length(true);
    }
    let stream_format = match (converted, bitrate) {
        (Some(format), _) => StreamFormat::Transcoded(format.to_ascii_lowercase()),
        (None, Some(_)) => StreamFormat::Unknown,
        (None, None) => StreamFormat::Song,
    };
    (options, stream_format)
}

/// The live provider's signer by provider id. Weak: a replaced or removed
/// provider takes its signer (and credentials) with it.
static SIGNERS: LazyLock<Mutex<HashMap<String, Weak<StreamSigner>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Registers the signer of the provider `config` (replacing an earlier one
/// of the same id) and returns it; the registry holds it weakly, so dropping
/// the provider unregisters it.
pub(super) fn register(config: &SubsonicConfig, client: &Client) -> Arc<StreamSigner> {
    // Transcoding parameters from the config, applied to every stream.
    let (options, format) = stream_options(config);
    let signer = Arc::new(StreamSigner {
        client: client.clone(),
        options,
        format,
        accept_invalid_certs: config.accept_invalid_certs,
    });
    let mut signers = SIGNERS.lock().unwrap_or_else(|e| e.into_inner());
    signers.retain(|_, signer| signer.strong_count() > 0);
    signers.insert(config.id.clone(), Arc::downgrade(&signer));
    signer
}

/// What the player streams for a Subsonic `track`: the authenticated URL,
/// signed now by its provider, with the provider's certificate option. With
/// no such provider connected it is the track's own `source_uri` and the
/// default certificate checks.
#[must_use]
pub fn stream_source(track: &Track) -> TrackSource {
    let signer = SIGNERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&*track.provider_id)
        .and_then(Weak::upgrade);
    let Some(signer) = signer else {
        return TrackSource::HttpStream {
            url: track.source_uri.clone(),
            accept_invalid_certs: false,
            format_hint: None,
            progressive: false,
        };
    };
    let url = signer
        .client
        .stream_url(&track.path.to_string_lossy(), &signer.options)
        .map_or_else(
            |e| {
                tracing::warn!("Cannot sign the stream of {}: {e}", track.source_uri);
                track.source_uri.clone()
            },
            |url| url.to_string(),
        );
    let format_hint = match &signer.format {
        StreamFormat::Song => Some(track.suffix.clone()).filter(|s| !s.is_empty()),
        StreamFormat::Transcoded(format) => Some(format.clone()),
        StreamFormat::Unknown => None,
    };
    TrackSource::HttpStream {
        url,
        accept_invalid_certs: signer.accept_invalid_certs,
        format_hint,
        progressive: false,
    }
}

#[cfg(test)]
mod stream_url_tests {
    use super::super::SubsonicProvider;
    use super::*;
    use opensubsonic::data::Child;
    use std::path::PathBuf;

    fn provider(id: &str) -> SubsonicProvider {
        SubsonicProvider::new(SubsonicConfig {
            id: id.to_owned(),
            url: "https://music.example.com".to_owned(),
            username: "alice".to_owned(),
            password: "hunter2".to_owned(),
            transcoding_format: Some("mp3".to_owned()),
            ..SubsonicConfig::default()
        })
        .expect("valid config")
    }

    fn song() -> Child {
        serde_json::from_str(r#"{"id":"song-7","title":"t"}"#).expect("valid Child")
    }

    fn http_stream(track: &Track) -> (String, bool) {
        let (url, accept_invalid_certs, _) = http_stream_hinted(track);
        (url, accept_invalid_certs)
    }

    fn http_stream_hinted(track: &Track) -> (String, bool, Option<String>) {
        match stream_source(track) {
            TrackSource::HttpStream {
                url,
                accept_invalid_certs,
                format_hint,
                ..
            } => (url, accept_invalid_certs, format_hint),
            other => panic!("not an HTTP stream: {other:?}"),
        }
    }

    /// The signed stream URL and decoder hint of a FLAC song played through a
    /// server configured with `format` and `bitrate`.
    fn stream_with(
        id: &str,
        format: Option<&str>,
        bitrate: Option<u32>,
    ) -> (String, Option<String>) {
        let provider = SubsonicProvider::new(SubsonicConfig {
            id: id.to_owned(),
            url: "https://music.example.com".to_owned(),
            username: "alice".to_owned(),
            password: "hunter2".to_owned(),
            transcoding_format: format.map(str::to_owned),
            transcoding_max_bitrate: bitrate,
            ..SubsonicConfig::default()
        })
        .expect("valid config");
        let song = serde_json::from_str(r#"{"id":"song-7","title":"t","suffix":"flac"}"#)
            .expect("valid Child");
        let (url, _, hint) = http_stream_hinted(&provider.child_to_track(&song));
        (url, hint)
    }

    #[test]
    fn tracks_hold_no_credential_and_the_player_signs_at_playback() {
        let provider = provider("subsonic-signing-test");
        let track = provider.child_to_track(&song());
        assert_eq!(track.path, PathBuf::from("song-7"));
        assert_eq!(track.source_uri, "subsonic://subsonic-signing-test/song-7");
        assert!(!track.source_uri.contains("alice"));
        let (url, accept_invalid_certs) = http_stream(&track);
        assert!(!accept_invalid_certs);
        assert!(
            url.starts_with("https://music.example.com/rest/stream"),
            "{url}"
        );
        assert!(url.contains("id=song-7"), "{url}");
        assert!(url.contains("u=alice"), "{url}");
        assert!(url.contains("format=mp3"), "{url}");
        assert!(!url.contains("hunter2"), "{url}");
    }

    #[test]
    fn original_quality_streams_ask_for_no_conversion_and_hint_the_songs_suffix() {
        let (url, hint) = stream_with("subsonic-original-test", None, None);
        assert!(!url.contains("format="), "{url}");
        assert!(!url.contains("maxBitRate"), "{url}");
        assert!(!url.contains("estimateContentLength"), "{url}");
        assert_eq!(hint.as_deref(), Some("flac"));

        // `raw` is the API's word for no conversion, and a zero bitrate for
        // no limit: neither changes what the server sends.
        let (url, hint) = stream_with("subsonic-raw-test", Some("raw"), Some(0));
        assert!(url.contains("format=raw"), "{url}");
        assert!(!url.contains("maxBitRate"), "{url}");
        assert!(!url.contains("estimateContentLength"), "{url}");
        assert_eq!(hint.as_deref(), Some("flac"));
    }

    #[test]
    fn converted_streams_estimate_their_length_and_hint_the_new_format() {
        let (url, hint) = stream_with("subsonic-opus-test", Some("opus"), Some(128));
        assert!(url.contains("format=opus"), "{url}");
        assert!(url.contains("maxBitRate=128"), "{url}");
        assert!(url.contains("estimateContentLength=true"), "{url}");
        assert_eq!(hint.as_deref(), Some("opus"));

        let (url, hint) = stream_with("subsonic-mp3-test", Some("mp3"), None);
        assert!(!url.contains("maxBitRate"), "{url}");
        assert!(url.contains("estimateContentLength=true"), "{url}");
        assert_eq!(hint.as_deref(), Some("mp3"));
    }

    #[test]
    fn a_bitrate_limit_alone_leaves_the_format_to_the_server() {
        let (url, hint) = stream_with("subsonic-bitrate-test", None, Some(192));
        assert!(!url.contains("format="), "{url}");
        assert!(url.contains("maxBitRate=192"), "{url}");
        assert!(url.contains("estimateContentLength=true"), "{url}");
        assert_eq!(hint, None, "the response's content type decides");
    }

    #[test]
    fn without_a_live_provider_the_stored_uri_is_used() {
        let mut track = provider("subsonic-gone-test").child_to_track(&song());
        track.provider_id = Arc::from("subsonic-never-registered");
        track.source_uri = "https://old.example.com/rest/stream?id=x".to_owned();
        assert_eq!(http_stream(&track), (track.source_uri.clone(), false));
    }

    #[test]
    fn the_stream_carries_the_providers_certificate_option() {
        let provider = SubsonicProvider::new(SubsonicConfig {
            id: "subsonic-self-signed-test".to_owned(),
            username: "alice".to_owned(),
            password: "hunter2".to_owned(),
            accept_invalid_certs: true,
            ..SubsonicConfig::default()
        })
        .expect("valid config");
        let track = provider.child_to_track(&song());
        let (url, accept_invalid_certs) = http_stream(&track);
        assert!(url.contains("id=song-7"), "{url}");
        assert!(accept_invalid_certs);
    }

    #[test]
    fn debug_output_hides_the_password() {
        let text = format!(
            "{:?}",
            SubsonicConfig {
                password: "hunter2".to_owned(),
                ..SubsonicConfig::default()
            }
        );
        assert!(!text.contains("hunter2"), "{text}");
    }
}
