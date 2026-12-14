// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! MPD server music provider.
//!
//! Connects to an MPD server using the `mpd_client` crate, browses its
//! library, controls remote playback, and receives real-time idle events.

use super::{MusicProvider, ProviderError, ProviderType};
use crate::library::scan_progress::ScanProgress;
use crate::library::{Album, Artist, CoverSource, Playlist, Track};
use mpd_client::Client;
use mpd_client::client::{ConnectWithPasswordError, ConnectionEvents};
use mpd_client::commands::{
    self, AddToPlaylist, ClearPlaylist, Command, Crossfade, CurrentSong, DeletePlaylist,
    GetPlaylist, GetPlaylists, List, ReplayGainMode, SaveQueueAsPlaylist, SetRandom, SetRepeat,
    SetReplayGainMode, SetSingle, SingleMode, Status, StickerDelete, StickerFind, StickerGet,
    StickerSet, Update,
};
use mpd_client::protocol::command::Command as RawCommand;
use mpd_client::protocol::response::Frame;
use mpd_client::responses;
use mpd_client::tag::Tag;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;

/// Upper bound for the whole connect sequence (TCP, greeting, password).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Filter-expression construction. `mpd_client::filter::Filter` escaped
/// values incorrectly before elomatreb/mpd_client#27 (`"` broke the command,
/// `\` was dropped); this module predates that fix and is kept because it
/// also feeds [`FilterQuery`] (`search`, which the crate has no typed
/// command for).
///
/// Values get *filter-level* escaping here (`\` -> `\\`, then `"` -> `\"`);
/// `mpd_protocol::command::Command::argument` then applies the normal
/// *argument-level* escaping. See the `filter_expr` tests for the exact wire
/// bytes.
/// Album name of songs that carry no Album tag.
const UNKNOWN_ALBUM: &str = "Unknown Album";

mod filter_expr {
    /// Filter-level escaping for a value embedded in a filter expression.
    /// Order matters: backslashes must be doubled before quotes are
    /// escaped, or an escaped quote's backslash would itself be escaped.
    pub(super) fn escape_value(value: &str) -> String {
        value.replace('\\', "\\\\").replace('"', "\\\"")
    }

    /// `(Tag == "value")`
    pub(super) fn eq(tag: &str, value: &str) -> String {
        format!("({tag} == \"{}\")", escape_value(value))
    }

    /// `(Tag contains "value")`
    pub(super) fn contains(tag: &str, value: &str) -> String {
        format!("({tag} contains \"{}\")", escape_value(value))
    }

    /// `((a) AND (b) AND ...)`. `parts` are expected to already be
    /// parenthesized (e.g. produced by [`eq`] or [`contains`]).
    pub(super) fn and(parts: &[String]) -> String {
        format!("({})", parts.join(" AND "))
    }
}

/// `find <filterexpr>` / `search <filterexpr>` with an expression built by
/// [`filter_expr`]. `search` is the case-insensitive variant; `mpd_client`
/// has no typed command for it.
struct FilterQuery {
    command: &'static str,
    expr: String,
}

impl FilterQuery {
    fn find(expr: String) -> Self {
        Self {
            command: "find",
            expr,
        }
    }

    fn search(expr: String) -> Self {
        Self {
            command: "search",
            expr,
        }
    }
}

impl Command for FilterQuery {
    type Response = Vec<responses::Song>;

    fn command(&self) -> RawCommand {
        RawCommand::new(self.command).argument(self.expr.as_str())
    }

    fn response(self, frame: Frame) -> Result<Self::Response, responses::TypedResponseError> {
        // `responses::Song` is `#[non_exhaustive]` with a crate-private
        // constructor, so it cannot be built outside `mpd_client`. Reuse
        // `ListAllIn`'s public `Command::response` impl instead, which
        // parses a song list frame identically (both call
        // `responses::Song::from_frame_multi` internally) — only its
        // (unused) `command()` differs.
        commands::ListAllIn::root().response(frame)
    }
}

/// `commands`: the commands this connection may run. Used to detect
/// sticker support — a server without a sticker database omits `sticker`
/// here, while `sticker get` itself fails with "sticker database is
/// disabled", not "unknown command".
struct AvailableCommands;

impl Command for AvailableCommands {
    type Response = Vec<String>;

    fn command(&self) -> RawCommand {
        RawCommand::new("commands")
    }

    fn response(self, frame: Frame) -> Result<Self::Response, responses::TypedResponseError> {
        Ok(frame
            .into_iter()
            .filter(|(key, _)| &**key == "command")
            .map(|(_, value)| value)
            .collect())
    }
}

/// `getvol` (MPD 0.23): `Some(volume)`, or `None` when MPD has no mixer.
/// `Status::volume` reports `0` in both "muted" and "no mixer" cases, so
/// this disambiguates a `0`.
pub struct GetVolume;

impl Command for GetVolume {
    type Response = Option<u8>;

    fn command(&self) -> RawCommand {
        RawCommand::new("getvol")
    }

    fn response(self, frame: Frame) -> Result<Self::Response, responses::TypedResponseError> {
        frame
            .into_iter()
            .find(|(key, _)| &**key == "volume")
            .map(|(_, value)| {
                value
                    .parse()
                    .map_err(|_| responses::TypedResponseError::invalid_value("volume", value))
            })
            .transpose()
    }
}

/// `list Album <filterexpr>` sent with a filter expression built by
/// [`filter_expr`] — replacement for `mpd_client::commands::List::filter`
/// + `mpd_client::filter::Filter` (see `filter_expr` module docs).
struct ListAlbumFiltered(String);

impl Command for ListAlbumFiltered {
    type Response = Vec<String>;

    fn command(&self) -> RawCommand {
        RawCommand::new("list")
            .argument("Album")
            .argument(self.0.as_str())
    }

    fn response(self, frame: Frame) -> Result<Self::Response, responses::TypedResponseError> {
        let mut out = Vec::with_capacity(frame.fields_len());
        for (key, value) in frame {
            if &*key != "Album" {
                return Err(responses::TypedResponseError::unexpected_field(
                    "Album",
                    key.as_ref(),
                ));
            }
            out.push(value);
        }
        Ok(out)
    }
}

/// Helper to wrap MPD errors into `ProviderError::Io` with a labeled context.
fn mpd_err<E: std::fmt::Display>(op: &str) -> impl FnOnce(E) -> ProviderError {
    super::wrap_err("MPD", op)
}

/// Whether a sticker command failed only because the sticker (or song) does
/// not exist (`ACK 50`, `ACK_ERROR_NO_EXIST`), as opposed to a real failure.
fn is_no_such_sticker(e: &mpd_client::client::CommandError) -> bool {
    matches!(e, mpd_client::client::CommandError::ErrorResponse { error, .. } if error.code == 50)
}

/// Configuration for connecting to an MPD server.
#[derive(Debug, Clone)]
pub struct MpdConfig {
    /// Unique provider ID (e.g., "mpd-home").
    pub id: String,
    /// Human-readable name (e.g., "Home MPD Server").
    pub name: String,
    /// MPD server hostname.
    pub host: String,
    /// MPD server port (default: 6600).
    pub port: u16,
    /// Optional password for authentication.
    pub password: Option<String>,
}

impl Default for MpdConfig {
    fn default() -> Self {
        Self {
            id: "mpd".to_string(),
            name: "MPD Server".to_string(),
            host: "localhost".to_string(),
            port: 6600,
            password: None,
        }
    }
}

impl MpdConfig {
    /// From a config entry; the password is `keyring` when the entry says it
    /// lives in the keyring (`None` when it could not be read).
    #[must_use]
    pub fn from_entry(
        entry: crate::config::MpdConfigEntry,
        keyring: &crate::credentials::KeyringPasswords,
    ) -> Self {
        let password = if entry.password_in_keyring {
            keyring.get(&entry.id).map(str::to_owned)
        } else {
            entry.password
        };

        Self {
            id: entry.id,
            name: entry.name,
            host: entry.host,
            port: entry.port,
            password,
        }
    }
}

/// MPD music provider backed by the `mpd_client` crate.
///
/// Uses **two separate TCP connections** to the same MPD server:
/// - **Idle connection**: owned by the idle-event stream, used solely
///   for receiving idle events via `ConnectionEvents`. This connection
///   stays in MPD's "idle" mode permanently.
/// - **Command connection**: stored in `self.client`, used for all
///   browse/search/playback commands. This connection is never in idle
///   mode, so commands execute without conflicting with idle events.
///
/// This dual-connection approach avoids the `invalid message` protocol
/// errors caused by multiplexing idle and command traffic on a single
/// connection.
pub struct MpdProvider {
    config: MpdConfig,
    /// Shared provider ID for zero-copy assignment to tracks.
    provider_id: Arc<str>,
    /// Command connection — used for browse, search, playback, etc.
    client: Arc<Mutex<Option<Client>>>,
    /// Whether MPD stickers are supported (detected on connect).
    stickers_supported: AtomicBool,
}

impl MpdProvider {
    /// Create a new MPD provider. Does NOT connect yet — call `connect_idle()` first.
    pub fn new(config: MpdConfig) -> Self {
        let provider_id: Arc<str> = Arc::from(config.id.as_str());
        Self {
            config,
            provider_id,
            client: Arc::new(Mutex::new(None)),
            stickers_supported: AtomicBool::new(false),
        }
    }

    /// Helper: open a fresh TCP+MPD connection, returning `(Client, ConnectionEvents)`.
    async fn open_connection(&self) -> Result<(Client, ConnectionEvents), ProviderError> {
        Self::connect_to(
            &self.config.host,
            self.config.port,
            self.config.password.as_deref(),
        )
        .await
    }

    /// Open a TCP+MPD connection to `host:port`: connect, greeting and
    /// password, all under one [`CONNECT_TIMEOUT`] so a server that accepts the
    /// socket but never answers cannot hang the caller. Shared by the provider
    /// and the settings "Test connection" button.
    ///
    /// `host` may be a name, an IPv4 address or an IPv6 literal (bracketed or
    /// not): the socket address is passed as a `(host, port)` pair rather
    /// than a `"host:port"` string, which is ambiguous for IPv6.
    pub async fn connect_to(
        host: &str,
        port: u16,
        password: Option<&str>,
    ) -> Result<(Client, ConnectionEvents), ProviderError> {
        let bare_host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        let addr = if bare_host.contains(':') {
            format!("[{bare_host}]:{port}")
        } else {
            format!("{bare_host}:{port}")
        };

        let (client, events) = crate::task::timeout(CONNECT_TIMEOUT, async {
            let stream = TcpStream::connect((bare_host, port))
                .await
                .map_err(|e| ProviderError::NotConnected(format!("TCP connect to {addr}: {e}")))?;
            Client::connect_with_password_opt(stream, password)
                .await
                .map_err(|e| match e {
                    ConnectWithPasswordError::IncorrectPassword => {
                        ProviderError::NotConnected("Incorrect MPD password".into())
                    }
                    ConnectWithPasswordError::ProtocolError(pe) => {
                        ProviderError::NotConnected(format!("MPD protocol error: {pe}"))
                    }
                })
        })
        .await
        .map_err(|_| {
            ProviderError::NotConnected(format!(
                "connect to {addr}: timed out after {} s",
                CONNECT_TIMEOUT.as_secs()
            ))
        })??;

        tracing::info!(
            "Connected to MPD at {} (protocol {})",
            addr,
            client.protocol_version()
        );

        Ok((client, events))
    }

    /// Establish the **idle connection** and return its event stream.
    ///
    /// This connection is used only by the idle-event stream for
    /// receiving idle events. It does NOT store the client in `self.client`
    /// — that is done by `connect_command()`.
    ///
    /// Returns `(Client, ConnectionEvents)` — the caller **must** keep the
    /// `Client` alive for the duration of the idle loop, because dropping it
    /// signals the background task to exit (which closes `ConnectionEvents`).
    pub async fn connect_idle(&self) -> Result<(Client, ConnectionEvents), ProviderError> {
        self.open_connection().await
    }

    /// Establish the **command connection** and store it for browse/search/playback.
    ///
    /// Must be called after `connect_idle()` succeeds. The `ConnectionEvents`
    /// from this connection is intentionally dropped — we don't need idle
    /// events from the command connection.
    ///
    /// Also probes sticker support via `commands`.
    pub async fn connect_command(&self) -> Result<(), ProviderError> {
        let (client, _events) = self.open_connection().await?;

        // Sticker support: `commands` lists `sticker` only when MPD has a
        // sticker database. Older servers without `commands` permission are
        // treated as unsupported.
        let stickers_ok = match client.command(AvailableCommands).await {
            Ok(cmds) => cmds.iter().any(|c| c == "sticker"),
            Err(e) => {
                tracing::warn!("MPD `commands` failed, assuming no stickers: {e}");
                false
            }
        };
        self.stickers_supported
            .store(stickers_ok, Ordering::Relaxed);
        tracing::info!("MPD sticker support: {stickers_ok}");

        *self.client.lock() = Some(client);
        Ok(())
    }

    /// Disconnect the command connection (e.g. before reconnecting).
    pub async fn disconnect(&self) {
        *self.client.lock() = None;
    }

    /// Get a clone of the command client, or error if not connected.
    fn get_client(&self) -> Result<Client, ProviderError> {
        self.client
            .lock()
            .clone()
            .ok_or_else(|| ProviderError::NotConnected("Not connected to MPD".into()))
    }

    /// Get the `Client` for use in the `MpdBackend` (public for player module).
    pub fn client_clone(&self) -> Option<Client> {
        self.client.lock().clone()
    }

    /// Shared provider id `Arc`, for building `Track`s outside `MpdProvider`
    /// methods — used by the MPD status-poll subscription to convert a
    /// `CurrentSong` response without holding a full `MpdProvider` handle.
    pub fn provider_id_arc(&self) -> Arc<str> {
        Arc::clone(&self.provider_id)
    }

    /// The configured server hostname (or unix-socket path). Used by the
    /// visualizer's MPD PipeWire capture subscription to decide whether
    /// this server can plausibly be found on the local PipeWire graph at
    /// all — see `player::pw_capture::is_local_mpd_host`.
    #[cfg(all(feature = "visualizer", target_os = "linux"))]
    pub fn host(&self) -> &str {
        &self.config.host
    }

    /// Get the full list of unique album names from MPD. An empty name
    /// stands for the songs without an Album tag.
    ///
    /// This is a single fast command (`list album`). The returned names
    /// can then be chunked and passed to [`browse_albums_batch`] for
    /// incremental loading.
    pub async fn list_album_names(&self) -> Result<Vec<String>, ProviderError> {
        let client = self.get_client()?;
        let album_list = client
            .command(List::new(Tag::Album))
            .await
            .map_err(mpd_err("list album"))?;

        // The empty name stands for the songs with no Album tag; it is kept so
        // they are fetched too (`find (Album == "")`) and grouped under
        // "Unknown Album" like `song_to_track` names them.
        Ok(album_list.into_iter().collect())
    }

    /// Fetch full album details (with songs) for a batch of album names.
    ///
    /// Returns a `Vec<Album>` built by issuing one `find album "<name>"`
    /// per album name. This is the building block for incremental library
    /// loading — call with a chunk of 20-50 album names at a time.
    pub async fn browse_albums_batch(
        &self,
        album_names: &[String],
    ) -> Result<Vec<Album>, ProviderError> {
        let client = self.get_client()?;
        let mut albums = Vec::with_capacity(album_names.len());
        let mut failed = 0usize;
        let mut last_error = None;

        for album_name in album_names {
            let expr = filter_expr::eq("Album", album_name);
            let songs = match client.command(FilterQuery::find(expr)).await {
                Ok(songs) => songs,
                // The link itself is gone: every remaining album would fail
                // the same way, and returning `Ok` with what was gathered so
                // far would present a truncated library as complete.
                Err(
                    e @ (mpd_client::client::CommandError::ConnectionClosed
                    | mpd_client::client::CommandError::Protocol(_)),
                ) => return Err(mpd_err("find album")(e)),
                // Per-item failure (e.g. the server rejects this one name):
                // skip the album, keep the rest.
                Err(e) => {
                    tracing::warn!("MPD find failed for album {album_name:?}: {e}");
                    failed += 1;
                    last_error = Some(e);
                    continue;
                }
            };

            if songs.is_empty() {
                continue;
            }

            // `find album` matches purely on title: same-titled albums by
            // different artists (e.g. "Greatest Hits") would otherwise be
            // merged into one Album mixing unrelated tracks. Split by album
            // artist first, same disambiguation `browse_artists()` uses.
            let mut by_artist: HashMap<String, Vec<Track>> = HashMap::new();
            for song in &songs {
                let track = song_to_track(&self.provider_id, song);
                by_artist
                    .entry(track.album_artist.clone())
                    .or_default()
                    .push(track);
            }

            for (_, mut tracks) in by_artist {
                Track::sort_by_disc_and_track(&mut tracks);
                let cover_source = tracks
                    .first()
                    .map(|t| CoverSource::MpdAlbumArt(t.source_uri.clone()));
                let name = if album_name.is_empty() {
                    UNKNOWN_ALBUM.to_owned()
                } else {
                    album_name.clone()
                };
                albums.push(Album::from_tracks(name, tracks, cover_source));
            }
        }

        // Partial results are fine when only some names failed; if every
        // lookup failed the batch carries no information, so report it.
        if let Some(e) = last_error
            && failed == album_names.len()
        {
            return Err(mpd_err("find album")(e));
        }

        Ok(albums)
    }

    /// Query MPD status.
    pub async fn status(&self) -> Result<responses::Status, ProviderError> {
        let client = self.get_client()?;
        client.command(Status).await.map_err(mpd_err("status"))
    }

    /// Query current song (async).
    pub async fn current_song_async(
        &self,
    ) -> Result<Option<responses::SongInQueue>, ProviderError> {
        let client = self.get_client()?;
        client
            .command(CurrentSong)
            .await
            .map_err(mpd_err("currentsong"))
    }

    // --- MPD state control methods (Tasks 56-59) ---

    /// Send `random 0/1` to MPD.
    pub async fn send_random(&self, enabled: bool) -> Result<(), ProviderError> {
        let client = self.get_client()?;
        client
            .command(SetRandom(enabled))
            .await
            .map_err(mpd_err("random"))
    }

    /// Send `repeat 0/1` to MPD.
    pub async fn send_repeat(&self, enabled: bool) -> Result<(), ProviderError> {
        let client = self.get_client()?;
        client
            .command(SetRepeat(enabled))
            .await
            .map_err(mpd_err("repeat"))
    }

    /// Send `single 0/1/oneshot` to MPD.
    pub async fn send_single(&self, mode: SingleMode) -> Result<(), ProviderError> {
        let client = self.get_client()?;
        client
            .command(SetSingle(mode))
            .await
            .map_err(mpd_err("single"))
    }

    /// Send `crossfade <seconds>` to MPD.
    pub async fn send_crossfade(&self, seconds: u64) -> Result<(), ProviderError> {
        let client = self.get_client()?;
        client
            .command(Crossfade(Duration::from_secs(seconds)))
            .await
            .map_err(mpd_err("crossfade"))
    }

    /// Send `replay_gain_mode` to MPD.
    pub async fn send_replay_gain_mode(&self, mode: ReplayGainMode) -> Result<(), ProviderError> {
        let client = self.get_client()?;
        client
            .command(SetReplayGainMode(mode))
            .await
            .map_err(mpd_err("replay_gain_mode"))
    }

    /// Whether MPD sticker support was detected on connect.
    fn stickers_supported(&self) -> bool {
        self.stickers_supported.load(Ordering::Relaxed)
    }

    /// Error to return from favorite/rating mutations when stickers aren't supported.
    fn require_stickers(&self) -> Result<(), ProviderError> {
        if self.stickers_supported() {
            Ok(())
        } else {
            Err(ProviderError::NotSupported(
                "MPD stickers not enabled".into(),
            ))
        }
    }
}

/// Convert an `mpd_client` `Song` to our `Track` model.
///
/// A free function (not an `MpdProvider` method) so the MPD status-poll
/// subscription (`app::subscriptions::mpd_status_stream`) can build a
/// `Track` from a `CurrentSong` response using only the active provider's
/// id, without needing a full `MpdProvider` handle.
pub fn song_to_track(provider_id: &Arc<str>, song: &responses::Song) -> Track {
    let title = song.title().unwrap_or("Unknown Title").to_string();
    let artist = song
        .artists()
        .first()
        .cloned()
        .unwrap_or_else(|| "Unknown Artist".to_string());
    let album_artist = song
        .album_artists()
        .first()
        .cloned()
        .unwrap_or_else(|| artist.clone());
    let album = song.album().unwrap_or(UNKNOWN_ALBUM).to_string();
    let genre = song
        .tags
        .get(&Tag::Genre)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_default();
    let (disc_num, track_num) = song.number();
    let year = song
        .tags
        .get(&Tag::Date)
        .and_then(|v| v.first())
        .and_then(|s| s.get(..4))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let duration = song.duration.unwrap_or(Duration::ZERO);
    let uri = song.url.clone();
    let (suffix, sample_rate, bit_depth) = audio_of(&uri, song.format.as_deref());

    Track {
        id: 0,
        path: PathBuf::from(&uri),
        title,
        artist,
        album_artist,
        album,
        genre,
        track_number: super::non_negative(track_num),
        disc_number: super::non_negative(disc_num),
        year,
        duration,
        bitrate: 0,
        sample_rate,
        provider_id: Arc::clone(provider_id),
        source_uri: uri,
        is_favorite: false,
        rating: None,
        rg_track_gain: None,
        rg_album_gain: None,
        bit_depth,
        release_type: String::new(),
        suffix,
        added_at: 0,
        favorited_at: 0,
    }
}

/// The file suffix, sample rate and bit depth of a song listed by MPD, from
/// its uri and `Format:` field (`0` for what MPD does not say). MPD reports a
/// decoded `Format` only for songs it has already played or scanned, and its
/// bit depth is a decoder output format, so that is kept only for suffixes
/// that are lossless for certain (not DSD, `m4a`, `wv`, ...).
fn audio_of(uri: &str, format: Option<&str>) -> (String, u32, u32) {
    let suffix = crate::library::suffix_of(uri);
    let format = format.map(parse_mpd_format).unwrap_or_default();
    let bit_depth = match super::lossless_from_suffix(&suffix) {
        Some(true) => format.bits.filter(|&b| b > 1).unwrap_or(0),
        _ => 0,
    };
    (suffix, format.sample_rate.unwrap_or(0), bit_depth)
}

/// Audio format of a song as reported by MPD's `Format:` field
/// (`rate:bits:channels`).
#[derive(Debug, Default, PartialEq, Eq)]
struct MpdFormat {
    sample_rate: Option<u32>,
    bits: Option<u32>,
    channels: Option<u32>,
}

/// Parse MPD's `Format:` value. `bits` may be `f` (32-bit float) or the
/// rate may be `dsd<N>` (DSD<N>, i.e. N x 44.1 kHz, one bit per sample);
/// MPD writes `*` for components it does not know, which parse to `None`.
fn parse_mpd_format(format: &str) -> MpdFormat {
    let positive = |s: &str| s.parse::<u32>().ok().filter(|v| *v > 0);
    let mut parts = format.split(':');
    let first = parts.next().unwrap_or_default();
    if let Some(multiple) = first.strip_prefix("dsd") {
        return MpdFormat {
            sample_rate: positive(multiple).map(|m| if m <= 1024 { m * 44_100 } else { m }),
            bits: Some(1),
            channels: parts.next().and_then(positive),
        };
    }
    MpdFormat {
        sample_rate: positive(first),
        bits: match parts.next() {
            Some("f") => Some(32),
            Some(bits) => positive(bits),
            None => None,
        },
        channels: parts.next().and_then(positive),
    }
}

/// Build the Properties drawer's display model from an MPD song.
///
/// `live_bitrate_kbps` is MPD's status bitrate and is only meaningful while
/// this very song is playing; MPD reports no bitrate for a song at rest.
/// The decoded bit depth MPD reports for a lossy file is a decoder output
/// format, not a property of the file, so it is dropped for lossy suffixes.
fn song_to_tech_info(
    song: &responses::Song,
    live_bitrate_kbps: Option<u64>,
) -> crate::library::tech_info::TechInfo {
    use crate::library::tech_info::TechInfo;

    let format = song
        .format
        .as_deref()
        .map(parse_mpd_format)
        .unwrap_or_default();
    let suffix = std::path::Path::new(&song.url)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    let is_dsd = format.bits == Some(1);
    let lossless = if is_dsd {
        Some(true)
    } else {
        super::lossless_from_suffix(suffix)
    };
    let first_tag = |tag: &Tag| {
        song.tags
            .get(tag)
            .and_then(|v| v.first())
            .filter(|s| !s.is_empty())
            .cloned()
    };
    let bitrate = live_bitrate_kbps
        .and_then(|b| u32::try_from(b).ok())
        .filter(|&b| b > 0);

    TechInfo {
        container: super::container_from_suffix(suffix),
        codec_short: (!suffix.is_empty()).then(|| suffix.to_ascii_lowercase()),
        sample_rate: format.sample_rate,
        bits_per_sample: if lossless == Some(false) {
            None
        } else {
            format.bits
        },
        lossless,
        channels: format.channels,
        channel_layout: format.channels.and_then(super::channel_layout_name),
        duration: song.duration.filter(|d| !d.is_zero()),
        bitrate_kbps: bitrate,
        date: first_tag(&Tag::Date),
        original_date: first_tag(&Tag::OriginalDate),
        composer: first_tag(&Tag::Composer),
        remote_path: Some(song.url.clone()),
        ..TechInfo::default()
    }
}

#[cfg(test)]
mod tech_info_tests {
    use super::{MpdFormat, audio_of, parse_mpd_format};

    #[test]
    fn listed_songs_take_suffix_and_trusted_format() {
        assert_eq!(
            audio_of("Album/01.FLAC", Some("96000:24:2")),
            ("flac".to_owned(), 96_000, 24)
        );
        // Lossy and ambiguous suffixes keep the rate but not the decoder's depth.
        assert_eq!(
            audio_of("a.mp3", Some("44100:f:2")),
            ("mp3".to_owned(), 44_100, 0)
        );
        assert_eq!(
            audio_of("a.m4a", Some("44100:16:2")),
            ("m4a".to_owned(), 44_100, 0)
        );
        assert_eq!(
            audio_of("a.dsf", Some("dsd64:2")),
            ("dsf".to_owned(), 2_822_400, 0)
        );
        assert_eq!(audio_of("a.flac", None), ("flac".to_owned(), 0, 0));
    }

    #[test]
    fn parses_integer_formats() {
        assert_eq!(
            parse_mpd_format("44100:16:2"),
            MpdFormat {
                sample_rate: Some(44_100),
                bits: Some(16),
                channels: Some(2)
            }
        );
    }

    #[test]
    fn float_bits_mean_32() {
        assert_eq!(parse_mpd_format("48000:f:2").bits, Some(32));
    }

    #[test]
    fn dsd_formats_are_one_bit_at_a_multiple_of_44_1_khz() {
        assert_eq!(
            parse_mpd_format("dsd64:2"),
            MpdFormat {
                sample_rate: Some(64 * 44_100),
                bits: Some(1),
                channels: Some(2)
            }
        );
    }

    #[test]
    fn unknown_components_are_none() {
        assert_eq!(
            parse_mpd_format("*:*:2"),
            MpdFormat {
                sample_rate: None,
                bits: None,
                channels: Some(2)
            }
        );
    }
}

#[async_trait::async_trait]
impl MusicProvider for MpdProvider {
    fn id(&self) -> &str {
        &self.config.id
    }

    fn name(&self) -> &str {
        &self.config.name
    }

    fn provider_type(&self) -> ProviderType {
        ProviderType::Mpd
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_albums(&self) -> Result<Vec<Album>, ProviderError> {
        let names = self.list_album_names().await?;
        let mut albums = self.browse_albums_batch(&names).await?;
        albums.sort_by(|a, b| a.name.cmp(&b.name).then(a.artist.cmp(&b.artist)));
        Ok(albums)
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError> {
        let client = self.get_client()?;

        let artist_list = client
            .command(List::new(Tag::AlbumArtist))
            .await
            .map_err(mpd_err("list albumartist"))?;

        let artist_names: Vec<String> = artist_list.into_iter().collect();
        let mut artists = Vec::new();

        for artist_name in &artist_names {
            if artist_name.is_empty() {
                continue;
            }

            // Get albums for this artist
            let expr = filter_expr::eq("AlbumArtist", artist_name);
            let album_list = client
                .command(ListAlbumFiltered(expr))
                .await
                .map_err(mpd_err("list album"))?;

            let album_names: Vec<String> = album_list.into_iter().collect();
            let mut artist_albums = Vec::new();

            for album_name in &album_names {
                if album_name.is_empty() {
                    continue;
                }

                let expr = filter_expr::and(&[
                    filter_expr::eq("Album", album_name),
                    filter_expr::eq("AlbumArtist", artist_name),
                ]);
                let songs = client
                    .command(FilterQuery::find(expr))
                    .await
                    .map_err(mpd_err("find"))?;

                let mut tracks: Vec<Track> = songs
                    .iter()
                    .map(|s| song_to_track(&self.provider_id, s))
                    .collect();
                Track::sort_by_disc_and_track(&mut tracks);

                let cover_source = tracks
                    .first()
                    .map(|t| CoverSource::MpdAlbumArt(t.source_uri.clone()));

                let mut album = Album::from_tracks(album_name.clone(), tracks, cover_source);
                album.artist = artist_name.clone();
                album.refresh_derived();
                artist_albums.push(Arc::new(album));
            }

            artist_albums.sort_by_key(|a| a.year);

            artists.push(Artist::new(artist_name.clone(), artist_albums));
        }

        artists.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(artists)
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        let client = self.get_client()?;

        // Use listallinfo to get all songs from the root
        let songs = client
            .command(commands::ListAllIn::root())
            .await
            .map_err(mpd_err("listallinfo"))?;

        let mut tracks: Vec<Track> = songs
            .iter()
            .map(|s| song_to_track(&self.provider_id, s))
            .collect();
        tracks.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(tracks)
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn search(&self, query: &str) -> Result<Vec<Track>, ProviderError> {
        let query_owned = query.to_string();
        let client = self.get_client()?;

        // `any contains` searches every tag; `search` (unlike `find`)
        // matches case-insensitively.
        let expr = filter_expr::contains("any", &query_owned);
        let songs = client
            .command(FilterQuery::search(expr))
            .await
            .map_err(mpd_err("search"))?;

        let tracks: Vec<Track> = songs
            .iter()
            .map(|s| song_to_track(&self.provider_id, s))
            .collect();
        Ok(tracks)
    }

    #[tracing::instrument(skip(self, album), level = "debug")]
    async fn get_cover_art(&self, album: &Album) -> Result<Option<Vec<u8>>, ProviderError> {
        let client = self.get_client()?;

        let uri = match album.tracks.first() {
            Some(t) => &t.source_uri,
            None => return Ok(None),
        };

        match client.album_art(uri).await {
            Ok(Some((data, _mime))) => Ok(Some(data.to_vec())),
            Ok(None) => Ok(None),
            Err(e) => {
                tracing::warn!("Failed to get MPD album art for {uri}: {e}");
                Ok(None)
            }
        }
    }

    async fn get_lyrics(
        &self,
        _track: &Track,
    ) -> Result<Option<crate::library::Lyrics>, ProviderError> {
        // MPD doesn't serve lyrics; the app falls back to LRCLIB.
        Ok(None)
    }

    #[tracing::instrument(skip(self, track), level = "debug")]
    async fn track_tech_info(
        &self,
        track: &Track,
    ) -> Result<Option<crate::library::tech_info::TechInfo>, ProviderError> {
        let uri = track.source_uri.clone();
        let client = self.get_client()?;

        // The playing song carries a decoded `Format` and the only
        // moment MPD reports a bitrate; any other song is looked up in
        // the database.
        let current = client
            .command(CurrentSong)
            .await
            .map_err(mpd_err("currentsong"))?
            .filter(|queued| queued.song.url == uri);
        if let Some(queued) = current {
            let bitrate = client
                .command(Status)
                .await
                .map_err(mpd_err("status"))?
                .bitrate;
            return Ok(Some(song_to_tech_info(&queued.song, bitrate)));
        }

        let found = client
            .command(FilterQuery::find(filter_expr::eq("file", &uri)))
            .await
            .map_err(mpd_err("find"))?;
        Ok(found.first().map(|song| song_to_tech_info(song, None)))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn sync_library(&self, _progress: Arc<ScanProgress>) -> Result<usize, ProviderError> {
        let client = self.get_client()?;
        client
            .command(Update::new())
            .await
            .map_err(mpd_err("update"))?;
        Ok(0)
    }

    // --- Playlist methods (Tasks 47-51) ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_playlists(&self) -> Result<Vec<Playlist>, ProviderError> {
        let client = self.get_client()?;
        let playlists = client
            .command(GetPlaylists)
            .await
            .map_err(mpd_err("listplaylists"))?;

        Ok(playlists
            .into_iter()
            .map(|p| Playlist {
                id: p.name.clone(),
                name: p.name,
                tracks: Vec::new(),
                track_count: 0,
                total_duration: Duration::ZERO,
            })
            .collect())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_playlist(&self, id: &str) -> Result<Playlist, ProviderError> {
        let id_owned = id.to_string();
        let client = self.get_client()?;
        let songs = client
            .command(GetPlaylist(&id_owned))
            .await
            .map_err(mpd_err("listplaylistinfo"))?;

        let tracks: Vec<Track> = songs
            .iter()
            .map(|s| song_to_track(&self.provider_id, s))
            .collect();
        let total_duration = tracks.iter().map(|t| t.duration).sum();
        let track_count = tracks.len() as u32;

        Ok(Playlist {
            id: id_owned.clone(),
            name: id_owned,
            tracks,
            track_count,
            total_duration,
        })
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn create_playlist(&self, name: &str) -> Result<Playlist, ProviderError> {
        let name_owned = name.to_string();
        let client = self.get_client()?;
        // MPD's `playlistclear` only clears an *existing* stored
        // playlist — it does not reliably create one. `save` creates
        // the playlist (as a snapshot of the live queue, which is left
        // untouched), then `playlistclear` wipes that snapshot so the
        // stored playlist ends up genuinely empty regardless of what
        // was in the queue. If the clear fails, best-effort delete the
        // playlist `save` just created so we don't leave a non-empty
        // one behind.
        client
            .command(SaveQueueAsPlaylist(&name_owned))
            .await
            .map_err(mpd_err("save"))?;

        if let Err(e) = client.command(ClearPlaylist(&name_owned)).await {
            let _ = client.command(DeletePlaylist(&name_owned)).await;
            return Err(mpd_err("playlistclear")(e));
        }

        Ok(Playlist {
            id: name_owned.clone(),
            name: name_owned,
            tracks: Vec::new(),
            track_count: 0,
            total_duration: Duration::ZERO,
        })
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn delete_playlist(&self, id: &str) -> Result<(), ProviderError> {
        let id_owned = id.to_string();
        let client = self.get_client()?;
        client
            .command(DeletePlaylist(&id_owned))
            .await
            .map_err(mpd_err("rm"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn rename_playlist(&self, id: &str, new_name: &str) -> Result<(), ProviderError> {
        let id_owned = id.to_string();
        let new_name_owned = new_name.to_string();
        let client = self.get_client()?;
        client
            .command(commands::RenamePlaylist::new(&id_owned, &new_name_owned))
            .await
            .map_err(mpd_err("rename"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), ProviderError> {
        let playlist_owned = playlist_id.to_string();
        let uris: Vec<String> = track_ids.to_vec();
        let client = self.get_client()?;
        for uri in &uris {
            client
                .command(AddToPlaylist::new(&playlist_owned, uri))
                .await
                .map_err(mpd_err("playlistadd"))?;
        }
        Ok(())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        index: usize,
    ) -> Result<(), ProviderError> {
        let playlist = playlist_id.to_string();
        let client = self.get_client()?;
        client
            .command(commands::RemoveFromPlaylist::position(&playlist, index))
            .await
            .map_err(mpd_err("playlistdelete"))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn move_in_playlist(
        &self,
        playlist_id: &str,
        from: usize,
        to: usize,
    ) -> Result<(), ProviderError> {
        let playlist = playlist_id.to_string();
        let client = self.get_client()?;
        client
            .command(commands::MoveInPlaylist::new(&playlist, from, to))
            .await
            .map_err(mpd_err("playlistmove"))
    }

    // --- Favorites and ratings via stickers (Tasks 52-53) ---

    async fn toggle_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        self.require_stickers()?;
        let uri = track_id.to_string();
        let client = self.get_client()?;
        // Check current favorite state
        let is_fav = match client.command(StickerGet::new(&uri, "favorite")).await {
            Ok(s) => s.value == "1",
            Err(e) if is_no_such_sticker(&e) => false,
            Err(e) => return Err(mpd_err("sticker get favorite")(e)),
        };

        if is_fav {
            // Remove favorite sticker
            client
                .command(StickerDelete::new(&uri, "favorite"))
                .await
                .map_err(mpd_err("sticker delete favorite"))?;
            Ok(false)
        } else {
            client
                .command(StickerSet::new(&uri, "favorite", "1"))
                .await
                .map_err(mpd_err("sticker set favorite"))?;
            Ok(true)
        }
    }

    async fn is_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        if !self.stickers_supported() {
            return Ok(false);
        }
        let uri = track_id.to_string();
        let client = self.get_client()?;
        match client.command(StickerGet::new(&uri, "favorite")).await {
            Ok(s) => Ok(s.value == "1"),
            Err(_) => Ok(false),
        }
    }

    async fn set_rating(&self, track_id: &str, rating: u8) -> Result<(), ProviderError> {
        self.require_stickers()?;
        let uri = track_id.to_string();
        let client = self.get_client()?;
        if rating == 0 {
            // Clear rating
            match client.command(StickerDelete::new(&uri, "rating")).await {
                Ok(_) => Ok(()),
                // Already unrated.
                Err(e) if is_no_such_sticker(&e) => Ok(()),
                Err(e) => Err(mpd_err("sticker delete rating")(e)),
            }
        } else {
            let val = rating.min(5).to_string();
            client
                .command(StickerSet::new(&uri, "rating", &val))
                .await
                .map_err(mpd_err("sticker set rating"))
        }
    }

    async fn get_rating(&self, track_id: &str) -> Result<Option<u8>, ProviderError> {
        if !self.stickers_supported() {
            return Ok(None);
        }
        let uri = track_id.to_string();
        let client = self.get_client()?;
        match client.command(StickerGet::new(&uri, "rating")).await {
            Ok(s) => Ok(s.value.parse::<u8>().ok()),
            Err(_) => Ok(None),
        }
    }

    async fn list_favorites(&self) -> Result<Vec<Track>, ProviderError> {
        self.require_stickers()?;
        let client = self.get_client()?;
        // Find all songs with favorite=1 sticker
        let results = client
            .command(StickerFind::new("", "favorite").where_eq("1"))
            .await
            .map_err(mpd_err("sticker find favorite"))?;

        let mut uris: Vec<&String> = results.value.keys().collect();
        uris.sort();
        let mut tracks = Vec::with_capacity(uris.len());
        for uri in uris {
            // Look up each song's metadata
            let expr = filter_expr::eq("file", uri.as_str());
            if let Ok(songs) = client.command(FilterQuery::find(expr)).await {
                for song in &songs {
                    let mut track = song_to_track(&self.provider_id, song);
                    track.is_favorite = true;
                    tracks.push(track);
                }
            }
        }
        Ok(tracks)
    }

    // --- Genre methods (Tasks 54-55) ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_genres(&self) -> Result<Vec<String>, ProviderError> {
        let client = self.get_client()?;
        let genre_list = client
            .command(List::new(Tag::Genre))
            .await
            .map_err(mpd_err("list genre"))?;

        Ok(genre_list.into_iter().filter(|g| !g.is_empty()).collect())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_tracks_by_genre(&self, genre: &str) -> Result<Vec<Track>, ProviderError> {
        let genre_owned = genre.to_string();
        let client = self.get_client()?;
        let expr = filter_expr::eq("Genre", &genre_owned);
        let songs = client
            .command(FilterQuery::find(expr))
            .await
            .map_err(mpd_err("find genre"))?;

        let tracks: Vec<Track> = songs
            .iter()
            .map(|s| song_to_track(&self.provider_id, s))
            .collect();
        Ok(tracks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex as PlMutex;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Minimal fake MPD server tracking stored playlists and a pre-seeded
    /// live queue. Every command line received is forwarded on `tx` so the
    /// test can assert exactly what was sent to the server. `playlistclear`
    /// on a playlist that doesn't exist yet is rejected with an `ACK`, just
    /// like real MPD — it only clears an *existing* stored playlist.
    fn spawn_fake_mpd(
        queue: Vec<String>,
    ) -> (u16, mpsc::Receiver<String>, Arc<PlMutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake MPD listener");
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        let live_queue = Arc::new(PlMutex::new(queue));
        let live_queue_clone = Arc::clone(&live_queue);

        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept fake MPD connection");
            let mut writer = stream.try_clone().expect("clone fake MPD stream");
            let mut reader = BufReader::new(stream);
            writer.write_all(b"OK MPD 0.23.5\n").unwrap();

            let mut playlists: HashMap<String, Vec<String>> = HashMap::new();
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let cmd = line.trim_end().to_string();
                if cmd.is_empty() {
                    continue;
                }
                let _ = tx.send(cmd.clone());

                if cmd == "idle" {
                    // `idle` blocks until `noidle` cancels it; defer the
                    // single combined response to that point.
                    continue;
                } else if cmd == "noidle" {
                    writer.write_all(b"OK\n").unwrap();
                } else if let Some(name) = cmd.strip_prefix("playlistclear ") {
                    if playlists.contains_key(name) {
                        playlists.insert(name.to_string(), Vec::new());
                        writer.write_all(b"OK\n").unwrap();
                    } else {
                        writer
                            .write_all(b"ACK [50@0] {playlistclear} No such playlist\n")
                            .unwrap();
                    }
                } else if let Some(name) = cmd.strip_prefix("save ") {
                    // `save` snapshots the live queue into a new stored
                    // playlist; the live queue itself is left untouched.
                    playlists.insert(name.to_string(), live_queue_clone.lock().clone());
                    writer.write_all(b"OK\n").unwrap();
                } else if let Some(name) = cmd.strip_prefix("rm ") {
                    playlists.remove(name);
                    writer.write_all(b"OK\n").unwrap();
                } else if let Some(name) = cmd.strip_prefix("listplaylistinfo ") {
                    for uri in playlists.get(name).cloned().unwrap_or_default() {
                        writer
                            .write_all(format!("file: {uri}\n").as_bytes())
                            .unwrap();
                    }
                    writer.write_all(b"OK\n").unwrap();
                } else if cmd.starts_with("sticker get") {
                    writer
                        .write_all(b"ACK [5@0] {} unknown command \"sticker\"\n")
                        .unwrap();
                } else {
                    writer.write_all(b"OK\n").unwrap();
                }
            }
        });

        (port, rx, live_queue)
    }

    #[test]
    fn create_playlist_does_not_copy_a_non_empty_live_queue() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let seed_queue = vec!["track-a.mp3".to_string(), "track-b.mp3".to_string()];
        let (port, commands, live_queue) = spawn_fake_mpd(seed_queue.clone());

        let provider = MpdProvider::new(MpdConfig {
            id: "mpd-test".into(),
            name: "Test".into(),
            host: "127.0.0.1".into(),
            port,
            password: None,
        });

        runtime
            .block_on(provider.connect_command())
            .expect("connect to fake MPD");

        let playlist = runtime
            .block_on(provider.create_playlist("new-playlist"))
            .expect("create_playlist should succeed");
        assert_eq!(playlist.track_count, 0);
        assert!(playlist.tracks.is_empty());

        // The server requires `save` (create) before `playlistclear` (wipe)
        // will succeed on a brand-new playlist, so seeing this succeed at
        // all proves both commands were sent in that order.
        let mut saw_save = false;
        let mut saw_playlistclear = false;
        while let Ok(cmd) = commands.try_recv() {
            if cmd == "save new-playlist" {
                saw_save = true;
            }
            if cmd == "playlistclear new-playlist" {
                assert!(saw_save, "playlistclear must be sent after save: {cmd}");
                saw_playlistclear = true;
            }
        }
        assert!(saw_save, "expected a save command");
        assert!(saw_playlistclear, "expected a playlistclear command");

        // The stored playlist ends up genuinely empty...
        let fetched = runtime
            .block_on(provider.get_playlist("new-playlist"))
            .expect("get_playlist should succeed");
        assert!(fetched.tracks.is_empty());
        assert_eq!(fetched.track_count, 0);

        // ...and the live queue was never touched.
        assert_eq!(*live_queue.lock(), seed_queue);
    }

    #[test]
    fn escape_value_leaves_plain_values_untouched() {
        assert_eq!(filter_expr::escape_value("Clic"), "Clic");
    }

    #[test]
    fn escape_value_escapes_embedded_quotes() {
        // Filter-level escaping only: `"` -> `\"`. The upstream bug this
        // replaces instead emitted `\\"` (backslash, backslash, quote) for
        // this exact input, which MPD 0.24 rejects.
        assert_eq!(filter_expr::escape_value("\"Clic\""), "\\\"Clic\\\"");
    }

    #[test]
    fn escape_value_doubles_embedded_backslashes() {
        assert_eq!(filter_expr::escape_value("back\\slash"), "back\\\\slash");
    }

    #[test]
    fn filter_expr_eq_renders_expected_text() {
        assert_eq!(filter_expr::eq("Album", "Clic"), "(Album == \"Clic\")");
        assert_eq!(
            filter_expr::eq("Album", "\"Clic\""),
            "(Album == \"\\\"Clic\\\"\")"
        );
    }

    #[test]
    fn filter_expr_contains_renders_expected_text() {
        assert_eq!(
            filter_expr::contains("any", "foo bar"),
            "(any contains \"foo bar\")"
        );
    }

    #[test]
    fn filter_expr_and_renders_expected_text() {
        let expr = filter_expr::and(&[
            filter_expr::eq("Album", "A"),
            filter_expr::eq("AlbumArtist", "B"),
        ]);
        assert_eq!(expr, "((Album == \"A\") AND (AlbumArtist == \"B\"))");
    }

    #[test]
    fn filter_query_commands_match_raw_commands_built_the_same_way() {
        // `Command::command` must hand the whole expression to
        // `RawCommand::argument` as a single plain argument (letting the
        // protocol layer's own argument escaping apply) rather than
        // re-escaping it or embedding it unescaped.
        let expr = filter_expr::eq("Album", "\"Clic\"");
        let find = FilterQuery::find(expr.clone()).command();
        assert_eq!(find, RawCommand::new("find").argument(expr.as_str()));
        let search = FilterQuery::search(expr.clone()).command();
        assert_eq!(search, RawCommand::new("search").argument(expr.as_str()));
    }

    #[test]
    fn list_album_filtered_command_sends_tag_then_filter_expression() {
        let expr = filter_expr::eq("AlbumArtist", "Foo");
        let actual = ListAlbumFiltered(expr.clone()).command();
        let expected = RawCommand::new("list")
            .argument("Album")
            .argument(expr.as_str());
        assert_eq!(actual, expected);
    }

    /// Regression test for the exact bug this replaces: a literal `"` in
    /// an album name (e.g. the real album titled `"Clic"`) previously
    /// produced wire bytes MPD 0.24 rejected with `ACK [5@0] {} Space
    /// expected after closing '"'`. This asserts the *exact* bytes sent on
    /// the wire, captured from a real TCP connection to a fake MPD server,
    /// match the form verified live against MPD 0.24 to return the
    /// album's songs successfully.
    #[test]
    fn find_expr_sends_the_mpd_accepted_wire_form_for_a_quoted_album_name() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let (port, commands, _live_queue) = spawn_fake_mpd(Vec::new());

        let provider = MpdProvider::new(MpdConfig {
            id: "mpd-test".into(),
            name: "Test".into(),
            host: "127.0.0.1".into(),
            port,
            password: None,
        });

        runtime
            .block_on(provider.connect_command())
            .expect("connect to fake MPD");

        // The fake server ACKs the unrelated sticker probe and replies
        // "OK" with no songs to everything else, so this returns an empty
        // batch — only the wire bytes sent for the `find` command matter.
        let _ = runtime.block_on(provider.browse_albums_batch(&["\"Clic\"".to_string()]));

        let find_cmd = std::iter::from_fn(|| commands.try_recv().ok())
            .find(|cmd| cmd.starts_with("find "))
            .expect("expected a find command to have been sent");

        assert_eq!(find_cmd, "find \"(Album == \\\"\\\\\\\"Clic\\\\\\\"\\\")\"");
    }
}
