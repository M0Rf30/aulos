//! Keyboard focus and screen-reader semantics of the shared controls.
//!
//! [`ControlExt::control`] turns a clickable element into a control: it joins the Tab order,
//! shows a focus ring for keyboard focus, reports a role and a name to the accessibility tree,
//! and presses on Enter or Space (gpui turns those into a click on a focused element with an
//! `on_click`).
//!
//! The `Control` key context is what keeps that working: Space and Enter are bound app-wide
//! (play / pause, accept), but only where `!Control` (see `shortcuts::bind`), so a focused
//! button gets them as its own.

use gpui::{
    BoxShadow, MouseButton, Rgba, Role, SharedString, StatefulInteractiveElement, StyleRefinement,
    Styled, Window, point, px,
};

use crate::theme::Palette;

/// The focus ring: a 2 px band outside the control (shadows, so it takes no layout room), with
/// a halo in the background colour: one of the two stands out on any surface, the always-dark
/// player views of a light theme included.
pub fn focus_ring(pal: &Palette) -> impl FnOnce(StyleRefinement) -> StyleRefinement + use<> {
    let (ring, halo) = (pal.text, pal.bg);
    move |style| {
        let band = |color: Rgba, spread: f32| BoxShadow {
            color: color.into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(spread),
            inset: false,
        };
        style.shadow(vec![band(halo, 4.0), band(ring, 2.0)])
    }
}

pub trait ControlExt: StatefulInteractiveElement + Sized {
    /// Makes `self` a focusable control with the accessibility `role`; name it with
    /// `aria_label`.
    ///
    /// A click with the pointer does not move keyboard focus onto the control (as in a media
    /// player, Space keeps meaning play / pause after you click a button); Tab does.
    fn control(self, pal: &Palette, role: Role) -> Self {
        self.focusable()
            .tab_stop(true)
            .key_context("Control")
            .role(role)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .focus_visible_style(focus_ring(pal))
    }

    /// Makes `self` a text link named `name`: the pointer cursor, and an underline in `color`
    /// while it is hovered or has keyboard focus. The look of every artist and album name that
    /// opens its page. No focus ring: most links sit in a clipped row, which would cut it off.
    fn link(self, name: impl Into<SharedString>, color: Rgba) -> Self
    where
        Self: Styled,
    {
        self.focusable()
            .tab_stop(true)
            .key_context("Control")
            .role(Role::Link)
            .aria_label(name)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .hover_style(move |s| s.text_color(color).underline())
            .focus_visible_style(move |s| s.text_color(color).underline())
    }
}

impl<E: StatefulInteractiveElement + Sized> ControlExt for E {}

pub trait DescribeExt: StatefulInteractiveElement + Sized {
    /// Gives `self` the accessibility `role` and the name `name` makes, when a screen reader is
    /// listening: the (formatted) name of every row in a list is not worth building otherwise.
    fn describe(self, window: &Window, role: Role, name: impl FnOnce() -> String) -> Self {
        if window.is_a11y_active() {
            self.role(role).aria_label(name())
        } else {
            self
        }
    }
}

impl<E: StatefulInteractiveElement + Sized> DescribeExt for E {}

/// The spoken name of a track row: title, then what tells same-named tracks apart.
pub fn track_name(title: &str, artist: &str, duration: &str) -> String {
    [title, artist, duration]
        .iter()
        .filter(|part| !part.trim().is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::track_name;

    #[test]
    fn track_names_skip_missing_parts() {
        assert_eq!(track_name("Song", "Band", "3:45"), "Song, Band, 3:45");
        assert_eq!(track_name("Song", "", "3:45"), "Song, 3:45");
        assert_eq!(track_name(" ", "", ""), "");
    }
}
