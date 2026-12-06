//! The navigation sidebar: the library and listen sections, collapsing to an icon rail.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::app::{AulosApp, Route};
use crate::theme::{radius, size, sp};
use crate::widgets::icon;

pub fn render(app: &AulosApp, rail: bool, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let width = if rail { size::RAIL } else { size::SIDEBAR };
    let section = |label: String| {
        div()
            .px(px(sp::S6))
            .pt(px(sp::S7))
            .pb(px(sp::S3))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text_4)
            .child(label)
    };
    let mut nav = div()
        .flex()
        .flex_col()
        .size_full()
        .p(px(sp::S4))
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(sp::S4))
                .px(px(sp::S6))
                .h(px(48.0))
                .child(icon(
                    crate::widgets::Icon::VinylRecord,
                    22.0,
                    true,
                    app.accent.fill,
                ))
                .when(!rail, |d| {
                    d.child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::BOLD)
                            .child("Aulos"),
                    )
                }),
        );
    let item = |route: Route, cx: &mut Context<AulosApp>| {
        let selected = app.route == route;
        let mut row = div()
            .id(("nav", route as usize))
            .flex()
            .items_center()
            .gap(px(sp::S6))
            .h(px(36.0))
            .px(px(sp::S6))
            .rounded(px(radius::MD))
            .cursor_pointer()
            .text_color(if selected { pal.text } else { pal.text_2 })
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .on_click(cx.listener(move |app, _, _, cx| app.navigate(route, cx)))
            .child(icon(
                route.icon(),
                18.0,
                selected,
                if selected {
                    app.accent.text
                } else {
                    pal.text_3
                },
            ));
        row = if selected {
            row.bg(pal.surface_sel)
        } else {
            row.hover(|s| s.bg(pal.hover))
        };
        if !rail {
            row = row.child(route.label());
        }
        row
    };
    if !rail {
        nav = nav.child(section(aulos_core::fl!("sidebar-section-library")));
    }
    for route in Route::LIBRARY {
        nav = nav.child(item(route, cx));
    }
    if !rail {
        nav = nav.child(section(aulos_core::fl!("sidebar-section-listen")));
    }
    for route in Route::LISTEN {
        nav = nav.child(item(route, cx));
    }
    div()
        .w(px(width))
        .h_full()
        .flex_none()
        .bg(pal.bg_sidebar)
        .border_r_1()
        .border_color(pal.stroke)
        .child(nav)
        .into_any_element()
}
