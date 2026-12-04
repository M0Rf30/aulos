// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! EQ preset manager for saving, loading, and deleting custom presets.
//!
//! Custom presets are stored as individual JSON files in a presets directory
//! (typically `~/.config/aulos/eq_presets/`); in the browser, as one JSON list
//! in `localStorage`. Built-in presets are hardcoded and cannot be saved or
//! deleted.

#[cfg(not(target_arch = "wasm32"))]
use super::equalizer::PresetSource;
use super::equalizer::{EqPreset, EqPresetData};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// `localStorage` key of the custom presets.
#[cfg(target_arch = "wasm32")]
const STORAGE_KEY: &str = "aulos.eq_presets";

/// Manages EQ presets (built-in + custom, stored per platform).
pub struct EqPresetManager {
    #[cfg(not(target_arch = "wasm32"))]
    presets_dir: PathBuf,
}

impl EqPresetManager {
    /// Create a new preset manager. Creates the presets directory if it doesn't exist.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(presets_dir: PathBuf) -> std::io::Result<Self> {
        if !presets_dir.exists() {
            std::fs::create_dir_all(&presets_dir)?;
        }
        Ok(Self::at(presets_dir))
    }

    /// A manager over `presets_dir` that does not create it. Listing then
    /// yields only the built-in presets and saving reports an error until
    /// the directory exists; used when [`Self::new`] cannot create it.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn at(presets_dir: PathBuf) -> Self {
        Self { presets_dir }
    }

    /// A manager over the presets kept in the browser's `localStorage`.
    #[cfg(target_arch = "wasm32")]
    #[must_use]
    pub fn in_browser() -> Self {
        Self {}
    }

    /// Load all presets: built-in first (sorted), then custom (sorted).
    /// Custom presets have ` *` suffix stripped from display — the suffix is
    /// added by the UI layer, not stored on disk.
    pub fn load_all(&self) -> Vec<EqPresetData> {
        let mut presets = Vec::new();

        // Built-in presets
        for p in &EqPreset::ALL {
            presets.push(p.to_preset_data());
        }

        // Custom presets from disk
        let mut custom = self.load_custom_presets();
        custom.sort_by_key(|a| a.name.to_lowercase());
        presets.extend(custom);

        presets
    }

    /// Save a preset to disk. Refuses to overwrite built-in presets.
    pub fn save_preset(&self, preset: &EqPresetData) -> Result<(), String> {
        if self.is_builtin_name(&preset.name) {
            return Err(format!(
                "Cannot save over built-in preset '{}'",
                preset.name
            ));
        }

        self.write_custom(preset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write_custom(&self, preset: &EqPresetData) -> Result<(), String> {
        let path = self
            .custom_path(&preset.name)
            .unwrap_or_else(|| self.presets_dir.join(new_filename(&preset.name)));

        let json = serde_json::to_string_pretty(preset)
            .map_err(|e| format!("Failed to serialize preset: {}", e))?;

        // Write beside the target and rename over it: a crash or a full disk
        // mid-write must not leave a truncated preset that no longer parses.
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, json)
            .and_then(|()| std::fs::rename(&temp, &path))
            .map_err(|e| {
                let _ = std::fs::remove_file(&temp);
                format!("Failed to write preset file: {}", e)
            })
    }

    #[cfg(target_arch = "wasm32")]
    fn write_custom(&self, preset: &EqPresetData) -> Result<(), String> {
        let mut presets = self.load_custom_presets();
        presets.retain(|p| p.name != preset.name);
        let mut preset = preset.clone();
        preset.source = super::equalizer::PresetSource::Custom;
        presets.push(preset);
        store_presets(&presets)
    }

    /// Delete a custom preset. Refuses to delete built-in presets.
    pub fn delete_preset(&self, name: &str) -> Result<(), String> {
        if self.is_builtin_name(name) {
            return Err(format!("Cannot delete built-in preset '{}'", name));
        }

        self.remove_custom(name)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn remove_custom(&self, name: &str) -> Result<(), String> {
        let Some(path) = self.custom_path(name) else {
            return Err(format!("Preset file not found: '{}'", name));
        };

        std::fs::remove_file(path).map_err(|e| format!("Failed to delete preset file: {}", e))?;

        Ok(())
    }

    /// The file holding the custom preset called `name`, found by the name
    /// stored inside it, so files written under an older naming scheme are
    /// still addressed (and overwritten in place, not duplicated).
    #[cfg(not(target_arch = "wasm32"))]
    fn custom_path(&self, name: &str) -> Option<PathBuf> {
        self.read_custom_files()
            .into_iter()
            .find_map(|(path, preset)| (preset.name == name).then_some(path))
    }

    #[cfg(target_arch = "wasm32")]
    fn remove_custom(&self, name: &str) -> Result<(), String> {
        let mut presets = self.load_custom_presets();
        let before = presets.len();
        presets.retain(|p| p.name != name);
        if presets.len() == before {
            return Err(format!("Preset not found: '{}'", name));
        }
        store_presets(&presets)
    }

    /// Check if a name matches any built-in preset (case-insensitive).
    pub fn is_builtin_name(&self, name: &str) -> bool {
        let lower = name.to_lowercase();
        EqPreset::ALL
            .iter()
            .any(|p| p.label().to_lowercase() == lower)
    }

    #[cfg(target_arch = "wasm32")]
    fn load_custom_presets(&self) -> Vec<EqPresetData> {
        let Some(json) = crate::web_storage::get(STORAGE_KEY) else {
            return Vec::new();
        };
        serde_json::from_str(&json).unwrap_or_else(|e| {
            tracing::warn!("Failed to parse the stored EQ presets: {e}");
            Vec::new()
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_custom_presets(&self) -> Vec<EqPresetData> {
        self.read_custom_files()
            .into_iter()
            .map(|(_, preset)| preset)
            .collect()
    }

    /// Every parseable `*.json` preset in the presets directory with its path.
    #[cfg(not(target_arch = "wasm32"))]
    fn read_custom_files(&self) -> Vec<(PathBuf, EqPresetData)> {
        let mut presets = Vec::new();

        let entries = match std::fs::read_dir(&self.presets_dir) {
            Ok(entries) => entries,
            Err(e) => {
                tracing::warn!("Failed to read presets directory: {}", e);
                return presets;
            }
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }

            match std::fs::read_to_string(&path) {
                Ok(content) => match serde_json::from_str::<EqPresetData>(&content) {
                    Ok(mut preset) => {
                        // Ensure custom presets are marked as Custom source
                        if preset.source == PresetSource::Builtin {
                            preset.source = PresetSource::Custom;
                        }
                        presets.push((path, preset));
                    }
                    Err(e) => {
                        tracing::warn!("Failed to parse preset {:?}: {}", path, e);
                    }
                },
                Err(e) => {
                    tracing::warn!("Failed to read preset {:?}: {}", path, e);
                }
            }
        }

        presets
    }
}

#[cfg(target_arch = "wasm32")]
fn store_presets(presets: &[EqPresetData]) -> Result<(), String> {
    let json = serde_json::to_string(presets)
        .map_err(|e| format!("Failed to serialize presets: {}", e))?;
    crate::web_storage::set(STORAGE_KEY, &json)
}

/// Sanitize a string for use as a filename: keep only `[a-zA-Z0-9\-_ ]`.
#[cfg(not(target_arch = "wasm32"))]
fn sanitize_filename(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == ' ')
        .collect()
}

/// The longest readable part of a new preset's filename, in characters.
#[cfg(not(target_arch = "wasm32"))]
const FILENAME_STEM_MAX: usize = 48;

/// The filename for a new custom preset: a readable, sanitized stem plus a
/// hash of the full name, so names that sanitize alike ("Café" and "Caf") or
/// to nothing ("低音") get distinct files.
#[cfg(not(target_arch = "wasm32"))]
fn new_filename(name: &str) -> String {
    // FNV-1a: stable across Rust releases, unlike `DefaultHasher`.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    let sanitized = sanitize_filename(name);
    let stem: String = sanitized.trim().chars().take(FILENAME_STEM_MAX).collect();
    if stem.is_empty() {
        format!("{hash:016x}.json")
    } else {
        format!("{stem}-{hash:016x}.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("Rock"), "Rock");
        assert_eq!(sanitize_filename("My Preset 1"), "My Preset 1");
        assert_eq!(
            sanitize_filename("HD 650 (oratory1990)"),
            "HD 650 oratory1990"
        );
        assert_eq!(sanitize_filename("Sennheiser/HD 650"), "SennheiserHD 650");
    }

    #[test]
    fn test_is_builtin_name() {
        let dir = std::env::temp_dir().join("aulos_test_presets");
        let _ = std::fs::create_dir_all(&dir);
        let manager = EqPresetManager::new(dir).unwrap();

        assert!(manager.is_builtin_name("Flat"));
        assert!(manager.is_builtin_name("flat"));
        assert!(manager.is_builtin_name("Rock"));
        assert!(manager.is_builtin_name("BASS BOOST"));
        assert!(!manager.is_builtin_name("My Custom"));
        assert!(!manager.is_builtin_name("HD 650"));
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod custom_files {
        use super::*;

        fn manager(name: &str) -> (EqPresetManager, PathBuf) {
            let dir = std::env::temp_dir()
                .join(format!("aulos-eq-presets-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            (EqPresetManager::new(dir.clone()).unwrap(), dir)
        }

        fn preset(name: &str, gain: f32) -> EqPresetData {
            let mut preset = EqPreset::Flat.to_preset_data();
            preset.name = name.to_owned();
            preset.bands[0] = gain;
            preset.source = PresetSource::Custom;
            preset
        }

        fn custom(manager: &EqPresetManager) -> Vec<(String, f32)> {
            let mut found: Vec<_> = manager
                .load_all()
                .into_iter()
                .filter(|p| p.source == PresetSource::Custom)
                .map(|p| (p.name, p.bands[0]))
                .collect();
            found.sort_by(|a, b| a.0.cmp(&b.0));
            found
        }

        #[test]
        fn names_that_sanitize_alike_keep_separate_files() {
            let (manager, dir) = manager("collide");
            manager.save_preset(&preset("Café", 1.0)).unwrap();
            manager.save_preset(&preset("Caf", 2.0)).unwrap();
            manager.save_preset(&preset("低音", 3.0)).unwrap();
            manager.save_preset(&preset("高音", 4.0)).unwrap();
            assert_eq!(
                custom(&manager),
                vec![
                    ("Caf".into(), 2.0),
                    ("Café".into(), 1.0),
                    ("低音".into(), 3.0),
                    ("高音".into(), 4.0),
                ]
            );

            manager.delete_preset("Café").unwrap();
            assert_eq!(
                custom(&manager),
                vec![
                    ("Caf".into(), 2.0),
                    ("低音".into(), 3.0),
                    ("高音".into(), 4.0)
                ]
            );
            assert!(manager.delete_preset("Café").is_err());
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn saving_again_overwrites_and_leaves_no_temp_file() {
            let (manager, dir) = manager("overwrite");
            manager.save_preset(&preset("低音", 1.0)).unwrap();
            manager.save_preset(&preset("低音", 5.0)).unwrap();
            assert_eq!(custom(&manager), vec![("低音".into(), 5.0)]);
            let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
            assert_eq!(files.len(), 1, "{files:?}");
            let _ = std::fs::remove_dir_all(dir);
        }

        #[test]
        fn a_file_from_the_old_naming_scheme_is_updated_in_place() {
            let (manager, dir) = manager("legacy");
            let legacy = dir.join("HD 650 oratory1990.json");
            std::fs::write(
                &legacy,
                serde_json::to_string(&preset("HD 650 (oratory1990)", 1.0)).unwrap(),
            )
            .unwrap();

            manager
                .save_preset(&preset("HD 650 (oratory1990)", 2.0))
                .unwrap();
            assert_eq!(custom(&manager), vec![("HD 650 (oratory1990)".into(), 2.0)]);
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

            manager.delete_preset("HD 650 (oratory1990)").unwrap();
            assert!(!legacy.exists());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
