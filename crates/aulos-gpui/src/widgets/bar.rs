//! A non-interactive progress rail. (Interactive rails — seek, volume, settings sliders — are
//! [`super::Slider`] entities.)

use gpui::{Div, ParentElement, Rgba, Styled, div, relative};

use crate::theme::dp;

/// A `height` dp rail filled to `fraction` (`0..=1`).
pub fn progress_bar(fraction: f32, height: f32, fill: Rgba, track: Rgba) -> Div {
    div()
        .w_full()
        .h(dp(height))
        .rounded(dp(height / 2.0))
        .bg(track)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.0, 1.0)))
                .rounded(dp(height / 2.0))
                .bg(fill),
        )
}
