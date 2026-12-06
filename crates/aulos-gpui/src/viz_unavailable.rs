//! The visualizer's stand-in where the Vulkan interop does not exist (macOS, Windows): the same
//! interface as `viz.rs`, with an error where the picture would be.

use std::path::PathBuf;
use std::sync::Mutex;

use aulos_core::player::pcm::PcmBuffer;
use gpui::{AnyElement, Window};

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Next,
    Previous,
    ToggleLock,
}

pub struct Viz {
    settings: Settings,
}

impl Viz {
    pub fn new(settings: Settings) -> Self {
        Self { settings }
    }

    pub fn command(&mut self, _command: Command) {}

    pub fn locked(&self) -> bool {
        self.settings.locked
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn preset_count(&self) -> usize {
        0
    }

    pub fn preset_name(&self) -> Option<String> {
        None
    }

    pub fn error(&self) -> Option<&str> {
        Some("The visualizer is not available on this platform yet.")
    }

    pub fn surface(&self) -> Option<AnyElement> {
        None
    }

    pub fn suspend(&mut self) {}

    pub fn frame(&mut self, _window: &Window, _pcm: &Mutex<PcmBuffer>) {}
}
