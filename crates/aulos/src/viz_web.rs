//! The visualizer, as the browser has it: not at all.
//!
//! lactea draws with wgpu 31 and always enables its WebGPU bindings on the web; gpui-ce's web
//! renderer is wgpu 29, which has the same bindings. wasm-bindgen exports both crates' string
//! enums under the same names (`GpuAddressMode`, ...) and refuses to link the module, so lactea
//! cannot be in the same page as gpui-ce until one of the two moves to the other's wgpu.
//!
//! The app never opens the visualizer here (`SUPPORTED`); this keeps the rest of the code, which
//! holds a [`Viz`] inside the visualizer view, compiling unchanged.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aulos_core::player::pcm::PcmBuffer;
use aulos_core::visualizer::presets::PresetEntry;
use gpui::{AnyElement, Window};

/// Whether this build has a visualizer.
pub const SUPPORTED: bool = false;

/// What the visualizer remembers between openings (kept in the config).
#[derive(Clone)]
pub struct Settings {
    pub locked: bool,
    pub sensitivity: f32,
    pub preset: Option<PathBuf>,
}

impl Settings {
    pub fn from_config(config: &aulos_core::config::Config) -> Self {
        Self {
            locked: config.visualizer_locked,
            sensitivity: config.visualizer_sensitivity,
            preset: config.visualizer_preset.clone(),
        }
    }
}

/// What the user asked of the visualizer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Command {
    Next,
    Previous,
    ToggleLock,
    Load(PathBuf),
}

/// No engine: the settings pass through and nothing is drawn.
pub struct Viz {
    settings: Settings,
    entries: Arc<Vec<PresetEntry>>,
}

impl Viz {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            entries: Arc::default(),
        }
    }

    pub fn command(&mut self, _command: Command) {}

    pub fn locked(&self) -> bool {
        self.settings.locked
    }

    pub fn set_sensitivity(&mut self, sensitivity: f32) {
        self.settings.sensitivity = sensitivity.clamp(0.0, 2.0);
    }

    pub fn entries(&self) -> &Arc<Vec<PresetEntry>> {
        &self.entries
    }

    pub fn current(&self) -> Option<&Path> {
        None
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn no_gpu(&self) -> bool {
        false
    }

    pub fn preset_count(&self) -> usize {
        0
    }

    pub fn preset_name(&self) -> Option<String> {
        None
    }

    pub fn error(&self) -> Option<&str> {
        None
    }

    pub fn surface(&self) -> Option<AnyElement> {
        None
    }

    pub fn suspend(&mut self) {}

    pub fn frame(&mut self, _window: &mut Window, _pcm: &Mutex<PcmBuffer>) {}
}
