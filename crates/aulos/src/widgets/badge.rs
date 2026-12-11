//! Small labels: tag badges (quality tiers, `LAB`, `NEW`), keycaps, count pills.

use gpui::{Div, FontWeight, IntoElement, ParentElement, Rgba, Styled, div};

use crate::theme::{Palette, Quality, dp, font_mono, radius};

/// A bordered mono tag (9.5 dp, semibold, spaced): quality tiers, `LAB`, `NEW`, `ON AIR`.
pub fn tag_badge(text: impl Into<String>, fg: Rgba, bg: Rgba, border: Rgba) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .h(dp(15.0))
        .px(dp(4.0))
        .rounded(dp(radius::XS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .font_family(font_mono())
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(dp(9.5))
        .line_height(dp(12.0))
        .child(text.into())
}

/// The quality tier badge (`LOSSY`, `CD`, `HI-RES`, `DSD`).
pub fn quality_badge(quality: Quality, pal: Palette) -> Div {
    let dark = pal.dark;
    tag_badge(
        quality.label(),
        quality.fg(dark),
        quality.bg(dark),
        quality.border(dark),
    )
}

/// A keyboard hint in a bordered box (`/`, `Esc`).
pub fn keycap(text: impl Into<String>, pal: Palette) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .h(dp(20.0))
        .min_w(dp(20.0))
        .px(dp(6.0))
        .rounded(dp(radius::XS))
        .border_1()
        .border_color(pal.input_bd)
        .text_color(pal.text_3)
        .font_family(font_mono())
        .text_size(dp(11.0))
        .child(text.into())
}
