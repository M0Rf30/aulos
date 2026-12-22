//! Colours, spacing and fonts.

use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{App, ColorExt, Global, Rems, Rgba, SharedString, rems, rgb};

use crate::system_look::SystemLook;

/// One rem in `dp` units. Every layout length in the UI is a [`dp`] so the whole
/// window scales with `Window::set_rem_size` (UI zoom); never use `px()` for layout.
pub const REM: f32 = 16.0;

/// A layout length of `v` logical px at 100% zoom.
pub fn dp(v: f32) -> Rems {
    rems(v / REM)
}

/// Spacing scale (dp).
pub mod sp {
    pub const S7: f32 = 16.0;
    pub const S9: f32 = 24.0;
    pub const S10: f32 = 32.0;
}

/// Corner radii: the set shared with the Mandara desktop (its Kvantum theme).
pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 12.0;
}

/// Layout sizes (dp).
pub mod size {
    pub const SIDEBAR: f32 = 245.0;
    pub const RAIL: f32 = 65.0;
    /// Below this window width the sidebar collapses to an icon rail.
    pub const COLLAPSE_BELOW: f32 = 1040.0;
    /// Below this window width the layout is `WidthClass::Compact`.
    pub const COMPACT_BELOW: f32 = 640.0;
    pub const NOW_BAR: f32 = 76.0;
    pub const TOOLBAR: f32 = 56.0;
    pub const MINI_BAR: f32 = 64.0;
    pub const TAB_BAR: f32 = 80.0;
    /// Smallest hit target on touch.
    pub const TOUCH: f32 = 48.0;
    /// A two-line track row on the phone layout.
    pub const TRACK_ROW_COMPACT: f32 = 64.0;
    /// The layout never gets narrower than this: zoom is capped to fit.
    pub const MIN_WIDTH: f32 = 320.0;
}

/// Animation durations (seconds).
pub mod motion {
    pub const ACCENT: f32 = 0.40;
    pub const TOAST_LIFE: f32 = 5.0;
    /// Errors take longer to read.
    pub const TOAST_ERROR_LIFE: f32 = 9.0;
    pub const PANEL: f32 = 0.18;
    pub const CROSSFADE: f32 = 0.24;
    pub const CROSSFADE_SLOW: f32 = 0.60;
}

/// Window width bucket, driving how much of the layout is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WidthClass {
    Compact,
    Medium,
    Expanded,
}

impl WidthClass {
    /// The class of a window `width` dp wide.
    pub fn of(width: f32) -> Self {
        if width < size::COMPACT_BELOW {
            Self::Compact
        } else if width < size::COLLAPSE_BELOW {
            Self::Medium
        } else {
            Self::Expanded
        }
    }

    pub fn is_compact(self) -> bool {
        self == Self::Compact
    }
}

/// The bundled font families (registered in `fonts.rs`), used unless the desktop names an
/// installed one (see [`set_fonts`]).
pub const FONT: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// The desktop's installed UI and monospace families, when it names them.
static SYSTEM_FONTS: RwLock<(Option<SharedString>, Option<SharedString>)> =
    RwLock::new((None, None));

/// Replaces the families [`font`] and [`font_mono`] return (`None`: the bundled one).
#[cfg(target_os = "linux")]
pub fn set_fonts(ui: Option<SharedString>, mono: Option<SharedString>) {
    *SYSTEM_FONTS.write().unwrap_or_else(|e| e.into_inner()) = (ui, mono);
}

/// The family of running text.
pub fn font() -> SharedString {
    let fonts = SYSTEM_FONTS.read().unwrap_or_else(|e| e.into_inner());
    fonts.0.clone().unwrap_or(SharedString::new_static(FONT))
}

/// The family of times, counts and codes.
pub fn font_mono() -> SharedString {
    let fonts = SYSTEM_FONTS.read().unwrap_or_else(|e| e.into_inner());
    fonts
        .1
        .clone()
        .unwrap_or(SharedString::new_static(FONT_MONO))
}

/// Times and counts: the mono face on desktop, tabular figures of the UI font on the phone
/// layout (letter-spaced mono reads as noise at 11-12 dp).
pub trait FiguresExt: gpui::Styled + Sized {
    fn figures(self, compact: bool) -> Self {
        if compact {
            self.font_family(font())
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".to_owned(),
                    1,
                )])))
        } else {
            self.font_family(font_mono())
        }
    }
}

impl<T: gpui::Styled + Sized> FiguresExt for T {}

/// Neutral colours of one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub bg: Rgba,
    pub bg_sidebar: Rgba,
    pub bg_bar: Rgba,
    /// Cards, dialogs, empty-state tiles.
    pub surface_1: Rgba,
    /// Segmented-control track, inset wells.
    pub surface_2: Rgba,
    /// Popup menus.
    pub surface_3: Rgba,
    /// Selected nav item / row.
    pub surface_sel: Rgba,
    /// Neutral buttons.
    pub surface_hi: Rgba,
    /// The selected segment of a segmented control.
    pub seg_sel: Rgba,
    /// Hovered row.
    pub hover: Rgba,
    /// Selected row in lists.
    pub row_sel: Rgba,
    pub stroke: Rgba,
    /// Borders that must read on `surface_1/3` (menus, dialogs).
    pub stroke_strong: Rgba,
    /// Text field borders.
    pub input_bd: Rgba,
    /// Progress/slider rail.
    pub track: Rgba,
    /// The hairline between chrome regions.
    pub line: Rgba,
    pub text: Rgba,
    pub text_1: Rgba,
    pub text_15: Rgba,
    pub text_2: Rgba,
    pub text_3: Rgba,
    pub text_4: Rgba,
    /// Disabled glyphs.
    pub text_5: Rgba,
    /// Fixed brand accent for empty states and scan progress.
    pub reed: Rgba,
    pub danger: Rgba,
    pub warn: Rgba,
    pub ok: Rgba,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let pick = |d: u32, l: u32| rgb(if dark { d } else { l });
        Self {
            dark,
            bg: pick(0x141312, 0xF7F5F1),
            bg_sidebar: pick(0x0F0E0D, 0xEFECE6),
            bg_bar: pick(0x100F0E, 0xFBFAF7),
            surface_1: pick(0x1A1917, 0xFFFFFF),
            surface_2: pick(0x1C1B19, 0xF1EEE9),
            surface_3: pick(0x252321, 0xFFFFFF),
            surface_sel: pick(0x262421, 0xE6E2DB),
            surface_hi: pick(0x2A2826, 0xE9E5DE),
            seg_sel: pick(0x2F2D2A, 0xFFFFFF),
            hover: pick(0x1E1C1A, 0xEFECE6),
            row_sel: pick(0x2A2724, 0xE6E2DB),
            stroke: pick(0x2A2826, 0xE2DED7),
            stroke_strong: pick(0x3A3734, 0xCFCAC1),
            input_bd: pick(0x34312D, 0xCFCAC1),
            track: pick(0x2E2B28, 0xDDD8D0),
            line: pick(0x22201E, 0xE2DED7),
            text: pick(0xEDEAE4, 0x1A1917),
            text_1: pick(0xD6D2CA, 0x3B3833),
            text_15: pick(0xC2BDB4, 0x3B3833),
            // The tertiary text roles carry real content (artists, durations, hints), so they
            // keep 4.5:1 against the page and the panels (WCAG AA); only `text_5`, which is for
            // disabled glyphs, stays below it (3:1).
            text_2: pick(0xB0ABA2, 0x57534C),
            text_3: pick(0x9A958B, 0x625E57),
            text_4: pick(0x86817A, 0x6E6A62),
            text_5: pick(0x726E66, 0x857F76),
            reed: pick(0xE07A5F, 0xB4543C),
            danger: pick(0xE5675A, 0xB83A2E),
            warn: pick(0xE3B14F, 0x9A6B12),
            ok: pick(0x6DBE8A, 0x2F7D4E),
        }
    }

    /// The palette of the desktop (`dark` is the system's light/dark choice): the roles the
    /// Settings portal publishes are mapped onto the neutrals and the rest is derived from them
    /// in Oklab, with the ratios of the built-in palette. A desktop that only publishes an
    /// accent colour changes the brand accent and nothing else; one that publishes nothing
    /// gives [`Palette::new`].
    pub fn from_system(look: &SystemLook, dark: bool) -> Self {
        let mut pal = Self::new(dark);
        if let Some(accent) = look.accent_fill() {
            pal.reed = accent;
        }
        let Some(sys) = &look.palette else {
            return pal;
        };
        let (Some(bg), Some(fg)) = (sys.bg, sys.fg) else {
            return pal;
        };
        let toward_fg = |from: Rgba, t: f32| mix_oklab(from, fg, t);
        let panel = sys.panel.unwrap_or(bg);
        let surface = sys.surface.unwrap_or_else(|| toward_fg(bg, 0.04));
        let raised = sys
            .surface_raised
            .unwrap_or_else(|| toward_fg(surface, 0.08));
        let border = sys.border.unwrap_or_else(|| toward_fg(bg, 0.13));
        // A desktop's own colours decide the ramp, but text that carries content stays readable
        // on every ground it is drawn on: the ramp stops short of the step where it would not,
        // keeping its order (`rank` steps from the faintest content role).
        let grounds = [bg, panel, sys.titlebar.unwrap_or(panel), surface];
        let readable = readable_mix(fg, bg, &grounds, MIN_TEXT_CONTRAST);
        let text = |t: f32, rank: f32| mix_oklab(fg, bg, t.min(readable - 0.03 * rank));
        Self {
            dark,
            bg,
            bg_sidebar: panel,
            bg_bar: sys.titlebar.unwrap_or(panel),
            surface_1: surface,
            surface_2: toward_fg(surface, 0.04),
            surface_3: raised,
            surface_sel: toward_fg(bg, 0.10),
            surface_hi: toward_fg(surface, 0.08),
            seg_sel: raised,
            hover: toward_fg(bg, 0.05),
            row_sel: toward_fg(bg, 0.11),
            stroke: border,
            stroke_strong: toward_fg(border, 0.18),
            input_bd: toward_fg(border, 0.10),
            track: toward_fg(bg, 0.14),
            line: if dark {
                mix_oklab(bg, border, 0.6)
            } else {
                border
            },
            text: fg,
            text_1: text(0.11, 4.0),
            text_15: text(0.21, 3.0),
            text_2: text(0.35, 2.0),
            text_3: text(0.45, 1.0),
            text_4: text(0.60, 0.0),
            text_5: mix_oklab(fg, bg, 0.78_f32.min(readable_mix(fg, bg, &grounds, 3.0))),
            reed: pal.reed,
            danger: sys.error.unwrap_or(pal.danger),
            warn: sys.warning.unwrap_or(pal.warn),
            ok: sys.success.unwrap_or(pal.ok),
        }
    }

    /// The scrim behind modal dialogs.
    pub fn scrim(&self) -> Rgba {
        Rgba::new(16.0 / 255.0, 15.0 / 255.0, 14.0 / 255.0, 209.0 / 255.0)
    }
}

/// How a track's/album's audio quality is labelled.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    Lossy,
    Cd,
    HiRes,
    Dsd,
}

impl Quality {
    /// The tier badge of `track` (`None`: unknown).
    pub fn of(track: &aulos_core::library::Track) -> Option<Self> {
        use aulos_core::library::quality::{self, AudioQuality};
        match quality::classify(&track.suffix, track.sample_rate, track.bit_depth) {
            AudioQuality::Unknown => None,
            AudioQuality::Lossy => Some(Self::Lossy),
            AudioQuality::CdLossless => Some(Self::Cd),
            AudioQuality::HiRes => Some(Self::HiRes),
            AudioQuality::Dsd => Some(Self::Dsd),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::Lossy => aulos_core::fl!("quality-lossy"),
            Self::Cd => aulos_core::fl!("quality-cd"),
            Self::HiRes => aulos_core::fl!("quality-hires"),
            Self::Dsd => aulos_core::fl!("quality-dsd"),
        }
    }

    pub fn fg(self, dark: bool) -> Rgba {
        rgb(match (self, dark) {
            (Self::Lossy, true) => 0xBDB8AF,
            (Self::Lossy, false) => 0x5E5A53,
            (Self::Cd, true) => 0x9DBDF0,
            (Self::Cd, false) => 0x2F5DA8,
            (Self::HiRes, true) => 0xE7C27D,
            (Self::HiRes, false) => 0x8A5F12,
            (Self::Dsd, true) => 0xC9AEF2,
            (Self::Dsd, false) => 0x6B44B0,
        })
    }

    pub fn bg(self, dark: bool) -> Rgba {
        self.fg(dark).opacity(if dark { 0.11 } else { 0.09 })
    }

    pub fn border(self, dark: bool) -> Rgba {
        self.fg(dark).opacity(0.30)
    }
}

/// The palette and accent in force, as a gpui global so stateless widgets (`RenderOnce`) read
/// them from `cx` instead of taking them as parameters. `AulosApp` keeps it current.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub pal: Palette,
    pub accent: Accent,
}

impl Global for Theme {}

static MOTION_REDUCED: AtomicBool = AtomicBool::new(false);

/// Applies the reduce-motion setting: gpui's flag (read through `cx.reduce_motion()`) and the
/// process-wide one [`motion_reduced`] reads, for helpers that have no `App` at hand.
pub fn set_reduce_motion(cx: &mut App, on: bool) {
    MOTION_REDUCED.store(on, Ordering::Relaxed);
    cx.set_reduce_motion(on);
}

/// Whether looping and decorative animations are off.
pub fn motion_reduced() -> bool {
    MOTION_REDUCED.load(Ordering::Relaxed)
}

/// `cx.pal()` / `cx.accent()` anywhere an `App` (or a `Context`) is at hand.
pub trait ThemeExt {
    fn pal(&self) -> Palette;
    fn accent(&self) -> Accent;
}

impl ThemeExt for App {
    fn pal(&self) -> Palette {
        self.global::<Theme>().pal
    }

    fn accent(&self) -> Accent {
        self.global::<Theme>().accent
    }
}

/// Linear interpolation of two colours, `t` in `0..=1`.
pub fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: f32, y: f32| x + (y - x) * t;
    Rgba::new(
        mix(a.color.red, b.color.red),
        mix(a.color.green, b.color.green),
        mix(a.color.blue, b.color.blue),
        mix(a.alpha, b.alpha),
    )
}

/// Cover-derived accent after normalisation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Accent {
    /// Progress, play button, toggles.
    pub fill: Rgba,
    /// Glyphs on `fill`.
    pub on_fill: Rgba,
    /// The accent as text on the page background.
    pub text: Rgba,
    /// Current-row background.
    pub row_tint: Rgba,
}

impl Accent {
    /// Normalises a cover colour (`None`: nothing playing or no dominant hue) for `pal`.
    pub fn from_cover(color: Option<[f32; 3]>, pal: &Palette) -> Self {
        let fill = match color.map(oklch_of) {
            Some((l, c, h)) if c >= 0.035 => {
                let (lo, hi) = if pal.dark { (0.70, 0.82) } else { (0.48, 0.56) };
                from_oklch(l.clamp(lo, hi), c.min(0.15), h)
            }
            _ => pal.reed,
        };
        Self::from_fill(fill, pal)
    }

    /// The desktop's accent colour (`None`: it publishes none). Glyphs on it use the palette's
    /// `accent-fg` when there is one.
    pub fn from_system(look: &SystemLook, pal: &Palette) -> Option<Self> {
        let fill = look.accent_fill()?;
        let mut accent = Self::from_fill(fill, pal);
        if let Some(on_fill) = look.palette.as_ref().and_then(|p| p.accent_fg) {
            accent.on_fill = on_fill;
        }
        Some(accent)
    }

    /// The accent `t` of the way from `self` to `other`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            fill: lerp_color(self.fill, other.fill, t),
            on_fill: lerp_color(self.on_fill, other.on_fill, t),
            text: lerp_color(self.text, other.text, t),
            row_tint: lerp_color(self.row_tint, other.row_tint, t),
        }
    }

    /// The accent as text or an active glyph on the surfaces that stay dark in every theme (the
    /// expanded view, the visualizer).
    pub fn text_on_dark(&self) -> Rgba {
        Self::from_fill(self.fill, &Palette::new(true)).text
    }

    fn from_fill(fill: Rgba, pal: &Palette) -> Self {
        let on_fill = ink_on(fill);
        let (l, c, h) = oklch_of(channels(fill));
        let text = if pal.dark {
            from_oklch(l.max(0.84), c, h)
        } else {
            from_oklch(l.min(0.46), c, h)
        };
        Self {
            fill,
            on_fill,
            text,
            row_tint: fill.opacity(0.10),
        }
    }
}

/// White or the dark ink, whichever reads better on `fill`.
pub fn ink_on(fill: Rgba) -> Rgba {
    let dark_ink = rgb(0x06_161B);
    let white = rgb(0xFFFFFF);
    if contrast(white, fill) > contrast(dark_ink, fill) {
        white
    } else {
        dark_ink
    }
}

pub fn channels(c: Rgba) -> [f32; 3] {
    [c.color.red, c.color.green, c.color.blue]
}

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// `(lightness, a, b)` of an sRGB colour in Oklab.
fn oklab_of([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (srgb_to_lin(r), srgb_to_lin(g), srgb_to_lin(b));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

/// `(lightness, chroma, hue in radians)` of an sRGB colour.
fn oklch_of(rgb: [f32; 3]) -> (f32, f32, f32) {
    let (l, a, b) = oklab_of(rgb);
    (l, (a * a + b * b).sqrt(), b.atan2(a))
}

/// The colour `t` of the way from `a` to `b`, interpolated in Oklab (opaque).
pub fn mix_oklab(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let (la, aa, ba) = oklab_of(channels(a));
    let (lb, ab, bb) = oklab_of(channels(b));
    let mix = |x: f32, y: f32| x + (y - x) * t;
    from_oklab(mix(la, lb), mix(aa, ab), mix(ba, bb))
}

/// An OKLCH colour with the hue in degrees.
pub fn oklch(l: f32, c: f32, h_deg: f32) -> Rgba {
    from_oklch(l, c, h_deg.to_radians())
}

fn from_oklch(l: f32, c: f32, h: f32) -> Rgba {
    from_oklab(l, c * h.cos(), c * h.sin())
}

fn from_oklab(l: f32, a: f32, b: f32) -> Rgba {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    Rgba::new(
        lin_to_srgb(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_93 * s_),
        lin_to_srgb(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
        lin_to_srgb(-0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
        1.0,
    )
}

fn luminance(c: Rgba) -> f32 {
    let [r, g, b] = channels(c).map(srgb_to_lin);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The contrast text needs against its ground (WCAG AA for normal text).
const MIN_TEXT_CONTRAST: f32 = 4.5;

/// The furthest `t` of the way from `fg` to `bg` ([`mix_oklab`]) at which the mix still reads at
/// `min` contrast on every one of `grounds` (zero when not even `fg` does).
fn readable_mix(fg: Rgba, bg: Rgba, grounds: &[Rgba], min: f32) -> f32 {
    (0..=100)
        .rev()
        .map(|step| step as f32 / 100.0)
        .find(|t| {
            let color = mix_oklab(fg, bg, *t);
            grounds.iter().all(|ground| contrast(color, *ground) >= min)
        })
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_look::SystemPalette;

    fn close(a: Rgba, b: Rgba) -> bool {
        (a.color.red - b.color.red).abs() < 0.01
            && (a.color.green - b.color.green).abs() < 0.01
            && (a.color.blue - b.color.blue).abs() < 0.01
    }

    fn desktop(dark: bool) -> SystemLook {
        let (bg, fg, panel, surface, raised, border) = if dark {
            (
                rgb(0x10141C),
                rgb(0xE4E8F0),
                rgb(0x0C1016),
                rgb(0x161B25),
                rgb(0x1E2431),
                rgb(0x2A3142),
            )
        } else {
            (
                rgb(0xF4F6FA),
                rgb(0x1B2030),
                rgb(0xEAEDF3),
                rgb(0xFFFFFF),
                rgb(0xFFFFFF),
                rgb(0xD5DAE5),
            )
        };
        SystemLook {
            palette: Some(SystemPalette {
                bg: Some(bg),
                fg: Some(fg),
                panel: Some(panel),
                surface: Some(surface),
                surface_raised: Some(raised),
                border: Some(border),
                accent: Some(rgb(0x6C8CFF)),
                accent_fg: Some(rgb(0x0A0F1F)),
                error: Some(rgb(0xFF5577)),
                ..SystemPalette::default()
            }),
            ..SystemLook::default()
        }
    }

    /// Every text role that carries content reads on every ground it is drawn on.
    fn assert_readable(pal: &Palette, label: &str) {
        let grounds = [
            ("bg", pal.bg),
            ("sidebar", pal.bg_sidebar),
            ("bar", pal.bg_bar),
            ("surface_1", pal.surface_1),
        ];
        let roles = [
            ("text", pal.text),
            ("text_1", pal.text_1),
            ("text_15", pal.text_15),
            ("text_2", pal.text_2),
            ("text_3", pal.text_3),
            ("text_4", pal.text_4),
        ];
        for (role, color) in roles {
            for (ground, back) in grounds {
                let ratio = contrast(color, back);
                assert!(
                    ratio >= MIN_TEXT_CONTRAST,
                    "{label}: {role} on {ground} is {ratio:.2}:1"
                );
            }
        }
        // Disabled glyphs are exempt from AA but must stay visible.
        for (ground, back) in grounds {
            let ratio = contrast(pal.text_5, back);
            assert!(ratio >= 3.0, "{label}: text_5 on {ground} is {ratio:.2}:1");
        }
    }

    #[test]
    fn the_palettes_keep_text_readable() {
        assert_readable(&Palette::new(true), "dark");
        assert_readable(&Palette::new(false), "light");
        for dark in [true, false] {
            let pal = Palette::from_system(&desktop(dark), dark);
            assert_readable(&pal, if dark { "system dark" } else { "system light" });
        }
    }

    #[test]
    fn fills_and_dark_surfaces_keep_their_text_readable() {
        for dark in [true, false] {
            let pal = Palette::new(dark);
            // Error toasts.
            let ratio = contrast(ink_on(pal.danger), pal.danger);
            assert!(ratio >= MIN_TEXT_CONTRAST, "ink on danger is {ratio:.2}:1");
            // The expanded view's base.
            let text = Accent::from_cover(None, &pal).text_on_dark();
            let ratio = contrast(text, rgb(0x061218));
            assert!(ratio >= MIN_TEXT_CONTRAST, "accent on dark is {ratio:.2}:1");
        }
    }

    #[test]
    fn oklab_mixing_keeps_its_endpoints_and_stays_between_them() {
        let (a, b) = (rgb(0x102030), rgb(0xE0D0C0));
        assert!(close(mix_oklab(a, b, 0.0), a));
        assert!(close(mix_oklab(a, b, 1.0), b));
        let mid = mix_oklab(a, b, 0.5);
        assert!(luminance(a) < luminance(mid) && luminance(mid) < luminance(b));
    }

    #[test]
    fn the_desktop_palette_replaces_the_neutrals() {
        let look = desktop(true);
        let sys = look.palette.clone().unwrap();
        let pal = Palette::from_system(&look, true);
        assert_eq!(pal.bg, sys.bg.unwrap());
        assert_eq!(pal.text, sys.fg.unwrap());
        assert_eq!(pal.bg_sidebar, sys.panel.unwrap());
        assert_eq!(pal.surface_1, sys.surface.unwrap());
        assert_eq!(pal.surface_3, sys.surface_raised.unwrap());
        assert_eq!(pal.stroke, sys.border.unwrap());
        assert_eq!(pal.reed, sys.accent.unwrap());
        assert_eq!(pal.danger, sys.error.unwrap());
        // Roles the desktop leaves out keep Aulos' own.
        assert_eq!(pal.ok, Palette::new(true).ok);
        // The text ramp runs from the foreground towards the background.
        let ramp = [
            pal.text,
            pal.text_1,
            pal.text_15,
            pal.text_2,
            pal.text_3,
            pal.text_4,
            pal.text_5,
        ];
        let lum: Vec<f32> = ramp.iter().map(|c| luminance(*c)).collect();
        assert!(lum.windows(2).all(|w| w[0] > w[1]), "{lum:?}");
        assert!(lum[6] > luminance(pal.bg));
        // Light palettes derive the other way: hover is darker than the page.
        let light = Palette::from_system(&desktop(false), false);
        assert!(luminance(light.hover) < luminance(light.bg));
        assert!(luminance(pal.hover) > luminance(pal.bg));
    }

    #[test]
    fn an_accent_alone_only_recolours_the_brand_accent() {
        let look = SystemLook {
            accent: Some(rgb(0x3584E4)),
            ..SystemLook::default()
        };
        let pal = Palette::from_system(&look, false);
        let own = Palette::new(false);
        assert_eq!(pal.reed, rgb(0x3584E4));
        assert_eq!(
            Palette {
                reed: own.reed,
                ..pal
            },
            own
        );
        assert_eq!(
            Palette::from_system(&SystemLook::default(), true),
            Palette::new(true)
        );
        // A palette without a background or foreground cannot be mapped.
        let partial = SystemLook {
            palette: Some(SystemPalette {
                bg: Some(rgb(0x000000)),
                ..SystemPalette::default()
            }),
            ..SystemLook::default()
        };
        assert_eq!(Palette::from_system(&partial, true), Palette::new(true));
    }

    #[test]
    fn the_system_accent_brings_its_own_glyph_colour() {
        let look = desktop(true);
        let pal = Palette::from_system(&look, true);
        let accent = Accent::from_system(&look, &pal).unwrap();
        assert_eq!(accent.fill, rgb(0x6C8CFF));
        assert_eq!(accent.on_fill, rgb(0x0A0F1F));
        assert!(Accent::from_system(&SystemLook::default(), &pal).is_none());
    }
}
