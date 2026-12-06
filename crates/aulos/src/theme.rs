//! Colours, spacing and fonts.

use gpui::{App, ColorExt, Global, Rems, Rgba, rems, rgb};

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

/// Corner radii.
pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const LG: f32 = 10.0;
    pub const XL: f32 = 12.0;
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

/// Font families (registered in `fonts.rs`).
pub const FONT: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// Times and counts: the mono face on desktop, tabular figures of the UI font on the phone
/// layout (letter-spaced mono reads as noise at 11-12 dp).
pub trait FiguresExt: gpui::Styled + Sized {
    fn figures(self, compact: bool) -> Self {
        if compact {
            self.font_family(FONT)
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".to_owned(),
                    1,
                )])))
        } else {
            self.font_family(FONT_MONO)
        }
    }
}

impl<T: gpui::Styled + Sized> FiguresExt for T {}

/// Neutral colours of one theme.
#[derive(Clone, Copy, Debug)]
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
            text: pick(0xEDEAE4, 0x1A1917),
            text_1: pick(0xD6D2CA, 0x3B3833),
            text_15: pick(0xC2BDB4, 0x3B3833),
            text_2: pick(0xA8A39A, 0x5E5A53),
            text_3: pick(0x888378, 0x6B665E),
            text_4: pick(0x6A665F, 0x8F8A81),
            text_5: pick(0x4A4642, 0xBDB8AF),
            reed: pick(0xE07A5F, 0xB4543C),
            danger: pick(0xE5675A, 0xB83A2E),
            warn: pick(0xE3B14F, 0x9A6B12),
            ok: pick(0x6DBE8A, 0x2F7D4E),
        }
    }

    /// The hairline between chrome regions (a touch darker than `stroke` in dark mode).
    pub fn line(&self) -> Rgba {
        if self.dark {
            rgb(0x22201E)
        } else {
            self.stroke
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Lossy => "LOSSY",
            Self::Cd => "CD",
            Self::HiRes => "HI-RES",
            Self::Dsd => "DSD",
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

    /// The accent `t` of the way from `self` to `other`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            fill: lerp_color(self.fill, other.fill, t),
            on_fill: lerp_color(self.on_fill, other.on_fill, t),
            text: lerp_color(self.text, other.text, t),
            row_tint: lerp_color(self.row_tint, other.row_tint, t),
        }
    }

    fn from_fill(fill: Rgba, pal: &Palette) -> Self {
        let dark_ink = rgb(0x06_161B);
        let white = rgb(0xFFFFFF);
        let on_fill = if contrast(white, fill) > contrast(dark_ink, fill) {
            white
        } else {
            dark_ink
        };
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

/// `(lightness, chroma, hue in radians)` of an sRGB colour.
fn oklch_of([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (srgb_to_lin(r), srgb_to_lin(g), srgb_to_lin(b));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let ll = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (ll, (a * a + bb * bb).sqrt(), bb.atan2(a))
}

/// An OKLCH colour with the hue in degrees.
pub fn oklch(l: f32, c: f32, h_deg: f32) -> Rgba {
    from_oklch(l, c, h_deg.to_radians())
}

fn from_oklch(l: f32, c: f32, h: f32) -> Rgba {
    let (a, b) = (c * h.cos(), c * h.sin());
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
