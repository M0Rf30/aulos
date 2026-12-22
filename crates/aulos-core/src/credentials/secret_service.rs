// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! A `keyring-core` credential store backed by the D-Bus Secret Service
//! (GNOME Keyring, KDE Wallet, ...), through `oo7`.
//!
//! Items are found by their `service` and `username` attributes and labelled
//! `keyring:<user>@<service>`, as the `keyring` crates do: passwords saved by
//! Aulos versions that used those are found, and the other way round.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use keyring_core::api::{CredentialApi, CredentialPersistence, CredentialStoreApi};
use keyring_core::{Credential, Entry, Error, Result};
use oo7::dbus::{Item, Service};

/// Runs a D-Bus exchange to its end on a thread of its own. The callers are
/// synchronous and may be on any thread, one of an async runtime included,
/// where blocking on a future could panic or wait for itself. The thread has
/// no Tokio runtime, so zbus drives the connection by itself.
fn wait<T, F>(exchange: impl FnOnce() -> F + Send) -> Result<T>
where
    T: Send,
    F: Future<Output = std::result::Result<T, oo7::dbus::Error>>,
{
    std::thread::scope(|scope| {
        scope
            .spawn(|| futures::executor::block_on(exchange()))
            .join()
    })
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    .map_err(|error| match error {
        // Locked, and the user did not unlock it.
        oo7::dbus::Error::Dismissed => Error::NoStorageAccess(Box::new(error)),
        error => Error::PlatformFailure(Box::new(error)),
    })
}

/// The item(s) of one `(service, user)`.
struct SecretCredential {
    secrets: Arc<Service>,
    service: String,
    user: String,
}

impl fmt::Debug for SecretCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never prints the secret.
        f.debug_struct("SecretCredential")
            .field("service", &self.service)
            .field("user", &self.user)
            .finish()
    }
}

impl SecretCredential {
    fn attributes(&self) -> [(&str, &str); 2] {
        [("service", &self.service), ("username", &self.user)]
    }

    /// The matching items of every collection, unlocked (which may ask the
    /// user). There is one, unless another program stored the same pair.
    async fn items(&self) -> std::result::Result<Vec<Item>, oo7::dbus::Error> {
        let mut found = Vec::new();
        for collection in self.secrets.collections().await? {
            found.extend(collection.search_items(&self.attributes()).await?);
        }
        for item in &found {
            if item.is_locked().await? {
                item.unlock(None).await?;
            }
        }
        Ok(found)
    }

    async fn write(&self, secret: &[u8]) -> std::result::Result<(), oo7::dbus::Error> {
        let items = self.items().await?;
        for item in &items {
            item.set_secret(secret).await?;
        }
        if items.is_empty() {
            let collection = self.secrets.default_collection().await?;
            if collection.is_locked().await? {
                collection.unlock(None).await?;
            }
            let label = format!("keyring:{}@{}", self.user, self.service);
            collection
                .create_item(&label, &self.attributes(), secret, true, None)
                .await?;
        }
        Ok(())
    }

    async fn read(&self) -> std::result::Result<Option<Vec<u8>>, oo7::dbus::Error> {
        match self.items().await?.first() {
            Some(item) => Ok(Some(item.secret().await?.to_vec())),
            None => Ok(None),
        }
    }

    /// How many items were deleted.
    async fn delete(&self) -> std::result::Result<usize, oo7::dbus::Error> {
        let items = self.items().await?;
        for item in &items {
            item.delete(None).await?;
        }
        Ok(items.len())
    }
}

impl CredentialApi for SecretCredential {
    fn set_secret(&self, secret: &[u8]) -> Result<()> {
        wait(|| self.write(secret))
    }

    fn get_secret(&self) -> Result<Vec<u8>> {
        wait(|| self.read())?.ok_or(Error::NoEntry)
    }

    fn delete_credential(&self) -> Result<()> {
        match wait(|| self.delete())? {
            0 => Err(Error::NoEntry),
            _ => Ok(()),
        }
    }

    fn get_credential(&self) -> Result<Option<Arc<Credential>>> {
        self.get_secret().map(|_| None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some((self.service.clone(), self.user.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn debug_fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// The Secret Service credential store.
pub struct Store {
    secrets: Arc<Service>,
}

impl Store {
    /// Connects to the Secret Service.
    ///
    /// # Errors
    /// There is no session bus, or nothing on it provides the service.
    pub fn new() -> Result<Arc<Self>> {
        let secrets = Arc::new(wait(Service::new)?);
        Ok(Arc::new(Self { secrets }))
    }
}

impl CredentialStoreApi for Store {
    fn vendor(&self) -> String {
        "Secret Service (oo7)".to_string()
    }

    fn id(&self) -> String {
        "aulos-secret-service".to_string()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        mods: Option<&HashMap<&str, &str>>,
    ) -> Result<Entry> {
        if mods.is_some_and(|m| !m.is_empty()) {
            return Err(Error::NotSupportedByStore(
                "the Secret Service store does not take entry modifiers".to_string(),
            ));
        }
        Ok(Entry::new_with_credential(Arc::new(SecretCredential {
            secrets: Arc::clone(&self.secrets),
            service: service.to_string(),
            user: user.to_string(),
        })))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn persistence(&self) -> CredentialPersistence {
        CredentialPersistence::UntilDelete
    }
}
