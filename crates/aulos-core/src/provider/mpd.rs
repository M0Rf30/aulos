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
    GetPlaylist, GetPlaylists, List, ListAllIn, ReplayGainMode, SaveQueueAsPlaylist, SetRandom,
    SetRepeat, SetReplayGainMode, SetSingle, SingleMode, Status, StickerDelete, StickerFind,
    StickerGet, StickerSet, Update,
};
use mpd_client::protocol::command::Command as RawCommand;
use mpd_client::protocol::response::Frame;
use mpd_client::responses;
use mpd_client::tag::Tag;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Notify;

/// Upper bound for the whole connect sequence (TCP, greeting, password).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Upper bound for one ordinary command. A server that accepted the command
/// and went silent (suspended laptop on the other end, dropped Wi-Fi) would
/// otherwise block the caller for as long as the kernel keeps the socket.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Upper bound for a command that streams the whole database (`listallinfo`):
/// on a large library over a slow link this legitimately takes a while.
const BULK_TIMEOUT: Duration = Duration::from_secs(180);

/// Idle time before the kernel starts probing a quiet MPD socket. The idle
/// connection sits silent for hours, so without probes a half-open link (NAT
/// entry expired, peer gone) is never noticed and the library appears frozen.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(30);
/// Interval between keepalive probes.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// How long written data may stay unacknowledged before the kernel drops the
/// connection (Linux/Android `TCP_USER_TIMEOUT`).
#[cfg(any(target_os = "linux", target_os = "android"))]
const USER_TIMEOUT: Duration = Duration::from_secs(45);

/// Songs per `find` when resolving favorites: keeps each filter expression
/// well below MPD's command-length limit.
const FAVORITES_CHUNK: usize = 50;

/// Album name of songs that carry no Album tag.
const UNKNOWN_ALBUM: &str = "Unknown Album";

/// Per-provider "the command connection broke, reconnect" signal. The idle
/// stream waits on it next to its own events, so a command link that died
/// while the idle link is still fine (or the other way round) is repaired by
/// the same reconnect loop. `Notify` keeps one permit: a request that lands
/// while the loop is busy is not lost.
pub(super) fn reconnect_signal(provider_id: &str) -> Arc<Notify> {
    static SIGNALS: LazyLock<std::sync::Mutex<HashMap<String, Arc<Notify>>>> =
        LazyLock::new(Default::default);
    let mut map = SIGNALS.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(map.entry(provider_id.to_owned()).or_default())
}

/// Whether a failed command means the connection itself is gone (as opposed
/// to MPD rejecting the one command).
pub(super) fn link_is_gone(e: &mpd_client::client::CommandError) -> bool {
    use mpd_client::client::CommandError;
    matches!(
        e,
        CommandError::ConnectionClosed | CommandError::Protocol(_)
    )
}

/// TCP options for an MPD socket: keepalive and user timeout so dead links
/// are detected by the kernel, `TCP_NODELAY` so tiny commands are not held
/// back. Failures are logged, not fatal: the connection works without them.
fn configure_socket(stream: &TcpStream) {
    let sock = socket2::SockRef::from(stream);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(KEEPALIVE_IDLE)
        .with_interval(KEEPALIVE_INTERVAL);
    if let Err(e) = sock.set_tcp_keepalive(&keepalive) {
        tracing::warn!("MPD: could not enable TCP keepalive: {e}");
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Err(e) = sock.set_tcp_user_timeout(Some(USER_TIMEOUT)) {
        tracing::warn!("MPD: could not set TCP user timeout: {e}");
    }
    if let Err(e) = stream.set_nodelay(true) {
        tracing::warn!("MPD: could not set TCP_NODELAY: {e}");
    }
}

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

    /// `((a) OR (b) OR ...)`. `parts` are expected to already be
    /// parenthesized (e.g. produced by [`eq`] or [`contains`]).
    pub(super) fn or(parts: &[String]) -> String {
        format!("({})", parts.join(" OR "))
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
            configure_socket(&stream);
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
        let stickers_ok =
            match crate::task::timeout(COMMAND_TIMEOUT, client.command(AvailableCommands)).await {
                Ok(Ok(cmds)) => cmds.iter().any(|c| c == "sticker"),
                Ok(Err(e)) => {
                    tracing::warn!("MPD `commands` failed, assuming no stickers: {e}");
                    false
                }
                Err(_) => {
                    tracing::warn!("MPD `commands` timed out, assuming no stickers");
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

    /// Run `cmd` on `client` within `limit`. A timeout or a dead link means
    /// the connection can no longer be trusted: it is dropped from the
    /// provider and the idle stream is asked to reconnect, so the next call
    /// fails fast with `NotConnected` instead of hanging again. A timeout is
    /// reported as [`CommandError::ConnectionClosed`] (the link is closed
    /// from this side).
    ///
    /// [`CommandError::ConnectionClosed`]: mpd_client::client::CommandError::ConnectionClosed
    async fn run<C: Command>(
        &self,
        client: &Client,
        limit: Duration,
        cmd: C,
    ) -> Result<C::Response, mpd_client::client::CommandError> {
        match crate::task::timeout(limit, client.command(cmd)).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(e)) => {
                if link_is_gone(&e) {
                    self.link_lost(&e.to_string());
                }
                Err(e)
            }
            Err(_) => {
                self.link_lost(&format!("no answer within {} s", limit.as_secs()));
                Err(mpd_client::client::CommandError::ConnectionClosed)
            }
        }
    }

    /// [`run`](Self::run) on the current command connection, with the error
    /// labeled by `op`.
    async fn exec_within<C: Command>(
        &self,
        limit: Duration,
        op: &str,
        cmd: C,
    ) -> Result<C::Response, ProviderError> {
        let client = self.get_client()?;
        self.run(&client, limit, cmd).await.map_err(mpd_err(op))
    }

    /// [`exec_within`](Self::exec_within) with the ordinary command timeout.
    async fn exec<C: Command>(&self, op: &str, cmd: C) -> Result<C::Response, ProviderError> {
        self.exec_within(COMMAND_TIMEOUT, op, cmd).await
    }

    /// Forget the command connection and ask the idle stream to reconnect.
    fn link_lost(&self, why: &str) {
        tracing::warn!(
            "MPD provider '{}': command connection lost ({why})",
            self.config.id
        );
        *self.client.lock() = None;
        reconnect_signal(&self.config.id).notify_one();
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

    /// Every album of the server, built from ONE `listallinfo` pass: the
    /// whole library arrives in a single response instead of one `find` per
    /// album (thousands of round trips on a large library), and an album
    /// cannot disappear between a name listing and its lookup.
    ///
    /// Albums are told apart by (name, album artist): same-titled albums by
    /// different artists (e.g. "Greatest Hits") stay separate. Songs without
    /// an Album tag are grouped under "Unknown Album" per album artist.
    pub async fn browse_albums_listing(&self) -> Result<Vec<Album>, ProviderError> {
        let songs = self
            .exec_within(BULK_TIMEOUT, "listallinfo", ListAllIn::root())
            .await?;
        Ok(albums_from_songs(&self.provider_id, &songs))
    }

    /// Query MPD status.
    pub async fn status(&self) -> Result<responses::Status, ProviderError> {
        self.exec("status", Status).await
    }

    /// Query current song (async).
    pub async fn current_song_async(
        &self,
    ) -> Result<Option<responses::SongInQueue>, ProviderError> {
        self.exec("currentsong", CurrentSong).await
    }

    // --- MPD state control methods (Tasks 56-59) ---

    /// Send `random 0/1` to MPD.
    pub async fn send_random(&self, enabled: bool) -> Result<(), ProviderError> {
        self.exec("random", SetRandom(enabled)).await
    }

    /// Send `repeat 0/1` to MPD.
    pub async fn send_repeat(&self, enabled: bool) -> Result<(), ProviderError> {
        self.exec("repeat", SetRepeat(enabled)).await
    }

    /// Send `single 0/1/oneshot` to MPD.
    pub async fn send_single(&self, mode: SingleMode) -> Result<(), ProviderError> {
        self.exec("single", SetSingle(mode)).await
    }

    /// Send `crossfade <seconds>` to MPD.
    pub async fn send_crossfade(&self, seconds: u64) -> Result<(), ProviderError> {
        self.exec("crossfade", Crossfade(Duration::from_secs(seconds)))
            .await
    }

    /// Send `replay_gain_mode` to MPD.
    pub async fn send_replay_gain_mode(&self, mode: ReplayGainMode) -> Result<(), ProviderError> {
        self.exec("replay_gain_mode", SetReplayGainMode(mode)).await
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

/// Group listed songs into albums by (album name, album artist), sorted by
/// name then artist. The cover source is the first track in disc/track order.
fn albums_from_songs(provider_id: &Arc<str>, songs: &[responses::Song]) -> Vec<Album> {
    let mut groups: HashMap<(String, String), Vec<Track>> = HashMap::new();
    for song in songs {
        let track = song_to_track(provider_id, song);
        groups
            .entry((track.album.clone(), track.album_artist.clone()))
            .or_default()
            .push(track);
    }
    let mut albums: Vec<Album> = groups
        .into_iter()
        .map(|((name, _), mut tracks)| {
            Track::sort_by_disc_and_track(&mut tracks);
            let cover_source = tracks
                .first()
                .map(|t| CoverSource::MpdAlbumArt(t.source_uri.clone()));
            Album::from_tracks(name, tracks, cover_source)
        })
        .collect();
    albums.sort_by(|a, b| a.name.cmp(&b.name).then(a.artist.cmp(&b.artist)));
    albums
}

/// Group albums under their album artist (the artist view of the very same
/// albums the library shows, so the two can never disagree).
fn artists_from_albums(albums: Vec<Album>) -> Vec<Artist> {
    let mut by_artist: HashMap<String, Vec<Arc<Album>>> = HashMap::new();
    for album in albums {
        by_artist
            .entry(album.artist.clone())
            .or_default()
            .push(Arc::new(album));
    }
    let mut artists: Vec<Artist> = by_artist
        .into_iter()
        .map(|(name, mut albums)| {
            albums.sort_by_key(|a| a.year);
            Artist::new(name, albums)
        })
        .collect();
    artists.sort_by(|a, b| a.name.cmp(&b.name));
    artists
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
        self.browse_albums_listing().await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_artists(&self) -> Result<Vec<Artist>, ProviderError> {
        Ok(artists_from_albums(self.browse_albums_listing().await?))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn browse_tracks(&self) -> Result<Vec<Track>, ProviderError> {
        // `listallinfo` returns every song from the root.
        let songs = self
            .exec_within(BULK_TIMEOUT, "listallinfo", ListAllIn::root())
            .await?;

        let mut tracks: Vec<Track> = songs
            .iter()
            .map(|s| song_to_track(&self.provider_id, s))
            .collect();
        tracks.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(tracks)
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn search(&self, query: &str) -> Result<Vec<Track>, ProviderError> {
        // `any contains` searches every tag; `search` (unlike `find`)
        // matches case-insensitively.
        let expr = filter_expr::contains("any", query);
        let songs = self.exec("search", FilterQuery::search(expr)).await?;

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

        match crate::task::timeout(COMMAND_TIMEOUT, client.album_art(uri)).await {
            Ok(Ok(Some((data, _mime)))) => Ok(Some(data.to_vec())),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(e)) => {
                tracing::warn!("Failed to get MPD album art for {uri}: {e}");
                Ok(None)
            }
            Err(_) => {
                tracing::warn!("MPD album art for {uri} timed out");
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

        // The playing song carries a decoded `Format` and the only
        // moment MPD reports a bitrate; any other song is looked up in
        // the database.
        let current = self
            .exec("currentsong", CurrentSong)
            .await?
            .filter(|queued| queued.song.url == uri);
        if let Some(queued) = current {
            let bitrate = self.exec("status", Status).await?.bitrate;
            return Ok(Some(song_to_tech_info(&queued.song, bitrate)));
        }

        let found = self
            .exec("find", FilterQuery::find(filter_expr::eq("file", &uri)))
            .await?;
        Ok(found.first().map(|song| song_to_tech_info(song, None)))
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn sync_library(&self, _progress: Arc<ScanProgress>) -> Result<usize, ProviderError> {
        self.exec("update", Update::new()).await?;
        Ok(0)
    }

    // --- Playlist methods (Tasks 47-51) ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_playlists(&self) -> Result<Vec<Playlist>, ProviderError> {
        let playlists = self.exec("listplaylists", GetPlaylists).await?;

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
        let songs = self
            .exec("listplaylistinfo", GetPlaylist(&id_owned))
            .await?;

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
        // MPD's `playlistclear` only clears an *existing* stored
        // playlist — it does not reliably create one. `save` creates
        // the playlist (as a snapshot of the live queue, which is left
        // untouched), then `playlistclear` wipes that snapshot so the
        // stored playlist ends up genuinely empty regardless of what
        // was in the queue. If the clear fails, best-effort delete the
        // playlist `save` just created so we don't leave a non-empty
        // one behind.
        self.exec("save", SaveQueueAsPlaylist(&name_owned)).await?;

        if let Err(e) = self.exec("playlistclear", ClearPlaylist(&name_owned)).await {
            let _ = self.exec("rm", DeletePlaylist(&name_owned)).await;
            return Err(e);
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
        self.exec("rm", DeletePlaylist(&id_owned)).await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn rename_playlist(&self, id: &str, new_name: &str) -> Result<(), ProviderError> {
        let id_owned = id.to_string();
        let new_name_owned = new_name.to_string();
        self.exec(
            "rename",
            commands::RenamePlaylist::new(&id_owned, &new_name_owned),
        )
        .await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn add_to_playlist(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), ProviderError> {
        let playlist_owned = playlist_id.to_string();
        let uris: Vec<String> = track_ids.to_vec();
        for uri in &uris {
            self.exec("playlistadd", AddToPlaylist::new(&playlist_owned, uri))
                .await?;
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
        self.exec(
            "playlistdelete",
            commands::RemoveFromPlaylist::position(&playlist, index),
        )
        .await
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn move_in_playlist(
        &self,
        playlist_id: &str,
        from: usize,
        to: usize,
    ) -> Result<(), ProviderError> {
        let playlist = playlist_id.to_string();
        self.exec(
            "playlistmove",
            commands::MoveInPlaylist::new(&playlist, from, to),
        )
        .await
    }

    // --- Favorites and ratings via stickers (Tasks 52-53) ---

    async fn toggle_favorite(&self, track_id: &str) -> Result<bool, ProviderError> {
        self.require_stickers()?;
        let uri = track_id.to_string();
        let client = self.get_client()?;
        // Check current favorite state
        let is_fav = match self
            .run(&client, COMMAND_TIMEOUT, StickerGet::new(&uri, "favorite"))
            .await
        {
            Ok(s) => s.value == "1",
            Err(e) if is_no_such_sticker(&e) => false,
            Err(e) => return Err(mpd_err("sticker get favorite")(e)),
        };

        if is_fav {
            // Remove favorite sticker
            self.run(
                &client,
                COMMAND_TIMEOUT,
                StickerDelete::new(&uri, "favorite"),
            )
            .await
            .map_err(mpd_err("sticker delete favorite"))?;
            Ok(false)
        } else {
            self.run(
                &client,
                COMMAND_TIMEOUT,
                StickerSet::new(&uri, "favorite", "1"),
            )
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
        match self
            .run(&client, COMMAND_TIMEOUT, StickerGet::new(&uri, "favorite"))
            .await
        {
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
            match self
                .run(&client, COMMAND_TIMEOUT, StickerDelete::new(&uri, "rating"))
                .await
            {
                Ok(_) => Ok(()),
                // Already unrated.
                Err(e) if is_no_such_sticker(&e) => Ok(()),
                Err(e) => Err(mpd_err("sticker delete rating")(e)),
            }
        } else {
            let val = rating.min(5).to_string();
            self.run(
                &client,
                COMMAND_TIMEOUT,
                StickerSet::new(&uri, "rating", &val),
            )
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
        match self
            .run(&client, COMMAND_TIMEOUT, StickerGet::new(&uri, "rating"))
            .await
        {
            Ok(s) => Ok(s.value.parse::<u8>().ok()),
            Err(_) => Ok(None),
        }
    }

    async fn list_favorites(&self) -> Result<Vec<Track>, ProviderError> {
        self.require_stickers()?;
        // Find all songs with favorite=1 sticker
        let results = self
            .exec(
                "sticker find favorite",
                StickerFind::new("", "favorite").where_eq("1"),
            )
            .await?;

        let mut uris: Vec<&String> = results.value.keys().collect();
        uris.sort();
        let mut tracks = Vec::with_capacity(uris.len());
        // One `find` per chunk of files (an OR of exact matches) instead of
        // one per favorite; a failure is an error, not a silently shorter list.
        for chunk in uris.chunks(FAVORITES_CHUNK) {
            let terms: Vec<String> = chunk
                .iter()
                .map(|uri| filter_expr::eq("file", uri))
                .collect();
            let songs = self
                .exec("find favorites", FilterQuery::find(filter_expr::or(&terms)))
                .await?;
            for song in &songs {
                let mut track = song_to_track(&self.provider_id, song);
                track.is_favorite = true;
                tracks.push(track);
            }
        }
        tracks.sort_by(|a, b| a.source_uri.cmp(&b.source_uri));
        Ok(tracks)
    }

    // --- Genre methods (Tasks 54-55) ---

    #[tracing::instrument(skip(self), level = "debug")]
    async fn list_genres(&self) -> Result<Vec<String>, ProviderError> {
        let genre_list = self.exec("list genre", List::new(Tag::Genre)).await?;

        Ok(genre_list.into_iter().filter(|g| !g.is_empty()).collect())
    }

    #[tracing::instrument(skip(self), level = "debug")]
    async fn get_tracks_by_genre(&self, genre: &str) -> Result<Vec<Track>, ProviderError> {
        let genre_owned = genre.to_string();
        let expr = filter_expr::eq("Genre", &genre_owned);
        let songs = self.exec("find genre", FilterQuery::find(expr)).await?;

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
    use futures::FutureExt;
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
    fn filter_expr_or_renders_expected_text() {
        let expr = filter_expr::or(&[
            filter_expr::eq("file", "a.flac"),
            filter_expr::eq("file", "b \"x\".flac"),
        ]);
        assert_eq!(
            expr,
            "((file == \"a.flac\") OR (file == \"b \\\"x\\\".flac\"))"
        );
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
        // list — only the wire bytes sent for the `find` command matter.
        let _ = runtime.block_on(provider.get_tracks_by_genre("\"Clic\""));

        let find_cmd = std::iter::from_fn(|| commands.try_recv().ok())
            .find(|cmd| cmd.starts_with("find "))
            .expect("expected a find command to have been sent");

        assert_eq!(find_cmd, "find \"(Genre == \\\"\\\\\\\"Clic\\\\\\\"\\\")\"");
    }

    /// What a scripted fake MPD does with one command line.
    enum Reply {
        /// Answer with these bytes.
        Text(&'static str),
        /// Close the socket without answering.
        Close,
        /// Never answer.
        Hang,
    }

    /// Fake MPD accepting any number of connections. `script(connection_index,
    /// command)` decides each reply; `idle` is held open without a reply.
    fn spawn_scripted_mpd(script: impl Fn(usize, &str) -> Reply + Send + Sync + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind scripted MPD listener");
        let port = listener.local_addr().unwrap().port();
        let script = Arc::new(script);
        std::thread::spawn(move || {
            for (index, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { break };
                let script = Arc::clone(&script);
                std::thread::spawn(move || {
                    let mut writer = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    writer.write_all(b"OK MPD 0.23.5\n").unwrap();
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            break;
                        }
                        // Arguments may or may not be quoted on the wire.
                        let cmd = line.trim_end().replace('"', "");
                        // The client opens with `idle` and cancels it before
                        // its first command: `idle` is answered by `noidle`.
                        match cmd.as_str() {
                            "idle" => continue,
                            "noidle" => {
                                writer.write_all(b"OK\n").unwrap();
                                continue;
                            }
                            _ => {}
                        }
                        match script(index, &cmd) {
                            Reply::Text(text) => writer.write_all(text.as_bytes()).unwrap(),
                            Reply::Close => break,
                            Reply::Hang => std::thread::sleep(Duration::from_secs(30)),
                        }
                    }
                });
            }
        });
        port
    }

    fn provider_for(port: u16, id: &str) -> MpdProvider {
        MpdProvider::new(MpdConfig {
            id: id.into(),
            name: "Test".into(),
            host: "127.0.0.1".into(),
            port,
            password: None,
        })
    }

    #[test]
    fn albums_come_from_one_listallinfo_and_split_by_album_artist() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let counts = Arc::new(PlMutex::new((0usize, 0usize)));
        let seen = Arc::clone(&counts);
        let port = spawn_scripted_mpd(move |_, cmd| {
            if cmd == "listallinfo" {
                seen.lock().0 += 1;
                Reply::Text(
                    "file: x/02.flac\nTitle: Two\nArtist: X\nAlbum: Greatest Hits\n\
                     AlbumArtist: X\nTrack: 2\nduration: 100\n\
                     file: y/01.flac\nTitle: Other\nArtist: Y\nAlbum: Greatest Hits\n\
                     AlbumArtist: Y\nTrack: 1\nduration: 90\n\
                     file: x/01.flac\nTitle: One\nArtist: X\nAlbum: Greatest Hits\n\
                     AlbumArtist: X\nTrack: 1\nduration: 80\n\
                     file: z/loose.mp3\nTitle: Loose\nArtist: Z\nduration: 10\nOK\n",
                )
            } else {
                seen.lock().1 += 1;
                Reply::Text("OK\n")
            }
        });
        let provider = provider_for(port, "mpd-albums");
        runtime.block_on(provider.connect_command()).unwrap();

        let albums = runtime.block_on(provider.browse_albums()).unwrap();
        let summary: Vec<(String, String, Vec<String>)> = albums
            .iter()
            .map(|a| {
                (
                    a.name.clone(),
                    a.artist.clone(),
                    a.tracks.iter().map(|t| t.title.clone()).collect(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    "Greatest Hits".to_owned(),
                    "X".to_owned(),
                    vec!["One".to_owned(), "Two".to_owned()]
                ),
                (
                    "Greatest Hits".to_owned(),
                    "Y".to_owned(),
                    vec!["Other".to_owned()]
                ),
                (
                    "Unknown Album".to_owned(),
                    "Z".to_owned(),
                    vec!["Loose".to_owned()]
                ),
            ]
        );
        // The artist view is the same albums, grouped.
        let artists = runtime.block_on(provider.browse_artists()).unwrap();
        let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["X", "Y", "Z"]);
        assert_eq!(
            counts.lock().0,
            2,
            "one listallinfo per browse, no per-album finds"
        );
        assert_eq!(
            counts.lock().1,
            1,
            "only the `commands` probe besides listallinfo"
        );
    }

    #[test]
    fn a_dropped_command_socket_is_dropped_signalled_and_recoverable() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // The first connection dies on the first real command; later ones work.
        let port = spawn_scripted_mpd(|connection, cmd| match (connection, cmd) {
            (0, "list Genre") => Reply::Close,
            (_, "list Genre") => Reply::Text("Genre: Rock\nOK\n"),
            _ => Reply::Text("OK\n"),
        });
        let provider = provider_for(port, "mpd-dropped-link");
        runtime.block_on(provider.connect_command()).unwrap();
        let signal = reconnect_signal("mpd-dropped-link");

        assert!(runtime.block_on(provider.list_genres()).is_err());
        assert!(
            provider.client_clone().is_none(),
            "dead client must be forgotten"
        );
        assert!(
            runtime.block_on(async { signal.notified().now_or_never().is_some() }),
            "the idle loop must be asked to reconnect"
        );
        // Until the reconnect, calls fail fast instead of using the dead link.
        assert!(matches!(
            runtime.block_on(provider.list_genres()),
            Err(ProviderError::NotConnected(_))
        ));

        runtime.block_on(provider.connect_command()).unwrap();
        assert_eq!(
            runtime.block_on(provider.list_genres()).unwrap(),
            vec!["Rock".to_owned()]
        );
    }

    #[test]
    fn a_silent_server_times_out_and_forces_a_reconnect() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let port = spawn_scripted_mpd(|_, cmd| {
            if cmd == "list Genre" {
                Reply::Hang
            } else {
                Reply::Text("OK\n")
            }
        });
        let provider = provider_for(port, "mpd-silent");
        runtime.block_on(provider.connect_command()).unwrap();
        let client = provider.get_client().unwrap();

        let started = std::time::Instant::now();
        let result = runtime.block_on(provider.run(
            &client,
            Duration::from_millis(200),
            List::new(Tag::Genre),
        ));
        assert!(result.is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(provider.client_clone().is_none());
        assert!(runtime.block_on(async {
            reconnect_signal("mpd-silent")
                .notified()
                .now_or_never()
                .is_some()
        }));
    }
}
