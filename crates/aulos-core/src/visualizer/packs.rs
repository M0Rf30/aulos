// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Downloadable MilkDrop preset packs: lactea's catalog and installer, wired to the app's
//! HTTP client and data directory. An installed pack is a plain folder of presets, so the
//! offline scan in [`super::presets`] finds it like any other.

use lactea_host::packs::Fetch;
pub use lactea_host::packs::{Catalog, InstalledPack, PackError, PackSpec, PackStore};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// Bytes read from the response per `progress` call.
const CHUNK: usize = 64 * 1024;

/// Where packs are installed: `<data dir>/aulos/packs`, next to
/// [`user_preset_dir`](super::presets::user_preset_dir) (so under Flatpak it is in the app's
/// own `~/.var/app/<id>/data`); `packs` in the app's data directory on Android. `None` when
/// the platform has no data directory.
pub fn pack_root() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    return Some(crate::paths::data_dir().join("packs"));
    #[cfg(not(target_os = "android"))]
    dirs::data_dir().map(|data| data.join("aulos").join("packs"))
}

/// The store of installed packs, or `None` without a [`pack_root`].
pub fn pack_store() -> Option<PackStore> {
    pack_root().map(PackStore::new)
}

/// Every installed pack's preset folder.
pub fn installed_preset_dirs() -> Vec<PathBuf> {
    pack_store().map(|s| s.preset_dirs()).unwrap_or_default()
}

/// Every installed pack's texture folder.
pub fn installed_texture_dirs() -> Vec<PathBuf> {
    pack_store().map(|s| s.texture_dirs()).unwrap_or_default()
}

/// Streams pack archives over the app's blocking HTTP client (rustls; the bundled roots on
/// Android).
pub struct ReqwestFetch;

impl Fetch for ReqwestFetch {
    fn fetch(
        &self,
        url: &str,
        sink: &mut dyn std::io::Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), String> {
        // The blocking client's default 30 s covers the whole body and would cut a download
        // of a large pack on a slow link; a long bound still ends a stalled connection.
        let client = crate::http::blocking_builder()
            .user_agent(concat!("aulos/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(30 * 60))
            .build()
            .map_err(|e| e.to_string())?;
        let mut response = client
            .get(url)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|e| e.to_string())?;
        let total = response.content_length();
        let mut done = 0u64;
        let mut buf = vec![0u8; CHUNK];
        progress(0, total);
        loop {
            let n = response.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            sink.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            progress(done, total);
        }
    }
}
