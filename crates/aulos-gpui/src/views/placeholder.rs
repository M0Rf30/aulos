//! The stand-in for pages that are not ported to this shell yet.

use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};

use crate::app::{AulosApp, Route};
use crate::widgets::icon;

pub fn render(app: &AulosApp, route: Route) -> AnyElement {
    let pal = app.pal;
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .child(icon(route.icon(), 40.0, false, pal.text_4))
        .child(
            div()
                .text_size(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(route.label()),
        )
        .child(
            div()
                .text_size(px(13.5))
                .text_color(pal.text_3)
                .child("Not ported to the gpui shell yet."),
        )
        .into_any_element()
}
