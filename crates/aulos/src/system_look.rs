//! The desktop's look, as the Settings portal publishes it (`org.freedesktop.portal.Settings`):
//! its colour palette and accent, text scale and fonts. Linux only (see `portal`); everywhere
//! else, and wherever the portal is absent or silent, [`SystemLook`] stays at its defaults and
//! the app keeps its built-in look.
//!
//! The colours are only drawn with when the "Follow system colours" setting is on (see
//! `art.rs`); the text scale and the installed fonts always apply.

use gpui::{Global, Rgba};

#[cfg(target_os = "linux")]
pub mod portal;

/// The `io.github.m0rf30.Palette` colours, every one optional (a desktop or a user may leave
/// keys out). Opaque: an alpha channel in the source is dropped.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemPalette {
    pub bg: Option<Rgba>,
    pub fg: Option<Rgba>,
    pub panel: Option<Rgba>,
    pub surface: Option<Rgba>,
    pub surface_raised: Option<Rgba>,
    pub titlebar: Option<Rgba>,
    pub border: Option<Rgba>,
    pub accent: Option<Rgba>,
    pub accent_fg: Option<Rgba>,
    pub success: Option<Rgba>,
    pub warning: Option<Rgba>,
    pub error: Option<Rgba>,
}

/// What the desktop publishes; a gpui global, replaced whole whenever the portal reports a
/// change. Light/dark is not part of it: gpui reports it as the window's appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct SystemLook {
    /// `org.freedesktop.appearance` `accent-color`.
    pub accent: Option<Rgba>,
    pub palette: Option<SystemPalette>,
    /// `org.gnome.desktop.interface` `text-scaling-factor`; 1.0 when unset.
    pub text_scale: f32,
    /// The family of `font-name`, without its size.
    pub ui_font: Option<String>,
    /// The family of `monospace-font-name`, without its size.
    pub mono_font: Option<String>,
}

impl Default for SystemLook {
    fn default() -> Self {
        Self {
            accent: None,
            palette: None,
            text_scale: 1.0,
            ui_font: None,
            mono_font: None,
        }
    }
}

impl Global for SystemLook {}

impl SystemLook {
    /// The accent colour: the palette's, else the one of `org.freedesktop.appearance`.
    pub fn accent_fill(&self) -> Option<Rgba> {
        self.palette.as_ref().and_then(|p| p.accent).or(self.accent)
    }
}

/// Makes `look` the current one and points [`theme::font`] / [`theme::font_mono`] at its
/// families when they are installed.
#[cfg(target_os = "linux")]
pub fn install(look: SystemLook, cx: &mut gpui::App) {
    use crate::theme;
    use gpui::SharedString;

    let installed = cx.text_system().all_font_names();
    let pick = |family: &Option<String>| {
        family
            .as_ref()
            .filter(|name| installed.iter().any(|n| n == *name))
            .map(|name| SharedString::from(name.clone()))
    };
    theme::set_fonts(pick(&look.ui_font), pick(&look.mono_font));
    cx.set_global(look);
}
