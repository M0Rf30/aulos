//! The navigation sidebar: library, listen and playlist sections, Tagger/Converter/Settings in
//! the footer; collapsing to an icon rail when the window is narrow or the user collapses it.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba,
    SharedString, StatefulInteractiveElement, Styled, div,
};

use crate::app::AulosApp;
use crate::route::{LIBRARY, LISTEN, Route};
use crate::theme::{FONT_MONO, Palette, dp, radius, size};
use crate::widgets::{Icon, icon, tip};

/// Whether the sidebar is drawn as the icon rail.
pub fn is_rail(app: &AulosApp) -> bool {
    app.sidebar_collapsed || app.narrow()
}

/// The width the sidebar takes, in dp.
pub fn width(app: &AulosApp) -> f32 {
    if is_rail(app) {
        size::RAIL
    } else {
        size::SIDEBAR
    }
}

fn id(prefix: &str, name: &str) -> SharedString {
    format!("{prefix}-{name}").into()
}

pub fn render(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let rail = is_rail(app);
    let body = if rail {
        rail_body(app, &pal, cx)
    } else {
        wide_body(app, &pal, cx)
    };
    div()
        .w(dp(width(app)))
        .h_full()
        .flex_none()
        .bg(pal.bg_sidebar)
        .border_r_1()
        .border_color(pal.stroke)
        .child(body)
        .into_any_element()
}

// -- rows ------------------------------------------------------------------------------------

fn wide_row(
    app: &AulosApp,
    route: Route,
    height: f32,
    glyph: f32,
    muted: bool,
    key: Option<u8>,
    cx: &mut Context<AulosApp>,
) -> gpui::Stateful<gpui::Div> {
    let pal = app.pal;
    let selected = app.route.root() == route;
    let rest = if muted { pal.text_3 } else { pal.text_2 };
    let fg = if selected { pal.text } else { rest };
    let mut row = div()
        .id(id("nav", route.key()))
        .flex()
        .items_center()
        .gap(dp(10.0))
        .h(dp(height))
        .px(dp(10.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .text_size(dp(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .on_click({
            let route = route.clone();
            cx.listener(move |app, _, _, cx| app.navigate(route.clone(), cx))
        })
        .child(icon(route.icon(), glyph, selected, fg))
        .child(div().flex_1().min_w_0().truncate().child(route.label()));
    row = if selected {
        row.bg(pal.surface_sel)
    } else {
        row.hover(move |s| s.bg(pal.hover).text_color(pal.text_1))
    };
    row.when_some(key, |row, key| {
        row.child(
            div()
                .flex_none()
                .font_family(FONT_MONO)
                .text_size(dp(11.0))
                .text_color(pal.text_4)
                .child(key.to_string()),
        )
    })
}

fn rail_row(app: &AulosApp, route: Route, cx: &mut Context<AulosApp>) -> gpui::Stateful<gpui::Div> {
    let pal = app.pal;
    let selected = app.route.root() == route;
    let fg = if selected { pal.text } else { pal.text_2 };
    let row = div()
        .id(id("rail", route.key()))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(dp(40.0))
        .h(dp(36.0))
        .rounded(dp(8.0))
        .cursor_pointer()
        .tooltip(tip(route.label()))
        .on_click({
            let route = route.clone();
            cx.listener(move |app, _, _, cx| app.navigate(route.clone(), cx))
        })
        .child(icon(route.icon(), 18.0, selected, fg));
    if selected {
        row.bg(pal.surface_sel)
    } else {
        row.hover(move |s| s.bg(pal.hover))
    }
}

/// A one-pixel rule between sections.
fn rule(pal: &Palette) -> gpui::Div {
    div().flex_none().h(dp(1.0)).bg(pal.line())
}

/// Small status dots of the sources, on the Settings row (worst first, at most three).
fn status_dots(app: &AulosApp, pal: &Palette) -> Option<AnyElement> {
    let mut statuses = app.session.providers.statuses();
    statuses.sort_by_key(|s| s.error.is_none());
    statuses.truncate(3);
    if statuses.is_empty() {
        return None;
    }
    let tooltip = statuses
        .iter()
        .map(|s| match &s.error {
            Some(error) => format!("{}: {error}", s.name),
            None => s.name.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let dots = statuses.iter().rev().map(|s| {
        let color: Rgba = if s.error.is_some() {
            pal.danger
        } else if s.active {
            pal.ok
        } else {
            pal.text_5
        };
        super::sources::dot(color)
    });
    Some(
        div()
            .id("provider-dots")
            .flex()
            .flex_none()
            .items_center()
            .gap(dp(4.0))
            .tooltip(tip(tooltip))
            .children(dots)
            .into_any_element(),
    )
}

// -- expanded --------------------------------------------------------------------------------

fn section_label(text: String, pal: &Palette, top: f32) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(dp(top + 17.5))
        .pt(dp(top))
        .px(dp(10.0))
        .text_size(dp(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_3)
        .child(text)
}

fn wide_body(app: &AulosApp, pal: &Palette, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = *pal;
    let converter = app.session.config.config.experimental_converter;

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .h(dp(40.0))
        .px(dp(10.0))
        .gap(dp(8.0))
        .child(icon(Icon::VinylRecord, 20.0, true, app.accent.fill))
        .child(
            div()
                .flex_1()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("aulos"),
        )
        .child(
            div()
                .id("sidebar-collapse")
                .flex()
                .items_center()
                .justify_center()
                .size(dp(28.0))
                .rounded(dp(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(pal.hover))
                .tooltip(tip(aulos_core::fl!("sidebar-collapse")))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sidebar(cx)))
                .child(icon(Icon::SidebarSimple, 16.0, false, pal.text_3)),
        );

    let mut nav = div()
        .id("sidebar-nav")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(dp(1.0))
        .overflow_y_scroll()
        .child(section_label(
            aulos_core::fl!("sidebar-section-library"),
            &pal,
            10.0,
        ));
    for route in LIBRARY {
        let key = route.digit();
        nav = nav.child(wide_row(app, route, 32.0, 17.0, false, key, cx));
    }
    nav = nav.child(section_label(
        aulos_core::fl!("sidebar-section-listen"),
        &pal,
        16.0,
    ));
    for route in LISTEN {
        let key = route.digit();
        nav = nav.child(wide_row(app, route, 32.0, 17.0, false, key, cx));
    }
    nav = nav.child(
        section_label(aulos_core::fl!("sidebar-section-playlists"), &pal, 16.0).child(
            div()
                .id("sidebar-new-playlist")
                .flex()
                .items_center()
                .justify_center()
                .size(dp(20.0))
                .cursor_pointer()
                .tooltip(tip(aulos_core::fl!("sidebar-new-playlist")))
                .on_click(cx.listener(|app, _, window, cx| {
                    super::playlists::begin_create(app, window, cx);
                }))
                .child(icon(Icon::Plus, 14.0, false, pal.text_3)),
        ),
    );
    nav = nav.children(playlist_rows(app, &pal, cx));

    let tool = |route: Route, lab: bool, cx: &mut Context<AulosApp>| {
        let row = wide_row(app, route, 30.0, 15.0, true, None, cx);
        row.when(lab, |row| {
            row.child(
                div()
                    .flex_none()
                    .px(dp(4.0))
                    .h(dp(15.0))
                    .flex()
                    .items_center()
                    .rounded(dp(3.0))
                    .border_1()
                    .border_color(pal.stroke_strong)
                    .font_family(FONT_MONO)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(dp(9.5))
                    .text_color(pal.text_3)
                    .child(aulos_core::fl!("sidebar-lab-badge")),
            )
        })
    };
    let settings = wide_row(app, Route::Settings, 34.0, 16.0, false, None, cx)
        .when_some(status_dots(app, &pal), |row, dots| row.child(dots));
    let footer = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(dp(1.0))
        .child(tool(Route::Tagger, false, cx))
        .when(converter, |d| d.child(tool(Route::Converter, true, cx)))
        .child(div().h(dp(8.0)))
        .child(rule(&pal).mx(dp(4.0)))
        .child(div().h(dp(8.0)))
        .child(settings);

    div()
        .flex()
        .flex_col()
        .size_full()
        .px(dp(10.0))
        .py(dp(12.0))
        .gap(dp(4.0))
        .child(header)
        .child(nav)
        .child(footer)
        .into_any_element()
}

/// One row per playlist (smart playlists after the plain ones, with a sparkle).
fn playlist_rows(app: &AulosApp, pal: &Palette, cx: &mut Context<AulosApp>) -> Vec<AnyElement> {
    let pal = *pal;
    let on_page = app.route == Route::Playlists;
    let lists = &app.session.playlists;
    let plain = lists
        .playlists
        .iter()
        .map(|p| (false, p.id.clone(), p.name.clone()));
    let smart = lists
        .smart_playlists
        .iter()
        .map(|p| (true, p.id.to_string(), p.name.clone()));
    plain
        .chain(smart)
        .map(|(is_smart, playlist, name)| {
            let selected = on_page && super::playlists::is_open(app, is_smart, &playlist);
            let fg = if selected { pal.text } else { pal.text_2 };
            let row = div()
                .id(id("playlist", &format!("{is_smart}-{playlist}")))
                .flex()
                .items_center()
                .gap(dp(10.0))
                .h(dp(30.0))
                .px(dp(10.0))
                .rounded(dp(radius::SM))
                .cursor_pointer()
                .text_size(dp(13.0))
                .text_color(fg)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.navigate(Route::Playlists, cx);
                    super::playlists::open(app, is_smart, &playlist, cx);
                }))
                .child(icon(
                    if is_smart {
                        Icon::Sparkle
                    } else {
                        Icon::Playlist
                    },
                    15.0,
                    is_smart,
                    fg,
                ))
                .child(div().flex_1().min_w_0().truncate().child(name));
            if selected {
                row.bg(pal.surface_sel)
            } else {
                row.hover(move |s| s.bg(pal.hover).text_color(pal.text))
            }
            .into_any_element()
        })
        .collect()
}

// -- rail ------------------------------------------------------------------------------------

fn rail_body(app: &AulosApp, pal: &Palette, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = *pal;
    let logo = div()
        .id("rail-logo")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(40.0))
        .when(!app.narrow(), |d| {
            d.cursor_pointer()
                .tooltip(tip(aulos_core::fl!("sidebar-expand")))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sidebar(cx)))
        })
        .child(icon(Icon::VinylRecord, 20.0, true, app.accent.fill));

    let mut nav = div()
        .id("rail-nav")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .gap(dp(2.0))
        .overflow_y_scroll();
    for route in LIBRARY {
        nav = nav.child(rail_row(app, route, cx));
    }
    nav = nav.child(rule(&pal).w(dp(24.0)).my(dp(8.0)));
    for route in LISTEN {
        nav = nav.child(rail_row(app, route, cx));
    }

    let ok = app.session.providers.active_index.is_some();
    let settings = rail_row(app, Route::Settings, cx).relative().child(
        super::sources::dot(if ok { pal.ok } else { pal.warn })
            .absolute()
            .top(dp(7.0))
            .right(dp(8.0))
            .border_2()
            .border_color(pal.bg_sidebar),
    );
    div()
        .flex()
        .flex_col()
        .size_full()
        .items_center()
        .py(dp(12.0))
        .gap(dp(6.0))
        .child(logo)
        .child(nav)
        .child(settings)
        .into_any_element()
}
