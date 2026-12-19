// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Secure credential storage using the system keyring.
//!
//! Passwords for MPD and Subsonic providers are stored in the platform's
//! native credential store via the `keyring-core` crate: the D-Bus secret
//! service (GNOME Keyring, KDE Wallet) on Linux, falling back to the kernel
//! keyutils (cleared at reboot) when none is reachable, the
//! Credential Manager on Windows, the Keychain on macOS. The web build has no
//! keyring: its store keeps passwords **unencrypted** in the browser's
//! `localStorage` (see [`web_store`]); Android's keeps them in unencrypted
//! files of the app-private directory (see [`file_store`]). Other targets have
//! no store, so every call reports the keyring as unavailable. Each password is keyed by
//! `(SERVICE, provider_id)`.

use std::sync::{Arc, Once};

use keyring_core::api::CredentialStore;

#[cfg(any(target_os = "android", all(test, unix)))]
#[cfg_attr(
    not(target_os = "android"),
    allow(
        dead_code,
        reason = "only Android builds its store; the tests exercise it"
    )
)]
mod file_store;
#[cfg(target_arch = "wasm32")]
mod web_store;

const SERVICE: &str = "io.github.m0rf30.aulos";

/// Keyring services used before the Lyra → Aulos rename and before the
/// app ID was lowercased. Read as fallbacks by [`retrieve_password`], which
/// re-stores hits under [`SERVICE`] and deletes the legacy entry, so saved
/// MPD/Subsonic passwords survive the renames.
const LEGACY_SERVICES: [&str; 2] = ["io.github.m0rf30.Aulos", "io.github.m0rf30.Lyra"];

static INIT: Once = Once::new();

/// The platform's credential store, `None` when it cannot be reached.
///
/// On Linux the `keyring` facade only wires up the D-Bus secret service, so
/// the stack is built here: the secret service first (passwords persist on
/// disk), the kernel keyutils store only when no secret service is reachable
/// (keyutils reports `UntilReboot`: its passwords vanish at reboot).
#[cfg(target_os = "linux")]
fn platform_store() -> Option<Arc<CredentialStore>> {
    zbus_secret_service_keyring_store::Store::new()
        .map(|store| store as Arc<CredentialStore>)
        .or_else(|_| {
            linux_keyutils_keyring_store::Store::new().map(|store| store as Arc<CredentialStore>)
        })
        .ok()
}

/// Windows Credential Manager.
#[cfg(target_os = "windows")]
fn platform_store() -> Option<Arc<CredentialStore>> {
    windows_native_keyring_store::Store::new()
        .map(|store| store as Arc<CredentialStore>)
        .ok()
}

/// The macOS (login) Keychain.
#[cfg(target_os = "macos")]
fn platform_store() -> Option<Arc<CredentialStore>> {
    apple_native_keyring_store::keychain::Store::new()
        .map(|store| store as Arc<CredentialStore>)
        .ok()
}

/// The browser's `localStorage`, unencrypted (the web has no keyring).
#[cfg(target_arch = "wasm32")]
fn platform_store() -> Option<Arc<CredentialStore>> {
    Some(web_store::Store::new())
}

/// App-private files (Android has no keyring).
#[cfg(target_os = "android")]
fn platform_store() -> Option<Arc<CredentialStore>> {
    Some(file_store::Store::new(
        crate::paths::data_dir().join("credentials"),
    ))
}

/// No credential store on this target.
#[cfg(not(any(
    target_os = "android",
    target_os = "linux",
    target_os = "windows",
    target_os = "macos",
    target_arch = "wasm32"
)))]
fn platform_store() -> Option<Arc<CredentialStore>> {
    None
}

/// Select the default credential store, once, before any [`keyring_core::Entry`] is created.
///
/// `keyring-core` requires a default credential store to be set globally before
/// `Entry::new` can succeed; [`platform_store`] picks it per OS.
///
/// Safe to call multiple times (and from multiple threads/functions): the actual
/// selection only happens on the first call, via [`std::sync::Once`]. If the
/// store fails to initialize, no default store is set and subsequent
/// `Entry::new` calls will error; callers already treat keyring errors as
/// "keyring unavailable" degraded mode.
pub fn init() {
    INIT.call_once(|| {
        if let Some(store) = platform_store() {
            keyring_core::set_default_store(store);
        }
    });
}

/// Keyring passwords of the configured servers, read ahead on a blocking
/// thread so providers and edit cards are built without keyring I/O.
/// An id that is absent could not be read (missing entry or keyring error).
#[derive(Clone, Default)]
pub struct KeyringPasswords(std::collections::HashMap<String, String>);

impl std::fmt::Debug for KeyringPasswords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyringPasswords")
            .field("len", &self.0.len())
            .finish()
    }
}

impl KeyringPasswords {
    /// Blocking: reads the password of every id. Failures are logged and the
    /// id left out.
    pub fn load<'a>(ids: impl IntoIterator<Item = &'a str>) -> Self {
        let mut passwords = std::collections::HashMap::new();
        for id in ids {
            match retrieve_password(id) {
                Ok(Some(password)) => {
                    passwords.insert(id.to_owned(), password);
                }
                Ok(None) => tracing::error!(
                    "Server '{id}': password marked as stored in keyring but not found. \
                     Please re-enter the password in the server settings."
                ),
                Err(e) => tracing::error!("Server '{id}': failed to read keyring password: {e}"),
            }
        }
        Self(passwords)
    }

    /// The password read for `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.get(id).map(String::as_str)
    }
}

/// Store a password in the system keyring for the given provider ID.
pub fn store_password(provider_id: &str, password: &str) -> Result<(), String> {
    init();
    let entry = keyring_core::Entry::new(SERVICE, provider_id)
        .map_err(|e| format!("Failed to create keyring entry for '{provider_id}': {e}"))?;
    entry
        .set_password(password)
        .map_err(|e| format!("Failed to store password for '{provider_id}': {e}"))
}

/// Where [`store_secret`] put a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreOutcome {
    /// In a credential store that survives a reboot.
    Keyring,
    /// Nothing was written: the only store reachable forgets its entries at
    /// reboot (keyutils without a secret service), or there is none.
    NotPersistent,
    /// The store refused the write.
    Failed(String),
}

/// The single policy for saving a secret: it goes to the keyring only when
/// the keyring keeps it across reboots. A secret that silently vanished at
/// the next boot would leave the app "connected" to a service it can no
/// longer sign in to. Callers that have a plaintext fallback (server
/// passwords) use the outcome to decide; those that have none use
/// [`store_required_secret`].
pub fn store_secret(id: &str, secret: &str) -> StoreOutcome {
    store_secret_with(is_store_persistent(), id, secret, store_password)
}

fn store_secret_with(
    persistent: bool,
    id: &str,
    secret: &str,
    store: impl FnOnce(&str, &str) -> Result<(), String>,
) -> StoreOutcome {
    if !persistent {
        return StoreOutcome::NotPersistent;
    }
    match store(id, secret) {
        Ok(()) => StoreOutcome::Keyring,
        Err(e) => StoreOutcome::Failed(e),
    }
}

/// [`store_secret`] for a secret that has no other home (service tokens,
/// session keys, API keys): anything but a persistent write is an error
/// naming `what`, to show to the user.
///
/// # Errors
/// The message to show: the keyring does not persist, or refused the write.
pub fn store_required_secret(what: &str, id: &str, secret: &str) -> Result<(), String> {
    match store_secret(id, secret) {
        StoreOutcome::Keyring => Ok(()),
        StoreOutcome::NotPersistent => Err(format!(
            "The {what} was not saved: no keyring that survives a reboot is available. \
             Install and unlock a secret service (GNOME Keyring or KDE Wallet) and try again."
        )),
        StoreOutcome::Failed(e) => Err(format!("The {what} was not saved: {e}")),
    }
}

/// Retrieve a password from the system keyring for the given provider ID.
///
/// Returns `Ok(None)` if no entry exists (rather than treating it as an error).
pub fn retrieve_password(provider_id: &str) -> Result<Option<String>, String> {
    init();
    let entry = keyring_core::Entry::new(SERVICE, provider_id)
        .map_err(|e| format!("Failed to create keyring entry for '{provider_id}': {e}"))?;
    match entry.get_password() {
        Ok(password) => Ok(Some(password)),
        Err(keyring_core::Error::NoEntry) => Ok(migrate_legacy_password(provider_id)),
        Err(e) => Err(format!(
            "Failed to retrieve password for '{provider_id}': {e}"
        )),
    }
}

/// Look the password up under [`LEGACY_SERVICES`]; on a hit, move it to
/// [`SERVICE`]. Failures are swallowed: a missing legacy entry is the normal
/// case, and a failed move just means the lookup repeats next time.
fn migrate_legacy_password(provider_id: &str) -> Option<String> {
    LEGACY_SERVICES.iter().find_map(|service| {
        let legacy = keyring_core::Entry::new(service, provider_id).ok()?;
        let password = legacy.get_password().ok()?;
        if store_password(provider_id, &password).is_ok() {
            let _ = legacy.delete_credential();
        }
        Some(password)
    })
}

/// Delete a password from the system keyring for the given provider ID.
///
/// Silently succeeds if no entry exists.
pub fn delete_password(provider_id: &str) -> Result<(), String> {
    init();
    let entry = keyring_core::Entry::new(SERVICE, provider_id)
        .map_err(|e| format!("Failed to create keyring entry for '{provider_id}': {e}"))?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!(
            "Failed to delete password for '{provider_id}': {e}"
        )),
    }
}

/// Whether the default credential store keeps passwords across reboots.
/// The kernel keyutils fallback of a Linux box without a secret service does
/// not: a password moved there would be gone after the next boot while the
/// plaintext copy is already dropped from the config.
pub fn is_store_persistent() -> bool {
    init();
    keyring_core::get_default_store().is_some_and(|store| {
        !matches!(
            store.persistence(),
            keyring_core::api::CredentialPersistence::EntryOnly
                | keyring_core::api::CredentialPersistence::ProcessOnly
                | keyring_core::api::CredentialPersistence::UntilLogout
                | keyring_core::api::CredentialPersistence::UntilReboot
        )
    })
}

/// Check whether the system keyring is available and functional.
///
/// Returns `false` when the store does not persist across reboots (see
/// [`is_store_persistent`]); otherwise performs a test store/delete cycle
/// with a probe key and returns `true` if the keyring is usable.
pub fn is_keyring_available() -> bool {
    init();
    if !is_store_persistent() {
        return false;
    }
    const PROBE_USER: &str = "__aulos_keyring_probe__";
    const PROBE_PASSWORD: &str = "probe";

    let entry = match keyring_core::Entry::new(SERVICE, PROBE_USER) {
        Ok(e) => e,
        Err(_) => return false,
    };

    if entry.set_password(PROBE_PASSWORD).is_err() {
        return false;
    }

    // Clean up the probe entry; ignore errors during cleanup.
    let _ = entry.delete_credential();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_keyring_that_forgets_at_reboot_is_never_written() {
        let writes = Cell::new(0);
        let outcome = store_secret_with(false, "scrobble-lastfm-session", "sk", |_, _| {
            writes.set(writes.get() + 1);
            Ok(())
        });
        assert_eq!(outcome, StoreOutcome::NotPersistent);
        assert_eq!(writes.get(), 0, "a secret that would vanish is not stored");
    }

    #[test]
    fn a_persistent_keyring_stores_and_reports_refusals() {
        let ok = store_secret_with(true, "id", "secret", |id, secret| {
            assert_eq!((id, secret), ("id", "secret"));
            Ok(())
        });
        assert_eq!(ok, StoreOutcome::Keyring);
        let refused = store_secret_with(true, "id", "secret", |_, _| Err("locked".into()));
        assert_eq!(refused, StoreOutcome::Failed("locked".into()));
    }
}
