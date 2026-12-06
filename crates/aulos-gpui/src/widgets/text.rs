//! Text helpers. gpui truncates with `.truncate()` (single line, `…`); these name the type
//! styles the pages share so sizes and weights stay in one place.

use gpui::{Div, FontWeight, ParentElement, Rgba, Styled, div};

use crate::theme::{FONT_MONO, dp};

/// One line of `text`, cut with `…` when it does not fit (the parent must bound the width,
/// e.g. `.min_w_0()` inside a flex row).
pub fn ellipsis(text: impl Into<String>, size: f32, color: Rgba) -> Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(dp(size))
        .text_color(color)
        .child(text.into())
}

/// A page title (26 dp bold).
pub fn page_title(text: impl Into<String>, color: Rgba) -> Div {
    div()
        .truncate()
        .text_size(dp(26.0))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(text.into())
}

/// A section heading (18 dp semibold).
pub fn heading(text: impl Into<String>, color: Rgba) -> Div {
    div()
        .truncate()
        .text_size(dp(18.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(text.into())
}

/// A small upper-case label over a group (`LIBRARY`, `LISTEN`): 10.5 dp semibold, spaced.
pub fn caps_label(text: impl Into<String>, color: Rgba) -> Div {
    div()
        .truncate()
        .text_size(dp(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(text.into().to_uppercase())
}

/// Monospace figures (durations, counts): 11 dp.
pub fn mono(text: impl Into<String>, color: Rgba) -> Div {
    div()
        .font_family(FONT_MONO)
        .text_size(dp(11.0))
        .text_color(color)
        .child(text.into())
}
