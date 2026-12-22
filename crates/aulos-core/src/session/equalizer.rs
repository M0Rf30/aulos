// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

use super::Session;
use crate::config::Config;
use crate::headphones::opra;
use crate::player::eq_presets::EqPresetManager;
use crate::player::eq_source::{clamp_band_db, clamp_preamp_db};
use crate::player::equalizer::{EqPreset, EqPresetData, PresetSource};
use crate::player::parametric::HeadphoneProfile;
use crate::task::Effect;
use std::sync::Arc;

/// Async results of the equalizer workflows; feed them to
/// [`Session::apply_equalizer_event`].
#[derive(Debug, Clone)]
pub enum EqualizerEvent {
    /// The headphone profile database was loaded, or why it was not.
    ProfilesLoaded(Result<Arc<[HeadphoneProfile]>, String>),
}

/// Equalizer presets and their editing/dirty bookkeeping.
pub struct EqualizerState {
    pub preset: Option<EqPreset>,
    pub preset_manager: EqPresetManager,
    pub all_presets: Vec<EqPresetData>,
    pub active_preset_name: Option<String>,
    pub dirty: bool,
    /// The headphone profiles to choose from; empty until
    /// [`Session::load_headphone_profiles`] has run.
    pub headphone_profiles: Arc<[HeadphoneProfile]>,
    pub headphone_profiles_loading: bool,
    /// Why the last load of the profiles failed; cleared when a load starts.
    pub headphone_profiles_error: Option<String>,
}

impl EqualizerState {
    /// Loads every stored preset and restores the active preset name from
    /// the config.
    ///
    /// If the presets directory cannot be created, a warning is logged and
    /// only the built-in presets are available (saving custom ones fails).
    pub(super) fn new(config: &Config) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let preset_manager = {
            let dir = crate::paths::config_dir().join("eq_presets");
            EqPresetManager::new(dir.clone()).unwrap_or_else(|e| {
                tracing::warn!("Failed to create the EQ presets directory: {e}");
                EqPresetManager::at(dir)
            })
        };
        #[cfg(target_arch = "wasm32")]
        let preset_manager = EqPresetManager::in_browser();
        let all_presets = preset_manager.load_all();
        let active_preset_name = (!config.active_eq_preset_name.is_empty())
            .then(|| config.active_eq_preset_name.clone());
        Self {
            preset: None,
            preset_manager,
            all_presets,
            active_preset_name,
            dirty: false,
            headphone_profiles: Arc::default(),
            headphone_profiles_loading: false,
            headphone_profiles_error: None,
        }
    }
}

/// Equalizer workflows: they edit the persisted band/preamp values in
/// [`Config`], mirror them into the live DSP of the player and keep the
/// preset bookkeeping of [`EqualizerState`]. Persisting the config is up to
/// the caller.
impl Session {
    /// Sets one band's gain (clamped to ±12 dB).
    pub fn eq_set_band(&mut self, index: usize, gain_db: f32) {
        let clamped = clamp_band_db(gain_db);
        if index < self.config.config.equalizer_bands.len() {
            self.config.config.equalizer_bands[index] = clamped;
        }
        // Update the live DSP filter.
        if let Some(player) = &self.playback.player {
            player.eq_controller().set_band(index, clamped);
        }
        self.equalizer.preset = None;
        self.equalizer.dirty = true;
    }

    /// Applies a built-in shape to all bands.
    pub fn eq_set_preset(&mut self, preset: EqPreset) {
        let gains = preset.gains();
        self.config.config.equalizer_bands = gains.to_vec();
        // Update all 10 bands in the live DSP.
        if let Some(player) = &self.playback.player {
            player.eq_controller().set_all(&gains);
        }
        self.equalizer.preset = Some(preset);
    }

    /// Enables or bypasses the equalizer.
    pub fn eq_set_enabled(&mut self, enabled: bool) {
        self.config.config.equalizer_enabled = enabled;
        if let Some(player) = &self.playback.player {
            player.eq_controller().set_enabled(enabled);
        }
    }

    /// Sets the preamp (clamped to -20..+10 dB).
    pub fn eq_set_preamp(&mut self, preamp_db: f32) {
        let clamped = clamp_preamp_db(preamp_db);
        self.config.config.equalizer_preamp = clamped;
        if let Some(player) = &self.playback.player {
            player.eq_controller().set_preamp_db(clamped);
        }
        tracing::debug!("Preamp set to {:+.1} dB", clamped);
        self.equalizer.preset = None;
        self.equalizer.dirty = true;
    }

    /// Loads the preset named `name` from the combined preset list; a no-op
    /// for an unknown name.
    pub fn eq_select_preset(&mut self, name: String) {
        let Some(preset) = self.equalizer.all_presets.iter().find(|p| p.name == name) else {
            return;
        };
        let bands = preset.bands.map(clamp_band_db);
        let preamp = clamp_preamp_db(preset.preamp);
        self.config.config.equalizer_bands = bands.to_vec();
        self.config.config.equalizer_preamp = preamp;
        if let Some(player) = &self.playback.player {
            let eq = player.eq_controller();
            eq.set_all(&bands);
            eq.set_preamp_db(preamp);
        }
        self.equalizer.active_preset_name = Some(name.clone());
        self.config.config.active_eq_preset_name = name;
        self.equalizer.dirty = false;
        self.equalizer.preset = None; // clear legacy preset tracking
    }

    /// The current band/preamp values as a custom preset called `name`.
    fn eq_snapshot(&self, name: String) -> EqPresetData {
        let mut bands = [0.0_f32; 10];
        for (slot, v) in bands.iter_mut().zip(&self.config.config.equalizer_bands) {
            *slot = *v;
        }
        EqPresetData {
            name,
            bands,
            preamp: self.config.config.equalizer_preamp,
            source: PresetSource::Custom,
        }
    }

    /// Overwrites the active custom preset with the current values.
    ///
    /// # Errors
    /// The active preset is built in, or it could not be written.
    pub fn eq_save_preset(&mut self) -> Result<(), String> {
        let Some(name) = self.equalizer.active_preset_name.clone() else {
            return Ok(());
        };
        let preset = self.eq_snapshot(name);
        self.equalizer
            .preset_manager
            .save_preset(&preset)
            .inspect_err(|e| tracing::error!("Failed to save preset: {e}"))?;
        self.equalizer.all_presets = self.equalizer.preset_manager.load_all();
        self.equalizer.dirty = false;
        Ok(())
    }

    /// Saves the current values as a new custom preset called `name` and
    /// makes it the active one.
    ///
    /// # Errors
    /// The name is blank or a built-in preset's, or the preset could not be
    /// written.
    pub fn eq_save_preset_as(&mut self, name: String) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Cannot save preset with empty name".to_owned());
        }
        let preset = self.eq_snapshot(name.clone());
        self.equalizer
            .preset_manager
            .save_preset(&preset)
            .inspect_err(|e| tracing::error!("Failed to save preset: {e}"))?;
        self.equalizer.all_presets = self.equalizer.preset_manager.load_all();
        self.equalizer.active_preset_name = Some(name.clone());
        self.config.config.active_eq_preset_name = name;
        self.equalizer.dirty = false;
        Ok(())
    }

    /// Deletes the active custom preset.
    ///
    /// # Errors
    /// The active preset is built in, or it could not be removed.
    pub fn eq_delete_preset(&mut self) -> Result<(), String> {
        let Some(name) = self.equalizer.active_preset_name.clone() else {
            return Ok(());
        };
        self.equalizer
            .preset_manager
            .delete_preset(&name)
            .inspect_err(|e| tracing::error!("Failed to delete preset: {e}"))?;
        self.equalizer.all_presets = self.equalizer.preset_manager.load_all();
        self.equalizer.active_preset_name = None;
        self.config.config.active_eq_preset_name = String::new();
        self.equalizer.dirty = false;
        Ok(())
    }

    /// Resets to Flat: all bands 0, preamp 0, no preset selected.
    pub fn eq_reset(&mut self) {
        self.config.config.equalizer_bands = vec![0.0; 10];
        self.config.config.equalizer_preamp = 0.0;
        if let Some(player) = &self.playback.player {
            let eq = player.eq_controller();
            eq.set_all(&[0.0; 10]);
            eq.set_preamp_db(0.0);
        }
        self.equalizer.active_preset_name = None;
        self.config.config.active_eq_preset_name = String::new();
        self.equalizer.preset = None;
        self.equalizer.dirty = false;
    }

    /// Applies a headphone correction profile, or removes the current one.
    ///
    /// Up to 0.29 a correction was written into the ten bands, so the first
    /// profile resets them: it must not be corrected twice. Later ones keep
    /// what the user has set on top.
    pub fn eq_set_headphone_profile(&mut self, profile: Option<HeadphoneProfile>) {
        if profile.is_some() && self.config.config.headphone_profile.is_none() {
            self.eq_reset();
        }
        if let Some(player) = &self.playback.player {
            player.eq_controller().set_profile(profile.as_ref());
        }
        self.config.config.headphone_profile = profile;
    }

    /// Loads the headphone profile database; a no-op while that is already
    /// under way.
    pub fn load_headphone_profiles(&mut self) -> Effect<EqualizerEvent> {
        if self.equalizer.headphone_profiles_loading {
            return Effect::none();
        }
        self.equalizer.headphone_profiles_loading = true;
        self.equalizer.headphone_profiles_error = None;
        Effect::future(async {
            EqualizerEvent::ProfilesLoaded(opra::load(crate::paths::cache_dir()).await)
        })
    }

    /// Takes in an async result.
    pub fn apply_equalizer_event(&mut self, event: EqualizerEvent) {
        match event {
            EqualizerEvent::ProfilesLoaded(result) => {
                self.equalizer.headphone_profiles_loading = false;
                match result {
                    Ok(profiles) => {
                        tracing::info!("Loaded {} headphone profiles", profiles.len());
                        self.equalizer.headphone_profiles = profiles;
                    }
                    Err(e) => {
                        tracing::error!("Failed to load the headphone profiles: {e}");
                        self.equalizer.headphone_profiles_error = Some(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::player::parametric::HeadphoneProfile;
    use crate::session::test_support::test_session;

    fn profile(name: &str) -> HeadphoneProfile {
        HeadphoneProfile {
            name: name.into(),
            author: String::new(),
            details: String::new(),
            preamp_db: -3.0,
            filters: Vec::new(),
        }
    }

    #[test]
    fn only_the_first_headphone_profile_resets_the_bands() {
        let mut session = test_session();
        session.eq_set_band(0, 6.0);
        session.eq_set_headphone_profile(Some(profile("a")));
        assert_eq!(session.config.config.equalizer_bands, [0.0; 10]);

        session.eq_set_band(0, 2.0);
        session.eq_set_headphone_profile(Some(profile("b")));
        session.eq_set_headphone_profile(None);
        assert_eq!(session.config.config.equalizer_bands[0], 2.0);
        assert_eq!(session.config.config.headphone_profile, None);
    }
}
