// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

use super::library::Reload;
use super::{Session, SessionUpdate};
use crate::config::edit_state::{MpdEditState, SubsonicEditState};
use crate::config::{self, Config, MpdConfigEntry, SubsonicConfigEntry};
use crate::credentials::KeyringPasswords;
use crate::fl;
use crate::library::LibraryDb;
use crate::player::PlaybackState;
use crate::provider::MusicProvider;
use crate::provider::local::LocalProvider;
#[cfg(not(target_arch = "wasm32"))]
use crate::provider::mpd::{MpdConfig, MpdProvider};
use crate::provider::mpd_events::{IdleAction, IdleSubsystem, idle_action};
use crate::provider::subsonic::{SubsonicConfig, SubsonicProvider};
use crate::provider::{ProviderError, ProviderRegistry, ProviderType};
use crate::task::Effect;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// A Subsonic server that could not be constructed: `(name, reason)`.
pub type ProviderInitError = (String, String);

/// The registered music providers and which one is active.
pub struct ProvidersState {
    pub registry: ProviderRegistry,
    /// Shared references to MPD providers for idle event subscriptions.
    #[cfg(not(target_arch = "wasm32"))]
    pub mpd_providers: Vec<Arc<MpdProvider>>,
    /// Bumped each time the MPD providers are rebuilt (`reinit_mpd`).
    /// Part of the MPD background-stream keys, so streams holding the
    /// previous providers are replaced instead of kept running on them.
    #[cfg(not(target_arch = "wasm32"))]
    pub mpd_generation: u64,
    /// Bumped each time an MPD provider (re)connects. Part of the MPD status
    /// poll key only: the poll holds a client clone that dies with the
    /// connection, so it must restart. The idle stream is keyed by
    /// `mpd_generation` instead, since restarting it would reconnect again.
    #[cfg(not(target_arch = "wasm32"))]
    pub mpd_connections: u64,
    /// Shared references to Subsonic providers for scrobbling.
    pub subsonic_providers: Vec<Arc<SubsonicProvider>>,
    /// Ordered list of (provider_id, display_name) for the selector dropdown.
    pub provider_list: Vec<(String, String)>,
    /// Index of the active provider in `provider_list`.
    pub active_index: Option<usize>,
    /// Set once the user explicitly picks a provider. Guards the
    /// startup-restoration logic in the MPD-connected handler so a later
    /// reconnect of a previously-active MPD server never overrides a manual
    /// switch away from it.
    pub manually_switched: bool,
    /// Editing state of the configured MPD servers (settings cards).
    pub mpd_edit_states: Vec<MpdEditState>,
    /// Last connection-test / connection status text per MPD card.
    pub mpd_connection_status: Vec<Option<String>>,
    /// Editing state of the configured Subsonic servers.
    pub subsonic_edit_states: Vec<SubsonicEditState>,
    /// Last connection-test status text per Subsonic card.
    pub subsonic_connection_status: Vec<Option<String>>,
    /// Last failure per provider id (MPD connect failure, failed connection
    /// test, Subsonic construction error); cleared when the provider
    /// connects or a test succeeds. Drives the sidebar status dots.
    pub provider_errors: HashMap<String, String>,
}

/// Health of one provider, for the sidebar status dots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub id: String,
    pub name: String,
    /// Whether it is the provider the library is browsing.
    pub active: bool,
    /// The last failure, `None` while the provider is healthy or untested.
    pub error: Option<String>,
}

/// How reachable a source is, for the switcher chip and the Home page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceHealth {
    /// Healthy, or not known to fail.
    Online,
    /// An MPD server not connected yet, or a remote library still loading
    /// its first data.
    Connecting,
    /// The last connection or library load failed, with the reason.
    Offline(String),
}

/// One entry of the source switcher: a registered provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInfo {
    /// Row in [`ProvidersState::provider_list`], for
    /// [`Session::switch_provider`].
    pub index: usize,
    pub id: String,
    pub name: String,
    pub kind: ProviderType,
    pub active: bool,
    pub health: SourceHealth,
}

/// What switching to another source does to the player; see
/// [`plan_source_switch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceSwitch {
    /// Both sources play through the local engine: the player, its queue and
    /// the current track carry on, and only the browsed library changes.
    KeepPlayer,
    /// The playback backend changes and nothing is playing: swap the player.
    ReplacePlayer,
    /// The playback backend changes while a track plays or is paused:
    /// switching stops it, so the user is asked first.
    ConfirmStop,
}

/// Decides what a switch from a `from` source to a `to` one does to the
/// player. Local files and Subsonic streams both play through the local
/// engine, and every queued track resolves its stream, cover and server
/// calls through its own provider, so they can swap freely under a playing
/// queue. MPD plays on its server through a backend bound to one client, so
/// moving to or from it (or between two MPD servers) needs a new player.
/// `playing` is whether a track is playing or paused.
#[must_use]
pub fn plan_source_switch(from: ProviderType, to: ProviderType, playing: bool) -> SourceSwitch {
    if from != ProviderType::Mpd && to != ProviderType::Mpd {
        SourceSwitch::KeepPlayer
    } else if playing {
        SourceSwitch::ConfirmStop
    } else {
        SourceSwitch::ReplacePlayer
    }
}

/// The health of a source from what is known about it. `connected` is
/// whether an MPD server's command connection is up (`true` for every other
/// kind), `loading_first_data` whether it is the active source with a
/// library load running and nothing loaded yet.
fn source_health(
    error: Option<&str>,
    kind: ProviderType,
    connected: bool,
    loading_first_data: bool,
) -> SourceHealth {
    if let Some(error) = error {
        SourceHealth::Offline(error.to_owned())
    } else if (kind == ProviderType::Mpd && !connected)
        || (kind != ProviderType::Local && loading_first_data)
    {
        SourceHealth::Connecting
    } else {
        SourceHealth::Online
    }
}

/// The keyring to build a server from: `Some` of the passwords read, or of
/// an empty set for a server whose password is not in the keyring; `None`
/// when the server must wait for the keyring read.
fn server_password(
    in_keyring: bool,
    keyring: Option<&KeyringPasswords>,
) -> Option<&KeyringPasswords> {
    static NONE: std::sync::LazyLock<KeyringPasswords> =
        std::sync::LazyLock::new(KeyringPasswords::default);
    if in_keyring { keyring } else { Some(&NONE) }
}

/// Runs `job` (keyring and database work) on the blocking pool over the new
/// server list, then reads the keyring passwords of the servers that keep
/// theirs there. A job lost to a panic hands back the list untouched.
async fn run_server_job<E: KeyringServer + Clone + Send + 'static>(
    servers: Vec<E>,
    job: impl FnOnce(&mut Vec<E>) + Send + 'static,
) -> (Vec<E>, KeyringPasswords) {
    let fallback = servers.clone();
    crate::task::spawn_blocking(move || {
        let mut servers = servers;
        job(&mut servers);
        let passwords = KeyringPasswords::load(
            servers
                .iter()
                .filter(|e| e.in_keyring())
                .map(KeyringServer::id),
        );
        (servers, passwords)
    })
    .await
    .unwrap_or_else(|_| (fallback, KeyringPasswords::default()))
}

/// Reads the keyring password of one card in the background.
fn read_card_password(in_keyring: bool, id: &str) -> Effect<ProviderEvent> {
    if !in_keyring {
        return Effect::none();
    }
    let id = id.to_owned();
    Effect::future(async move {
        let passwords = crate::task::spawn_blocking(move || KeyringPasswords::load([id.as_str()]))
            .await
            .unwrap_or_default();
        ProviderEvent::CardPasswordRead(passwords)
    })
}

/// A configured server whose password may live in the keyring.
trait KeyringServer {
    fn id(&self) -> &str;
    fn in_keyring(&self) -> bool;
}

impl KeyringServer for MpdConfigEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn in_keyring(&self) -> bool {
        self.password_in_keyring
    }
}

impl KeyringServer for SubsonicConfigEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn in_keyring(&self) -> bool {
        self.password_in_keyring
    }
}

/// Async results of the provider workflows; feed them to
/// [`ProvidersState::apply_event`].
#[derive(Debug, Clone)]
pub enum ProviderEvent {
    /// Result of testing the connection of MPD card `0`.
    MpdTestResult(usize, Result<(), String>),
    /// Result of testing the connection of Subsonic card `0`.
    SubsonicTestResult(usize, Result<(), ProviderError>),
    /// The keyring passwords of the servers configured at launch were read
    /// (see [`Session::resolve_server_passwords`]).
    PasswordsResolved(KeyringPasswords),
    /// The keyring password of a card reset by
    /// [`Session::reset_mpd_card`] / [`Session::reset_subsonic_card`] was read.
    CardPasswordRead(KeyringPasswords),
    /// A server scan was requested: the server's name, or why it was not.
    SubsonicScanRequested(Result<String, String>),
    /// An MPD server was saved or removed and its password handled in the
    /// keyring: `servers` is the new list, to adopt and re-register.
    MpdServersChanged {
        servers: Vec<MpdConfigEntry>,
        passwords: KeyringPasswords,
    },
    /// Same as [`Self::MpdServersChanged`] for the Subsonic servers.
    SubsonicServersChanged {
        servers: Vec<SubsonicConfigEntry>,
        passwords: KeyringPasswords,
    },
}

/// The outcome of re-registering Subsonic providers: servers that failed to
/// construct (for the UI to surface) and the library reload to run.
#[must_use]
pub struct ProviderReinit {
    pub reload: Reload,
    pub errors: Vec<ProviderInitError>,
}

/// What the UI must do after an MPD server connected.
#[must_use]
pub struct MpdConnected {
    /// Swap the player's backend for the (now connected) active MPD
    /// provider.
    pub recreate_player: bool,
    pub reload: Reload,
}

/// What to do about an MPD idle event.
#[must_use]
pub enum MpdIdleOutcome {
    Ignore,
    Reload(Reload),
    ReloadPlaylists,
}

/// Opens the library database, setting a damaged file aside for a fresh one
/// (the string is what to tell the user then), and schedules today's backup.
#[cfg(not(target_arch = "wasm32"))]
fn open_library(path: &std::path::Path) -> Result<(LibraryDb, Option<String>), String> {
    let (db, recovered) = LibraryDb::open_or_recover(path)?;
    let notice = recovered.map(|r| {
        crate::fl!(
            "library-database-recovered",
            file = r.kept_as.display().to_string(),
            backups = crate::paths::backups_dir().display().to_string(),
            reason = r.reason
        )
    });
    let path = path.to_path_buf();
    // `VACUUM INTO` of a large library takes a moment: not on the thread
    // that is starting the app.
    let spawned = std::thread::Builder::new()
        .name("library-backup".to_owned())
        .spawn(move || {
            let result = LibraryDb::open(&path).and_then(|db| {
                if db.track_count(None) == 0 {
                    return Ok(None);
                }
                db.daily_backup(
                    &crate::paths::backups_dir(),
                    crate::library::DAILY_BACKUPS_KEPT,
                )
            });
            match result {
                Ok(Some(file)) => tracing::info!("Library backup written to {}", file.display()),
                Ok(None) => {}
                Err(e) => tracing::warn!("Library backup failed: {e}"),
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("Library backup not started: {e}");
    }
    Ok((db, notice))
}

/// The browser's database lives in the page's storage: nothing to recover
/// or back up as a file.
#[cfg(target_arch = "wasm32")]
fn open_library(path: &std::path::Path) -> Result<(LibraryDb, Option<String>), String> {
    LibraryDb::open(path).map(|db| (db, None))
}

/// Opens the library database at `db_path` and registers the local provider
/// on it. What the user must be told comes back as init errors: a damaged
/// database that was set aside for a new one (the local provider then runs
/// on the new one), or a database that could not be opened at all (then
/// there is no local provider).
fn register_library(
    registry: &mut ProviderRegistry,
    db_path: &std::path::Path,
    music_dirs: &[std::path::PathBuf],
) -> Vec<ProviderInitError> {
    match open_library(db_path) {
        Ok((db, recovered)) => {
            registry.register(Arc::new(LocalProvider::new(db, music_dirs.to_vec())));
            recovered
                .map(|notice| (crate::fl!("library-database"), notice))
                .into_iter()
                .collect()
        }
        Err(reason) => {
            tracing::error!("Failed to open library database: {reason}");
            vec![(crate::fl!("library-database"), reason)]
        }
    }
}

impl ProvidersState {
    /// Opens the library database, registers the local provider plus one
    /// MPD/Subsonic provider per configured server (browsing returns
    /// `NotConnected` until the connection is established), and restores the
    /// provider that was active at the last exit.
    pub(super) fn new(config: &Config) -> (Self, Vec<ProviderInitError>) {
        let db_path = crate::paths::library_db_path();
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).ok();
        }

        let mut registry = ProviderRegistry::new();
        let library_errors = register_library(&mut registry, &db_path, &config.music_dirs);

        let mut state = Self {
            registry,
            #[cfg(not(target_arch = "wasm32"))]
            mpd_providers: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            mpd_generation: 0,
            #[cfg(not(target_arch = "wasm32"))]
            mpd_connections: 0,
            subsonic_providers: Vec::new(),
            provider_list: Vec::new(),
            active_index: None,
            manually_switched: false,
            mpd_edit_states: Vec::new(),
            mpd_connection_status: Vec::new(),
            subsonic_edit_states: Vec::new(),
            subsonic_connection_status: Vec::new(),
            provider_errors: HashMap::new(),
        };
        // Servers whose password lives in the keyring are registered once
        // it is read (see `Session::resolve_server_passwords`): reading it
        // is a D-Bus round trip that must not delay the first frame.
        state.register_mpd(config, None);
        let mut init_errors = library_errors;
        init_errors.extend(state.register_subsonic(config, None));
        state.register_soulseek(config, None);
        state.rebuild_edit_states(config, &KeyringPasswords::default());

        // Restore the provider that was active when the app last exited,
        // falling back to local if it's no longer registered (server removed
        // from config, etc). All providers above are registered synchronously
        // regardless of connection state, so this already reflects the final
        // registered set even though connections complete asynchronously.
        let registered_ids: Vec<String> = state
            .registry
            .list()
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        if let Some(target) =
            config::resolve_active_provider(config.startup_provider_choice(), &registered_ids)
        {
            state.registry.set_active(&target);
        }
        state.rebuild_list();

        (state, init_errors)
    }

    /// Registers one MPD provider per configured server. With `keyring`
    /// `None` the servers whose password is in the keyring are skipped (not
    /// read yet).
    #[cfg(not(target_arch = "wasm32"))]
    fn register_mpd(&mut self, config: &Config, keyring: Option<&KeyringPasswords>) {
        for entry in &config.mpd_servers {
            let Some(mpd_config) = server_password(entry.password_in_keyring, keyring)
                .map(|keyring| MpdConfig::from_entry(entry.clone(), keyring))
            else {
                continue;
            };
            let provider = Arc::new(MpdProvider::new(mpd_config));
            self.mpd_providers.push(Arc::clone(&provider));
            self.registry
                .register(Arc::clone(&provider) as Arc<dyn MusicProvider>);
        }
    }

    /// A browser page cannot open the TCP connection MPD speaks over: the
    /// configured servers (their cards stay editable) have no provider.
    #[cfg(target_arch = "wasm32")]
    fn register_mpd(&mut self, _config: &Config, _keyring: Option<&KeyringPasswords>) {}

    /// Registers one Subsonic provider per configured server (those with a
    /// keyring password wait for `keyring`, as in [`Self::register_mpd`]);
    /// returns the ones that failed to construct.
    fn register_subsonic(
        &mut self,
        config: &Config,
        keyring: Option<&KeyringPasswords>,
    ) -> Vec<ProviderInitError> {
        let mut errors = Vec::new();
        for entry in &config.subsonic_servers {
            let Some(subsonic_config) = server_password(entry.password_in_keyring, keyring)
                .map(|keyring| SubsonicConfig::from_entry(entry.clone(), keyring))
            else {
                continue;
            };
            match SubsonicProvider::new(subsonic_config) {
                Ok(provider) => {
                    let provider = Arc::new(provider);
                    self.subsonic_providers.push(Arc::clone(&provider));
                    self.registry
                        .register(Arc::clone(&provider) as Arc<dyn MusicProvider>);
                }
                Err(e) => {
                    tracing::error!("Failed to create Subsonic provider '{}': {e}", entry.name);
                    self.provider_errors.insert(entry.id.clone(), e.to_string());
                    errors.push((entry.name.clone(), e.to_string()));
                }
            }
        }
        errors
    }

    /// Registers one Soulseek provider per configured orfd daemon (the browser cannot play
    /// them: it has no blocking requests to ask the daemon for a stream).
    ///
    /// A daemon whose API key is in the keyring waits for `keyring` (`None`
    /// while it is still being read), as in [`Self::register_mpd`].
    fn register_soulseek(&mut self, config: &Config, keyring: Option<&KeyringPasswords>) {
        #[cfg(not(target_arch = "wasm32"))]
        for entry in &config.soulseek_servers {
            let mut entry = entry.clone();
            if entry.api_key_in_keyring {
                let Some(keyring) = keyring else { continue };
                entry.api_key = keyring.get(&entry.id).map(str::to_owned);
            }
            self.registry
                .register(Arc::new(crate::provider::soulseek::SoulseekProvider::new(
                    entry,
                )));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (config, keyring);
    }

    /// Rebuilds the settings cards' editing state (and clears their
    /// connection status) from the configured servers.
    fn rebuild_edit_states(&mut self, config: &Config, keyring: &KeyringPasswords) {
        self.rebuild_mpd_edit_states(config, keyring);
        self.rebuild_subsonic_edit_states(config, keyring);
    }

    fn rebuild_mpd_edit_states(&mut self, config: &Config, keyring: &KeyringPasswords) {
        self.mpd_edit_states = config
            .mpd_servers
            .iter()
            .map(|entry| MpdEditState::from_config(entry, keyring))
            .collect();
        self.mpd_connection_status = vec![None; self.mpd_edit_states.len()];
    }

    fn rebuild_subsonic_edit_states(&mut self, config: &Config, keyring: &KeyringPasswords) {
        self.subsonic_edit_states = config
            .subsonic_servers
            .iter()
            .map(|entry| SubsonicEditState::from_config(entry, keyring))
            .collect();
        self.subsonic_connection_status = vec![None; self.subsonic_edit_states.len()];
    }

    /// Append an empty MPD server card to the settings form (not persisted
    /// until saved).
    pub fn add_mpd_card(&mut self) {
        let state = MpdEditState::new_default(self.mpd_edit_states.iter().map(|s| s.id.as_str()));
        self.mpd_edit_states.push(state);
        self.mpd_connection_status.push(None);
    }

    /// Append an empty Subsonic server card to the settings form (not
    /// persisted until saved).
    pub fn add_subsonic_card(&mut self) {
        let state =
            SubsonicEditState::new_default(self.subsonic_edit_states.iter().map(|s| s.id.as_str()));
        self.subsonic_edit_states.push(state);
        self.subsonic_connection_status.push(None);
    }

    /// Rebuild `provider_list` and `active_index` from the registry. Call
    /// after any change to the set of registered providers.
    pub fn rebuild_list(&mut self) {
        self.provider_list = self
            .registry
            .list()
            .into_iter()
            .map(|(id, name, _)| (id, name))
            .collect();
        self.active_index = self
            .provider_list
            .iter()
            .position(|(id, _)| id == self.registry.active_id());
    }

    /// Whether the active provider is of type `provider_type`.
    #[must_use]
    pub fn active_is(&self, provider_type: ProviderType) -> bool {
        self.registry
            .active()
            .is_some_and(|p| p.provider_type() == provider_type)
    }

    /// Re-registers the MPD providers from `config` (and rebuilds the MPD
    /// cards).
    fn reinit_mpd(&mut self, config: &Config, keyring: &KeyringPasswords) {
        // Removing the active provider moves the registry off it.
        let active = self.registry.active_id().to_owned();
        self.registry.remove_by_type(ProviderType::Mpd);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.mpd_providers.clear();
            self.mpd_generation += 1;
        }
        self.register_mpd(config, Some(keyring));
        self.registry.set_active(&active);
        self.rebuild_list();
        self.rebuild_mpd_edit_states(config, keyring);
    }

    /// Re-registers the Subsonic providers from `config` (and rebuilds the
    /// Subsonic cards); returns the servers that failed to construct.
    fn reinit_subsonic(
        &mut self,
        config: &Config,
        keyring: &KeyringPasswords,
    ) -> Vec<ProviderInitError> {
        let active = self.registry.active_id().to_owned();
        self.registry.remove_by_type(ProviderType::Subsonic);
        self.subsonic_providers.clear();
        for entry in self
            .subsonic_edit_states
            .iter()
            .map(|s| s.id.as_str())
            .chain(config.subsonic_servers.iter().map(|s| s.id.as_str()))
        {
            self.provider_errors.remove(entry);
        }
        let errors = self.register_subsonic(config, Some(keyring));
        self.registry.set_active(&active);
        self.rebuild_list();
        self.rebuild_subsonic_edit_states(config, keyring);
        errors
    }

    /// Re-registers the local provider with the current scan directories.
    fn reinit_local(&mut self, config: &Config) {
        let active = self.registry.active_id().to_owned();
        self.registry.remove_by_type(ProviderType::Local);
        if let Ok(db) = LibraryDb::open(&crate::paths::library_db_path()) {
            let local = LocalProvider::new(db, config.music_dirs.clone());
            self.registry.register(Arc::new(local));
        } else {
            tracing::error!("Failed to open library database for reinit");
        }
        self.registry.set_active(&active);
        self.rebuild_list();
    }

    /// Test the connection with the editing state of MPD card `i`.
    #[cfg(target_arch = "wasm32")]
    pub fn test_mpd_connection(&self, i: usize) -> Effect<ProviderEvent> {
        Effect::future(async move {
            ProviderEvent::MpdTestResult(i, Err("MPD is not available in the browser yet".into()))
        })
    }

    /// Test the connection with the editing state of MPD card `i`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn test_mpd_connection(&self, i: usize) -> Effect<ProviderEvent> {
        let Some(state) = self.mpd_edit_states.get(i) else {
            return Effect::none();
        };
        let host = state.host.clone();
        let port = state.port.parse().unwrap_or(6600u16);
        let password = Some(state.password.clone()).filter(|p| !p.is_empty());
        Effect::future(async move {
            let result =
                crate::provider::mpd::MpdProvider::connect_to(&host, port, password.as_deref())
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string());
            ProviderEvent::MpdTestResult(i, result)
        })
    }

    /// Test the connection with the editing state of Subsonic card `i`.
    pub fn test_subsonic_connection(&self, i: usize) -> Effect<ProviderEvent> {
        let Some(state) = self.subsonic_edit_states.get(i) else {
            return Effect::none();
        };
        let url = state.url.clone();
        let username = state.username.clone();
        let password = state.password.clone();
        let accept_invalid_certs = state.accept_invalid_certs;
        Effect::future(async move {
            let result = crate::provider::subsonic::test_connection(
                &url,
                &username,
                &password,
                accept_invalid_certs,
            )
            .await;
            ProviderEvent::SubsonicTestResult(i, result)
        })
    }

    /// Asks the server of Subsonic card `i` to rescan its music folders (the
    /// card must be a saved, connected server; an administrator right is
    /// usually needed). Reported as [`ProviderEvent::SubsonicScanRequested`].
    pub fn start_subsonic_scan(&self, i: usize) -> Effect<ProviderEvent> {
        let Some(id) = self.subsonic_edit_states.get(i).map(|s| s.id.clone()) else {
            return Effect::none();
        };
        let Some(provider) = self
            .subsonic_providers
            .iter()
            .find(|p| p.id() == id)
            .map(Arc::clone)
        else {
            return Effect::future(async move {
                ProviderEvent::SubsonicScanRequested(Err(crate::fl!("settings-scan-unsaved")))
            });
        };
        Effect::future(async move {
            let name = provider.name().to_owned();
            ProviderEvent::SubsonicScanRequested(
                provider
                    .start_scan()
                    .await
                    .map(|()| name)
                    .map_err(|e| e.to_string()),
            )
        })
    }

    /// Show a connection-test result on its card. Returns `(name, reason)`
    /// of a Subsonic server that rejected the credentials, for the UI to
    /// ask for new ones.
    pub fn apply_event(&mut self, event: ProviderEvent) -> Option<(String, String)> {
        fn status<E: std::fmt::Display>(result: Result<(), E>) -> String {
            match result {
                Ok(()) => fl!("connected"),
                Err(e) => format!("{}: {e}", fl!("connection-failed")),
            }
        }
        match event {
            ProviderEvent::MpdTestResult(i, result) => {
                if let Some(id) = self.mpd_edit_states.get(i).map(|s| s.id.clone()) {
                    self.note_health(id, result.as_ref().err());
                }
                if let Some(s) = self.mpd_connection_status.get_mut(i) {
                    *s = Some(status(result));
                }
                None
            }
            ProviderEvent::PasswordsResolved(_)
            | ProviderEvent::CardPasswordRead(_)
            | ProviderEvent::MpdServersChanged { .. }
            | ProviderEvent::SubsonicServersChanged { .. }
            | ProviderEvent::SubsonicScanRequested(_) => {
                unreachable!("handled by Session::apply_provider_event")
            }
            ProviderEvent::SubsonicTestResult(i, result) => {
                let server = self
                    .subsonic_edit_states
                    .get(i)
                    .map(|s| (s.id.clone(), s.name.clone()));
                if let Some((id, _)) = &server {
                    self.note_health(id.clone(), result.as_ref().err());
                }
                let rejected = match (&result, server) {
                    (Err(ProviderError::Unauthorized(reason)), Some((_, name))) => {
                        Some((name, reason.clone()))
                    }
                    _ => None,
                };
                if let Some(s) = self.subsonic_connection_status.get_mut(i) {
                    *s = Some(status(result));
                }
                rejected
            }
        }
    }

    /// Records (`Some`) or clears (`None`) the failure of provider `id`.
    pub(super) fn note_health(&mut self, id: String, error: Option<impl std::fmt::Display>) {
        match error {
            Some(e) => {
                self.provider_errors.insert(id, e.to_string());
            }
            None => {
                self.provider_errors.remove(&id);
            }
        }
    }

    /// Whether provider `id` has its connection up: always for the kinds
    /// that connect per request, the command connection for an MPD server.
    fn is_connected(&self, id: &str) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.mpd_providers
                .iter()
                .find(|p| p.id() == id)
                .is_none_or(|mpd| mpd.client_clone().is_some())
        }
        #[cfg(target_arch = "wasm32")]
        {
            _ = id;
            true
        }
    }

    /// One entry per registered provider (in selector order), followed by
    /// configured servers that failed to construct and so are not
    /// registered; the sidebar draws one status dot each.
    #[must_use]
    pub fn statuses(&self) -> Vec<ProviderStatus> {
        let mut out: Vec<ProviderStatus> = self
            .provider_list
            .iter()
            .enumerate()
            .map(|(i, (id, name))| ProviderStatus {
                id: id.clone(),
                name: name.clone(),
                active: self.active_index == Some(i),
                error: self.provider_errors.get(id).cloned(),
            })
            .collect();
        for state in &self.subsonic_edit_states {
            if out.iter().any(|s| s.id == state.id) {
                continue;
            }
            if let Some(error) = self.provider_errors.get(&state.id) {
                out.push(ProviderStatus {
                    id: state.id.clone(),
                    name: state.name.clone(),
                    active: false,
                    error: Some(error.clone()),
                });
            }
        }
        out
    }
}

impl Session {
    /// Every registered source in selector order, for the source switcher.
    #[must_use]
    pub fn sources(&self) -> Vec<SourceInfo> {
        (0..self.providers.provider_list.len())
            .filter_map(|index| self.source_info(index))
            .collect()
    }

    /// The source the library is browsing.
    #[must_use]
    pub fn active_source(&self) -> Option<SourceInfo> {
        self.source_info(self.providers.active_index?)
    }

    fn source_info(&self, index: usize) -> Option<SourceInfo> {
        let providers = &self.providers;
        let (id, name) = providers.provider_list.get(index)?;
        let kind = providers.registry.get(id)?.provider_type();
        let active = providers.active_index == Some(index);
        let loading_first_data = active && self.library.scanning && self.library.tracks.is_empty();
        Some(SourceInfo {
            index,
            id: id.clone(),
            name: name.clone(),
            kind,
            active,
            health: source_health(
                providers.provider_errors.get(id).map(String::as_str),
                kind,
                providers.is_connected(id),
                loading_first_data,
            ),
        })
    }

    /// What switching to provider row `index` does to the player; `None`
    /// when `index` is not a registered provider. [`SourceSwitch::ConfirmStop`]
    /// is the caller's cue to ask before calling [`Self::switch_provider`].
    #[must_use]
    pub fn plan_switch(&self, index: usize) -> Option<SourceSwitch> {
        let (id, _) = self.providers.provider_list.get(index)?;
        let to = self.providers.registry.get(id)?.provider_type();
        Some(self.plan_switch_between(self.active_type(), to))
    }

    /// The type of the active provider.
    fn active_type(&self) -> ProviderType {
        self.providers
            .registry
            .active()
            .map_or(ProviderType::Local, MusicProvider::provider_type)
    }

    /// [`plan_source_switch`] for the player as it is now.
    fn plan_switch_between(&self, from: ProviderType, to: ProviderType) -> SourceSwitch {
        let playing = self
            .playback
            .player
            .as_ref()
            .is_some_and(|p| p.state() != PlaybackState::Stopped);
        plan_source_switch(from, to, playing)
    }

    /// Make provider row `index` the active one. Persists the choice and
    /// resets everything derived from the previous provider's library. The
    /// player is kept when both sources play through the local engine (see
    /// [`plan_source_switch`]), so music carries on; otherwise it is
    /// recreated for the new backend, which ends playback: ask first when
    /// [`Self::plan_switch`] says [`SourceSwitch::ConfirmStop`]. The update
    /// carries the library reload plus
    /// [`SessionChanges::artist_photos_cleared`]; it is empty when `index` is
    /// not a registered provider.
    pub fn switch_provider(&mut self, index: usize) -> SessionUpdate {
        let Some(plan) = self.plan_switch(index) else {
            return SessionUpdate::none();
        };
        let Some((id, _name)) = self.providers.provider_list.get(index).cloned() else {
            return SessionUpdate::none();
        };
        if !self.providers.registry.set_active(&id) {
            return SessionUpdate::none();
        }
        self.providers.active_index = Some(index);
        self.providers.manually_switched = true;
        self.config.config.active_provider = Some(id.clone());
        self.config.save();
        tracing::info!("Switched to provider: {id}");

        self.show_active_provider(plan)
    }

    /// Drops everything shown for the previous provider and loads the active
    /// one, replacing the player when `plan` asks for it.
    fn show_active_provider(&mut self, plan: SourceSwitch) -> SessionUpdate {
        // Clear current library data and reload from the new provider.
        let covers_cleared = self.library.covers.clear().cleared;
        self.cover_bytes.clear();
        self.library.clear_collections();
        self.library.genres.clear();
        self.library.selected_genre = None;
        self.library.genre_tracks.clear();
        // The old provider's playlists (and any load still in flight for
        // them, which `load_playlists` supersedes) must not show on the new one.
        self.playlists.playlists.clear();
        self.refresh_search();
        self.artist_info.clear();
        let mut halt = Effect::none();
        if plan != SourceSwitch::KeepPlayer || self.playback.player.is_none() {
            // Dropping the player leaves an MPD server playing.
            if plan == SourceSwitch::ConfirmStop
                && let Some(client) = self.playback.mpd_client()
            {
                halt = super::mpd::stop(client);
            }
            self.recreate_player();
        }
        let mut reload = self.reload_library();
        reload.covers.cleared |= covers_cleared;
        let mut update = SessionUpdate::from(reload)
            .also(self.load_playlists())
            .also(self.load_genres())
            .also(halt);
        update.changes.artist_photos_cleared = true;
        update
    }

    /// Store the password of a settings card in the keyring, so it is never
    /// left as plaintext in the config file (blocking: the keyring is a
    /// D-Bus round trip). An empty password deletes the keyring entry, unless
    /// the card says the entry is still there (`in_keyring` without a
    /// password: the keyring could not be read when the card was opened, so
    /// the user never saw it) — then the entry and its reference are kept.
    /// Without a keyring that survives a reboot the plaintext stays in the
    /// config.
    fn store_entry_password(
        kind: &str,
        id: &str,
        password: &mut Option<String>,
        in_keyring: &mut bool,
    ) {
        if *in_keyring && password.is_none() {
            return;
        }
        if password.as_deref().is_none_or(str::is_empty) {
            *password = None;
            if let Err(e) = crate::credentials::delete_password(id) {
                tracing::warn!("Failed to delete {kind} password for '{id}': {e}");
            }
            *in_keyring = false;
        } else if let Some(pw) = password.as_deref() {
            use crate::credentials::{StoreOutcome, store_secret};
            match store_secret(id, pw) {
                StoreOutcome::Keyring => {
                    *in_keyring = true;
                    *password = None;
                }
                StoreOutcome::NotPersistent => {
                    tracing::warn!(
                        "The keyring does not persist across reboots, keeping the {kind} \
                         password of '{id}' in the config"
                    );
                    *in_keyring = false;
                }
                StoreOutcome::Failed(e) => {
                    tracing::warn!(
                        "Failed to store {kind} password for '{id}' in keyring, \
                         keeping plaintext in config: {e}"
                    );
                    *in_keyring = false;
                }
            }
        }
    }

    /// Reads the keyring passwords of the servers configured at launch and
    /// registers them (their providers wait for it, see
    /// [`ProvidersState::new`]). `Effect::none` when no password is in the
    /// keyring. Part of [`Self::start`].
    pub(super) fn resolve_server_passwords(&self) -> Effect<ProviderEvent> {
        let ids: Vec<String> = self
            .config
            .config
            .mpd_servers
            .iter()
            .map(|e| (e.password_in_keyring, &e.id))
            .chain(
                self.config
                    .config
                    .subsonic_servers
                    .iter()
                    .map(|e| (e.password_in_keyring, &e.id)),
            )
            .chain(
                self.config
                    .config
                    .soulseek_servers
                    .iter()
                    .map(|e| (e.api_key_in_keyring, &e.id)),
            )
            .filter(|(in_keyring, _)| *in_keyring)
            .map(|(_, id)| id.clone())
            .collect();
        if ids.is_empty() {
            return Effect::none();
        }
        Effect::future(async move {
            let passwords = crate::task::spawn_blocking(move || {
                KeyringPasswords::load(ids.iter().map(String::as_str))
            })
            .await
            .unwrap_or_default();
            ProviderEvent::PasswordsResolved(passwords)
        })
    }

    /// Applies the result of a provider workflow that needed the session:
    /// the launch password read and server saves/removals. Connection-test
    /// results go to [`ProvidersState::apply_event`].
    pub(super) fn apply_provider_event(&mut self, event: ProviderEvent) -> SessionUpdate {
        match event {
            ProviderEvent::PasswordsResolved(passwords) => self.passwords_resolved(&passwords),
            ProviderEvent::CardPasswordRead(passwords) => {
                let providers = &mut self.providers;
                for card in &mut providers.mpd_edit_states {
                    if card.keyring_unread
                        && card.password.is_empty()
                        && let Some(pw) = passwords.get(&card.id)
                    {
                        card.password = pw.to_owned();
                        card.keyring_unread = false;
                    }
                }
                for card in &mut providers.subsonic_edit_states {
                    if card.keyring_unread
                        && card.password.is_empty()
                        && let Some(pw) = passwords.get(&card.id)
                    {
                        card.password = pw.to_owned();
                        card.keyring_unread = false;
                    }
                }
                SessionUpdate::none()
            }
            ProviderEvent::MpdServersChanged { servers, passwords } => {
                self.config.config.mpd_servers = servers;
                self.config.save();
                self.reinit_mpd_providers(&passwords)
            }
            ProviderEvent::SubsonicServersChanged { servers, passwords } => {
                self.config.config.subsonic_servers = servers;
                self.config.save();
                self.reinit_subsonic_providers(&passwords)
            }
            ProviderEvent::SubsonicScanRequested(result) => SessionUpdate::notice(match result {
                Ok(server) => super::SessionNotice::SubsonicScanStarted(server),
                Err(reason) => super::SessionNotice::ProviderActionFailed(reason),
            }),
            event @ (ProviderEvent::MpdTestResult(..) | ProviderEvent::SubsonicTestResult(..)) => {
                match self.providers.apply_event(event) {
                    Some((provider, reason)) => {
                        SessionUpdate::notice(super::SessionNotice::ProviderConnectFailed {
                            provider,
                            reason,
                            unauthorized: true,
                        })
                    }
                    None => SessionUpdate::none(),
                }
            }
        }
    }

    /// Registers the launch servers that were waiting for their keyring
    /// password, and restores the saved active provider when it is one of
    /// them (an MPD one is restored when it connects).
    fn passwords_resolved(&mut self, passwords: &KeyringPasswords) -> SessionUpdate {
        let mut update = SessionUpdate::none();
        if self
            .config
            .config
            .soulseek_servers
            .iter()
            .any(|e| e.api_key_in_keyring)
        {
            let active = self.providers.registry.active_id().to_owned();
            self.providers
                .registry
                .remove_by_type(ProviderType::Soulseek);
            self.providers
                .register_soulseek(&self.config.config, Some(passwords));
            self.providers.registry.set_active(&active);
            self.providers.rebuild_list();
        }
        if self
            .config
            .config
            .mpd_servers
            .iter()
            .any(|e| e.password_in_keyring)
        {
            update = update.also(self.reinit_mpd_providers(passwords));
        }
        if self
            .config
            .config
            .subsonic_servers
            .iter()
            .any(|e| e.password_in_keyring)
        {
            let restore = !self.providers.manually_switched
                && self
                    .config
                    .config
                    .startup_provider_choice()
                    .is_some_and(|id| {
                        self.config
                            .config
                            .subsonic_servers
                            .iter()
                            .any(|e| e.password_in_keyring && e.id == id)
                    });
            let errors = self
                .providers
                .reinit_subsonic(&self.config.config, passwords);
            if restore
                && let Some(id) = self
                    .config
                    .config
                    .startup_provider_choice()
                    .map(str::to_owned)
                && self.providers.registry.active_id() != id
                && self.providers.registry.set_active(&id)
            {
                self.providers.rebuild_list();
            }
            let reload = if self.providers.active_is(ProviderType::Subsonic) {
                self.reload_library()
            } else {
                Reload::none()
            };
            update = update.also(ProviderReinit { reload, errors });
        }
        update
    }

    /// Drops the unsaved edits of MPD card `i` by rebuilding it from the
    /// config. The keyring password shows up when the effect's event
    /// arrives.
    pub fn reset_mpd_card(&mut self, i: usize) -> Effect<ProviderEvent> {
        let Some(entry) = self.config.config.mpd_servers.get(i) else {
            return Effect::none();
        };
        let Some(slot) = self.providers.mpd_edit_states.get_mut(i) else {
            return Effect::none();
        };
        *slot = MpdEditState::from_config(entry, &KeyringPasswords::default());
        read_card_password(entry.password_in_keyring, &entry.id)
    }

    /// Drops the unsaved edits of Subsonic card `i`, like
    /// [`Self::reset_mpd_card`].
    pub fn reset_subsonic_card(&mut self, i: usize) -> Effect<ProviderEvent> {
        let Some(entry) = self.config.config.subsonic_servers.get(i) else {
            return Effect::none();
        };
        let Some(slot) = self.providers.subsonic_edit_states.get_mut(i) else {
            return Effect::none();
        };
        *slot = SubsonicEditState::from_config(entry, &KeyringPasswords::default());
        read_card_password(entry.password_in_keyring, &entry.id)
    }

    /// Save MPD card `i` into the config (a new entry when `i` is past the
    /// configured ones) and re-register the MPD providers. The keyring is
    /// handled in the background; the effect's event finishes the job.
    pub fn save_mpd_server(&mut self, i: usize) -> Effect<ProviderEvent> {
        let Some(state) = self.providers.mpd_edit_states.get(i) else {
            return Effect::none();
        };
        tracing::info!("MPD server config saved: {}", state.name);
        let entry = state.to_config();
        let mut servers = self.config.config.mpd_servers.clone();
        let at = i.min(servers.len());
        if at < servers.len() {
            servers[at] = entry;
        } else {
            servers.push(entry);
        }
        Effect::future(async move {
            let (servers, passwords) = run_server_job(servers, move |servers| {
                let e = &mut servers[at];
                Self::store_entry_password(
                    "MPD",
                    &e.id.clone(),
                    &mut e.password,
                    &mut e.password_in_keyring,
                );
            })
            .await;
            ProviderEvent::MpdServersChanged { servers, passwords }
        })
    }

    /// Remove MPD card `i` and its config entry, and re-register the MPD
    /// providers. The keyring is handled in the background; the effect's
    /// event finishes the job.
    pub fn remove_mpd_server(&mut self, i: usize) -> Effect<ProviderEvent> {
        if i >= self.providers.mpd_edit_states.len() {
            return Effect::none();
        }
        let removed = self.providers.mpd_edit_states.remove(i);
        self.providers.mpd_connection_status.remove(i);
        let mut servers = self.config.config.mpd_servers.clone();
        if i < servers.len() {
            servers.remove(i);
        }
        tracing::info!("MPD server removed at index {i}");
        Effect::future(async move {
            let (servers, passwords) = run_server_job(servers, move |_| {
                if let Err(e) = crate::credentials::delete_password(&removed.id) {
                    tracing::warn!("Failed to delete MPD password for '{}': {e}", removed.id);
                }
            })
            .await;
            ProviderEvent::MpdServersChanged { servers, passwords }
        })
    }

    /// Save Subsonic card `i` into the config (a new entry when `i` is past
    /// the configured ones) and re-register the Subsonic providers. The
    /// keyring is handled in the background; the effect's event finishes the
    /// job.
    pub fn save_subsonic_server(&mut self, i: usize) -> Effect<ProviderEvent> {
        let Some(state) = self.providers.subsonic_edit_states.get(i) else {
            return Effect::none();
        };
        tracing::info!("Subsonic server config saved: {}", state.name);
        let entry = state.to_config();
        let mut servers = self.config.config.subsonic_servers.clone();
        let at = i.min(servers.len());
        if at < servers.len() {
            servers[at] = entry;
        } else {
            servers.push(entry);
        }
        Effect::future(async move {
            let (servers, passwords) = run_server_job(servers, move |servers| {
                let e = &mut servers[at];
                Self::store_entry_password(
                    "Subsonic",
                    &e.id.clone(),
                    &mut e.password,
                    &mut e.password_in_keyring,
                );
            })
            .await;
            ProviderEvent::SubsonicServersChanged { servers, passwords }
        })
    }

    /// Remove Subsonic card `i` and its config entry, and re-register the
    /// Subsonic providers. The keyring and the provider's cached data are
    /// handled in the background; the effect's event finishes the job.
    pub fn remove_subsonic_server(&mut self, i: usize) -> Effect<ProviderEvent> {
        if i >= self.providers.subsonic_edit_states.len() {
            return Effect::none();
        }
        self.providers.subsonic_edit_states.remove(i);
        self.providers.subsonic_connection_status.remove(i);
        let mut servers = self.config.config.subsonic_servers.clone();
        let removed_id = (i < servers.len()).then(|| servers.remove(i).id);
        tracing::info!("Subsonic server removed at index {i}");
        Effect::future(async move {
            let (servers, passwords) = run_server_job(servers, move |_| {
                if let Some(id) = removed_id {
                    if let Err(e) = crate::credentials::delete_password(&id) {
                        tracing::warn!("Failed to delete Subsonic password for '{id}': {e}");
                    }
                    Self::forget_provider_cache(&id);
                }
            })
            .await;
            ProviderEvent::SubsonicServersChanged { servers, passwords }
        })
    }

    /// Drops a removed provider's cached tracks and cover thumbnails from
    /// the shared database, so they don't linger once it is no longer
    /// configured.
    fn forget_provider_cache(provider_id: &str) {
        let Ok(db) = LibraryDb::open(&crate::paths::library_db_path()) else {
            return;
        };
        if let Err(e) = db.remove_provider_tracks(provider_id) {
            tracing::warn!("Failed to drop cached tracks for {provider_id}: {e}");
        }
        if let Err(e) = db.prune_remote_thumbs(provider_id, &std::collections::HashSet::new()) {
            tracing::warn!("Failed to drop cached covers for {provider_id}: {e}");
        }
    }

    /// Re-register all MPD providers from the config. The library is only
    /// reloaded when the local provider is active: an MPD provider's idle
    /// subscription fires [`Self::on_mpd_connected`] once connected, which
    /// reloads.
    fn reinit_mpd_providers(&mut self, keyring: &KeyringPasswords) -> SessionUpdate {
        let previous = self.providers.registry.active_id().to_owned();
        let from = self.active_type();
        self.providers.reinit_mpd(&self.config.config, keyring);
        if self.providers.registry.active_id() != previous {
            // The active server was removed.
            let plan = self.plan_switch_between(from, self.active_type());
            self.show_active_provider(plan)
        } else if self.providers.active_is(ProviderType::Local) {
            self.reload_library().into()
        } else {
            SessionUpdate::none()
        }
    }

    /// Re-register all Subsonic providers from the config. Subsonic
    /// providers connect on demand, so the library reloads immediately when
    /// one is active.
    fn reinit_subsonic_providers(&mut self, keyring: &KeyringPasswords) -> SessionUpdate {
        let previous = self.providers.registry.active_id().to_owned();
        let from = self.active_type();
        let errors = self.providers.reinit_subsonic(&self.config.config, keyring);
        let mut reload = Reload::none();
        let mut fallback = SessionUpdate::none();
        if self.providers.registry.active_id() != previous {
            // The active server was removed, or can no longer be built.
            let plan = self.plan_switch_between(from, self.active_type());
            fallback = self.show_active_provider(plan);
        } else if self.providers.active_is(ProviderType::Subsonic) {
            reload = self.reload_library();
        }
        SessionUpdate::from(ProviderReinit { reload, errors }).also(fallback)
    }

    /// Add `path` to the music directories (a no-op if already there),
    /// persist, and re-register the local provider. `true` when the
    /// directories changed and the library should be rescanned.
    pub fn add_music_dir(&mut self, path: PathBuf) -> bool {
        if self.config.config.music_dirs.contains(&path) {
            tracing::info!("Directory already in music_dirs: {}", path.display());
            return false;
        }
        tracing::info!("Adding music directory: {}", path.display());
        self.config.config.music_dirs.push(path);
        self.music_dirs_changed();
        true
    }

    /// Remove music directory `index`, persist, and re-register the local
    /// provider. `true` when a directory was removed and the library should
    /// be rescanned.
    pub fn remove_music_dir(&mut self, index: usize) -> bool {
        if index >= self.config.config.music_dirs.len() {
            return false;
        }
        let removed = self.config.config.music_dirs.remove(index);
        tracing::info!("Removed music directory: {}", removed.display());
        // The rescan the caller starts marks its tracks missing (they are
        // beneath no listed folder); the browser also keeps no access to the
        // folder once it is not listed.
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            crate::web_fs::forget_root(&removed).await;
        });
        self.music_dirs_changed();
        true
    }

    fn music_dirs_changed(&mut self) {
        self.config.save();
        self.library.music_dirs_present = self
            .config
            .config
            .music_dirs
            .iter()
            .any(|d| crate::library::music_dir_exists(d));
        self.providers.reinit_local(&self.config.config);
    }

    /// An MPD server connected: show it on its card, restore the persisted
    /// active provider if this is it (unless the user switched manually
    /// since), and reload the library when it is the active one.
    pub fn on_mpd_connected(&mut self, provider_id: &str) -> MpdConnected {
        tracing::info!("MPD provider '{provider_id}' is now connected");
        self.providers.provider_errors.remove(provider_id);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.providers.mpd_connections += 1;
        }

        if let Some(idx) = self
            .providers
            .mpd_edit_states
            .iter()
            .position(|s| s.id == provider_id)
            && let Some(s) = self.providers.mpd_connection_status.get_mut(idx)
        {
            *s = Some(fl!("connected"));
        }

        // A manual choice always wins over the saved one, even across a
        // later reconnect of this server.
        if !self.providers.manually_switched
            && self.config.config.startup_provider_choice() == Some(provider_id)
            && self.providers.registry.active_id() != provider_id
            && self.providers.registry.set_active(provider_id)
        {
            self.providers.rebuild_list();
        }

        if self.providers.registry.active_id() != provider_id {
            return MpdConnected {
                recreate_player: false,
                reload: Reload::none(),
            };
        }
        // Recreating the player throws away the queue and current track, so
        // never do it mid-playback: a file opened from a file manager
        // starts playing before a configured MPD server finishes
        // connecting, and would otherwise be silently killed a moment
        // later. The backend gets attached on the next provider switch
        // instead.
        let recreate_player = self
            .playback
            .player
            .as_ref()
            .is_none_or(|p| p.state() == PlaybackState::Stopped);
        // A kept player's backend still holds the pre-reconnect client.
        #[cfg(not(target_arch = "wasm32"))]
        if !recreate_player
            && let Some(client) = self
                .providers
                .mpd_providers
                .iter()
                .find(|p| p.id() == provider_id)
                .and_then(|p| p.client_clone())
            && let Some(mpd) = self
                .playback
                .player
                .as_mut()
                .and_then(|p| p.mpd_backend_mut())
        {
            mpd.set_client(client);
        }
        MpdConnected {
            recreate_player,
            reload: self.reload_library(),
        }
    }

    /// An MPD server failed to connect: show it on its card. Returns
    /// `(server name, reason)` for a notification only on the transition
    /// into the failure state; the reconnect loop retries every 5 s and
    /// would otherwise spam one per retry.
    pub fn on_mpd_connection_failed(
        &mut self,
        provider_id: &str,
        error: &str,
    ) -> Option<ProviderInitError> {
        tracing::error!("MPD provider '{provider_id}' failed to connect: {error}");

        self.providers
            .provider_errors
            .insert(provider_id.to_string(), error.to_string());
        let new_status = format!("{}: {error}", fl!("connection-failed"));
        let idx = self
            .providers
            .mpd_edit_states
            .iter()
            .position(|s| s.id == provider_id)?;
        let status = self.providers.mpd_connection_status.get_mut(idx)?;
        let already_failed = status.as_deref() == Some(new_status.as_str());
        *status = Some(new_status);
        if already_failed {
            return None;
        }
        let name = Some(self.providers.mpd_edit_states[idx].name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| provider_id.to_string());
        Some((name, error.to_string()))
    }

    /// An MPD idle event: reload what changed server-side, if the event is
    /// from the active provider.
    pub fn on_mpd_idle(&mut self, provider_id: &str, subsystem: IdleSubsystem) -> MpdIdleOutcome {
        if self.providers.registry.active_id() != provider_id {
            return MpdIdleOutcome::Ignore;
        }
        match idle_action(subsystem) {
            IdleAction::ReloadLibrary => {
                tracing::debug!("MPD idle event from provider '{provider_id}': reloading library");
                MpdIdleOutcome::Reload(self.reload_library())
            }
            IdleAction::ReloadPlaylists => {
                tracing::debug!(
                    "MPD idle event from provider '{provider_id}': reloading playlists"
                );
                MpdIdleOutcome::ReloadPlaylists
            }
            IdleAction::None => MpdIdleOutcome::Ignore,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::test_session;
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    fn temp_db(label: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "aulos-providers-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        (root.join("library.db"), root)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_library_that_cannot_be_opened_is_reported_and_has_no_local_provider() {
        let (path, root) = temp_db("newer");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.pragma_update(
                None,
                "user_version",
                crate::library::LATEST_SCHEMA_VERSION + 1,
            )
            .unwrap();
        }
        let mut registry = ProviderRegistry::new();
        let errors = register_library(&mut registry, &path, &[]);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, fl!("library-database"));
        assert!(registry.list().is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_damaged_library_is_replaced_and_reported() {
        let (path, root) = temp_db("damaged");
        std::fs::write(&path, b"not a database, just some text").unwrap();
        let mut registry = ProviderRegistry::new();
        let errors = register_library(&mut registry, &path, &[]);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].0, fl!("library-database"));
        assert_eq!(
            registry.list().len(),
            1,
            "the local provider runs on the new file"
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn saving_a_card_with_an_unread_keyring_password_keeps_its_reference() {
        let mut password = None;
        let mut in_keyring = true;
        Session::store_entry_password("MPD", "unread-entry", &mut password, &mut in_keyring);
        assert!(in_keyring);
        assert_eq!(password, None);
    }

    #[test]
    fn mpd_failure_marks_the_provider_and_connecting_clears_it() {
        let mut session = test_session();
        session.providers.provider_list = vec![
            ("local".into(), "Local".into()),
            ("mpd-a".into(), "Studio".into()),
        ];
        session.providers.active_index = Some(0);
        session.providers.mpd_edit_states = vec![MpdEditState::new_default([])];
        session.providers.mpd_edit_states[0].id = "mpd-a".into();
        session.providers.mpd_connection_status = vec![None];

        let _ = session.on_mpd_connection_failed("mpd-a", "refused");
        let statuses = session.providers.statuses();
        assert_eq!(statuses.len(), 2);
        assert!(statuses[0].active && statuses[0].error.is_none());
        assert_eq!(statuses[1].error.as_deref(), Some("refused"));

        // `on_mpd_connected` also reloads the library; only the bookkeeping
        // matters here, so clear the way it does.
        session.providers.provider_errors.remove("mpd-a");
        assert!(session.providers.statuses()[1].error.is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reconnecting_restarts_the_status_poll_but_not_the_idle_stream() {
        let mut session = test_session();
        let (generation, connections) = (
            session.providers.mpd_generation,
            session.providers.mpd_connections,
        );

        let _ = session.on_mpd_connected("mpd-a");

        // `mpd_generation` keys the idle stream, `mpd_connections` the status
        // poll: bumping the former would make the idle stream reconnect again.
        assert_eq!(session.providers.mpd_generation, generation);
        assert_eq!(session.providers.mpd_connections, connections + 1);
    }

    #[test]
    fn failed_connection_test_marks_the_server_until_a_test_passes() {
        let mut providers = test_session().providers;
        providers.provider_list = vec![("sub-a".into(), "Nimbus".into())];
        providers.subsonic_edit_states = vec![SubsonicEditState::new_default([])];
        providers.subsonic_edit_states[0].id = "sub-a".into();
        providers.subsonic_connection_status = vec![None];

        let rejected = providers.apply_event(ProviderEvent::SubsonicTestResult(
            0,
            Err(ProviderError::Other("Ping: 503".into())),
        ));
        assert_eq!(rejected, None);
        assert_eq!(providers.statuses()[0].error.as_deref(), Some("Ping: 503"));
        let rejected = providers.apply_event(ProviderEvent::SubsonicTestResult(0, Ok(())));
        assert_eq!(rejected, None);
        assert_eq!(providers.statuses()[0].error, None);
    }

    #[test]
    fn rejected_credentials_in_a_test_are_reported_for_reauth() {
        let mut providers = test_session().providers;
        providers.provider_list = vec![("sub-a".into(), "Nimbus".into())];
        providers.subsonic_edit_states = vec![SubsonicEditState::new_default([])];
        providers.subsonic_edit_states[0].id = "sub-a".into();
        providers.subsonic_edit_states[0].name = "Nimbus".into();
        providers.subsonic_connection_status = vec![None];

        let rejected = providers.apply_event(ProviderEvent::SubsonicTestResult(
            0,
            Err(ProviderError::Unauthorized("Wrong credentials".into())),
        ));
        assert_eq!(
            rejected,
            Some(("Nimbus".to_owned(), "Wrong credentials".to_owned()))
        );
        assert_eq!(
            providers.statuses()[0].error.as_deref(),
            Some("Wrong credentials")
        );
    }

    #[test]
    fn unregistered_server_with_an_error_still_gets_a_status() {
        let mut providers = test_session().providers;
        providers.subsonic_edit_states = vec![SubsonicEditState::new_default([])];
        providers.subsonic_edit_states[0].id = "sub-x".into();
        providers
            .provider_errors
            .insert("sub-x".into(), "bad url".into());
        let statuses = providers.statuses();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].id, "sub-x");
        assert!(!statuses[0].active);
    }

    #[test]
    fn a_source_is_offline_with_an_error_and_connecting_until_it_has_data() {
        use ProviderType::{Local, Mpd, Subsonic};
        let health = source_health;
        assert_eq!(health(None, Subsonic, true, false), SourceHealth::Online);
        assert_eq!(
            health(Some("refused"), Mpd, false, true),
            SourceHealth::Offline("refused".into())
        );
        // An MPD server counts as connecting until its connection is up.
        assert_eq!(health(None, Mpd, false, false), SourceHealth::Connecting);
        assert_eq!(health(None, Mpd, true, false), SourceHealth::Online);
        // A remote library waiting for its first data is connecting too; the
        // local one is read from disk and never is.
        assert_eq!(health(None, Subsonic, true, true), SourceHealth::Connecting);
        assert_eq!(health(None, Local, true, true), SourceHealth::Online);
    }

    #[test]
    fn a_failed_library_load_marks_the_source_offline_until_one_completes() {
        use crate::session::LibraryEvent;
        let mut session = test_session();
        let id = session.providers.registry.active_id().to_string();

        let generation = session.library.begin_reload_generation();
        let _ = session.apply_library_event(LibraryEvent::LoadFailed {
            generation,
            provider_id: id.clone(),
            reason: "timed out".into(),
            unauthorized: false,
        });
        assert_eq!(
            session
                .providers
                .provider_errors
                .get(&id)
                .map(String::as_str),
            Some("timed out")
        );

        let generation = session.library.begin_reload_generation();
        let _ = session.apply_library_event(LibraryEvent::LoadComplete {
            generation,
            provider_id: id.clone(),
        });
        assert!(!session.providers.provider_errors.contains_key(&id));
    }

    #[test]
    fn only_a_switch_that_leaves_the_local_engine_asks_and_replaces_the_player() {
        use ProviderType::{Local, Mpd, Subsonic};
        use SourceSwitch::{ConfirmStop, KeepPlayer, ReplacePlayer};
        for (from, to) in [
            (Local, Subsonic),
            (Subsonic, Local),
            (Subsonic, Subsonic),
            (Local, Local),
        ] {
            for playing in [false, true] {
                assert_eq!(
                    plan_source_switch(from, to, playing),
                    KeepPlayer,
                    "{from:?}->{to:?}"
                );
            }
        }
        for (from, to) in [
            (Local, Mpd),
            (Mpd, Local),
            (Subsonic, Mpd),
            (Mpd, Subsonic),
            (Mpd, Mpd),
        ] {
            assert_eq!(
                plan_source_switch(from, to, false),
                ReplacePlayer,
                "{from:?}->{to:?}"
            );
            assert_eq!(
                plan_source_switch(from, to, true),
                ConfirmStop,
                "{from:?}->{to:?}"
            );
        }
    }
}
