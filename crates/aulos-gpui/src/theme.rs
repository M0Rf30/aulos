//! Colours, spacing and fonts, ported from the egui app's `theme.rs` so both UIs look alike.

use gpui::{ColorExt, Rgba, rgb};

/// Spacing scale (logical px).
pub mod sp {
    pub const S3: f32 = 6.0;
    pub const S4: f32 = 8.0;
    pub const S6: f32 = 12.0;
    pub const S7: f32 = 16.0;
    pub const S9: f32 = 24.0;
    pub const S10: f32 = 32.0;
}

/// Corner radii.
pub mod radius {
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
}

/// Layout sizes.
pub mod size {
    pub const SIDEBAR: f32 = 245.0;
    pub const RAIL: f32 = 65.0;
    /// Below this window width the sidebar collapses to an icon rail.
    pub const COLLAPSE_BELOW: f32 = 1040.0;
    pub const NOW_BAR: f32 = 76.0;
}

/// Font families (registered in `fonts.rs`).
pub const FONT: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

/// Neutral colours of one theme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg: Rgba,
    pub bg_sidebar: Rgba,
    pub bg_bar: Rgba,
    /// Selected nav item / row.
    pub surface_sel: Rgba,
    /// Neutral buttons.
    pub surface_hi: Rgba,
    /// Hovered row.
    pub hover: Rgba,
    /// Selected row in lists.
    pub row_sel: Rgba,
    pub stroke: Rgba,
    /// Progress/slider rail.
    pub track: Rgba,
    pub text: Rgba,
    pub text_2: Rgba,
    pub text_3: Rgba,
    pub text_4: Rgba,
    /// Disabled glyphs.
    pub text_5: Rgba,
    /// Fixed brand accent for empty states and scan progress.
    pub reed: Rgba,
    pub danger: Rgba,
}

impl Palette {
    pub fn new(dark: bool) -> Self {
        let pick = |d: u32, l: u32| rgb(if dark { d } else { l });
        Self {
            dark,
            bg: pick(0x141312, 0xF7F5F1),
            bg_sidebar: pick(0x0F0E0D, 0xEFECE6),
            bg_bar: pick(0x100F0E, 0xFBFAF7),
            surface_sel: pick(0x262421, 0xE6E2DB),
            surface_hi: pick(0x2A2826, 0xE9E5DE),
            hover: pick(0x1E1C1A, 0xEFECE6),
            row_sel: pick(0x2A2724, 0xE6E2DB),
            stroke: pick(0x2A2826, 0xE2DED7),
            track: pick(0x2E2B28, 0xDDD8D0),
            text: pick(0xEDEAE4, 0x1A1917),
            text_2: pick(0xA8A39A, 0x5E5A53),
            text_3: pick(0x888378, 0x77726A),
            text_4: pick(0x6A665F, 0x8F8A81),
            text_5: pick(0x4A4642, 0xBDB8AF),
            reed: pick(0xE07A5F, 0xB4543C),
            danger: pick(0xE5675A, 0xB83A2E),
        }
    }
}

/// Cover-derived accent after normalisation.
#[derive(Clone, Copy, Debug)]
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

fn channels(c: Rgba) -> [f32; 3] {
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
