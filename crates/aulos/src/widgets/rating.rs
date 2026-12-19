//! A star that opens into a 1-5 rating: hovering it lays five stars over what follows, leaving
//! folds it back. For places a full star column has no room (now bar, expanded view).

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Rgba, Role,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::a11y::ControlExt;
use super::icon::{Icon, icon};
use crate::theme::{ThemeExt, dp, radius};

type OnRate = Box<dyn Fn(u8, &mut Window, &mut App) + 'static>;

#[derive(Default)]
struct Hover {
    cell: bool,
    row: bool,
    /// The star under the pointer, 1-based.
    star: u8,
}

/// The folded star for `current` (0 = unrated); `on_rate` gets the new rating (clicking the
/// current one clears it to 0).
#[derive(IntoElement)]
pub struct RatingStars {
    id: ElementId,
    current: u8,
    size: f32,
    on: Rgba,
    off: Rgba,
    hover: Rgba,
    backdrop: Rgba,
    on_rate: Option<OnRate>,
}

impl RatingStars {
    pub fn new(id: impl Into<ElementId>, current: u8, cx: &App) -> Self {
        let p = cx.pal();
        let a = cx.accent();
        Self {
            id: id.into(),
            current,
            size: 24.0,
            on: a.text,
            off: p.text_4,
            hover: a.text,
            backdrop: p.surface_3,
            on_rate: None,
        }
    }

    /// Side of one star cell, in dp.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Colours of a rated star, an unrated one, and the hovered preview.
    pub fn colors(mut self, on: Rgba, off: Rgba, hover: Rgba) -> Self {
        self.on = on;
        self.off = off;
        self.hover = hover;
        self
    }

    pub fn backdrop(mut self, color: Rgba) -> Self {
        self.backdrop = color;
        self
    }

    pub fn on_rate(mut self, handler: impl Fn(u8, &mut Window, &mut App) + 'static) -> Self {
        self.on_rate = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for RatingStars {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state((self.id.clone(), "hover"), cx, |_, _| Hover::default());
        let (open, hovered) = {
            let s = state.read(cx);
            (s.cell || s.row, s.star)
        };
        let step = self.size;
        let current = self.current;
        let cell_state = state.clone();
        let pal = cx.pal();
        let on_rate = std::rc::Rc::new(self.on_rate);
        let cycle = on_rate.clone();
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .size(dp(step))
            .flex()
            .items_center()
            .justify_center()
            .control(&pal, Role::Button)
            .aria_label({
                let stars = i64::from(current);
                aulos_core::fl!("rating-current", stars = stars)
            })
            // The keyboard's way in: activating the folded star raises the rating by one, and
            // past five clears it. A pointer rates through the opened row instead.
            .on_click(move |_, window, cx| {
                if let Some(rate) = cycle.as_ref() {
                    rate(if current >= 5 { 0 } else { current + 1 }, window, cx);
                }
            })
            .on_hover(move |h, _, cx| {
                cell_state.update(cx, |s, cx| {
                    s.cell = *h;
                    cx.notify();
                });
            })
            .child(icon(
                Icon::Star,
                17.0,
                current > 0,
                if current > 0 { self.on } else { self.off },
            ));
        if open {
            let row_state = state.clone();
            let mut row = div()
                .id((self.id.clone(), "row"))
                .absolute()
                .top(dp(-2.0))
                .left(dp(-4.0))
                .flex()
                .flex_row()
                .p(dp(2.0))
                .px(dp(4.0))
                .rounded(dp(radius::SM))
                .bg(self.backdrop)
                .occlude()
                .on_hover(move |h, _, cx| {
                    row_state.update(cx, |s, cx| {
                        s.row = *h;
                        if !*h {
                            s.star = 0;
                        }
                        cx.notify();
                    });
                });
            for i in 0..5u8 {
                let lit = i < if hovered > 0 { hovered } else { current };
                let color = match (lit, hovered > 0) {
                    (true, true) => self.hover,
                    (true, false) => self.on,
                    (false, _) => self.off,
                };
                let star_state = state.clone();
                let on_rate = on_rate.clone();
                row = row.child(
                    div()
                        .id((self.id.clone(), i.to_string()))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(dp(step))
                        .cursor_pointer()
                        .on_hover(move |h, _, cx| {
                            if *h {
                                star_state.update(cx, |s, cx| {
                                    s.star = i + 1;
                                    cx.notify();
                                });
                            }
                        })
                        .on_click(move |_, window, cx| {
                            if let Some(rate) = on_rate.as_ref() {
                                rate(if current == i + 1 { 0 } else { i + 1 }, window, cx);
                            }
                        })
                        .child(icon(Icon::Star, 17.0, lit, color)),
                );
            }
            root = root.child(row);
        } else {
            root = root.tooltip(super::tooltip::tip(aulos_core::fl!("rate-track")));
        }
        root
    }
}
