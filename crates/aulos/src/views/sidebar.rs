//! The navigation sidebar: library, listen and playlist sections, Tagger/Converter/Settings in
//! the footer; collapsing to an icon rail when the window is narrow or the user collapses it.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    Rgba, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, point, px,
};

use super::chrome::Tween;

use crate::app::AulosApp;
use crate::route::{LIBRARY, LISTEN, Route};
use crate::theme::{Palette, dp, font_mono, motion, radius, size};
use crate::widgets::{ControlExt, Icon, TrackDrag, icon, tip};

/// Whether the sidebar is drawn as the icon rail.
pub fn is_rail(app: &AulosApp) -> bool {
    app.sidebar_collapsed || app.narrow()
}

/// The collapse animation: `0.0` is the full sidebar, `1.0` the icon rail.
#[derive(Default)]
pub struct State {
    t: Option<Tween>,
}

/// Starts or advances the collapse animation for this frame; call once per frame before the
/// layout. Asks for another frame while it runs.
pub fn sync(app: &mut AulosApp, window: &mut Window) {
    let target = if is_rail(app) { 1.0 } else { 0.0 };
    let secs = if app.session.config.config.reduce_motion {
        0.0
    } else {
        motion::PANEL
    };
    let t = app
        .views
        .sidebar
        .t
        .get_or_insert_with(|| Tween::new(target, false));
    t.set(target, secs);
    if t.active() {
        window.request_animation_frame();
    }
}

fn progress(app: &AulosApp) -> f32 {
    app.views
        .sidebar
        .t
        .as_ref()
        .map_or(if is_rail(app) { 1.0 } else { 0.0 }, Tween::value)
}

/// The width the sidebar takes right now, in dp.
pub fn width(app: &AulosApp) -> f32 {
    // The phone layout has no sidebar: pages get the whole window.
    if app.compact() {
        return 0.0;
    }
    size::SIDEBAR + (size::RAIL - size::SIDEBAR) * progress(app)
}

/// The mark: two bars skewed by -14 degrees, bottom-aligned, 4x18 in the accent and 4x13 in
/// the ink colour.
fn logo(accent: Rgba, ink: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = f32::from(window.rem_size()) / 16.0;
            let skew = (-14.0_f32).to_radians().tan();
            // The 18 dp box is centred in the 20 dp element, the bars 11 dp wide together.
            let origin = bounds.origin
                + point(
                    (bounds.size.width - px(11.0 * scale)) / 2.0 + px(2.0 * scale),
                    (bounds.size.height - px(18.0 * scale)) / 2.0,
                );
            let bar = |window: &mut Window, x: f32, h: f32, color: Rgba| {
                let (w, base) = (4.0, 18.0);
                let top = base - h;
                let dx = |y: f32| skew * (y - 9.0);
                let at = |x: f32, y: f32| origin + point(px(x * scale), px(y * scale));
                let mut path = PathBuilder::fill();
                path.move_to(at(x + dx(top), top));
                path.line_to(at(x + w + dx(top), top));
                path.line_to(at(x + w + dx(base), base));
                path.line_to(at(x + dx(base), base));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            bar(window, 0.0, 18.0, accent);
            bar(window, 7.0, 13.0, ink);
        },
    )
    .size(dp(20.0))
}

fn id(prefix: &str, name: &str) -> SharedString {
    format!("{prefix}-{name}").into()
}

pub fn render(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let rail = progress(app) > 0.5;
    let body = if rail {
        rail_body(app, &pal, cx)
    } else {
        wide_body(app, &pal, cx)
    };
    div()
        .w(dp(width(app)))
        .h_full()
        .flex_none()
        .overflow_hidden()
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
        .control(&pal, gpui::Role::Link)
        .aria_label(route.label())
        .aria_selected(selected)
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
        row.hover_style(move |s| s.bg(pal.hover).text_color(pal.text_1))
    };
    row.when_some(key, |row, key| {
        row.child(
            div()
                .flex_none()
                .font_family(font_mono())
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
        .control(&pal, gpui::Role::Link)
        .aria_label(route.label())
        .aria_selected(selected)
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
        row.hover_style(move |s| s.bg(pal.hover))
    }
}

/// A one-pixel rule between sections.
fn rule(pal: &Palette) -> gpui::Div {
    div().flex_none().h(dp(1.0)).bg(pal.line)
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
        .child(logo(app.accent.fill, pal.text))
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
                .control(&pal, gpui::Role::Button)
                .aria_label(aulos_core::fl!("sidebar-collapse"))
                .flex()
                .items_center()
                .justify_center()
                .size(dp(28.0))
                .rounded(dp(radius::SM))
                .cursor_pointer()
                .hover_style(move |s| s.bg(pal.hover))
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
                .control(&pal, gpui::Role::Button)
                .aria_label(aulos_core::fl!("sidebar-new-playlist"))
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
                    .font_family(font_mono())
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
        .when(crate::host::TAG_EDITOR, |d| {
            d.child(tool(Route::Tagger, false, cx))
        })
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
            let open = playlist.clone();
            let fg = if selected { pal.text } else { pal.text_2 };
            let row = div()
                .id(id("playlist", &format!("{is_smart}-{playlist}")))
                .control(&pal, gpui::Role::Link)
                .aria_label(name.clone())
                .aria_selected(selected)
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
                    super::playlists::open(app, is_smart, &open, cx);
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
            // Tracks dragged out of a list land in a plain playlist.
            let row = if is_smart {
                row
            } else {
                row.on_drag_over::<TrackDrag>(move |s, _, _, _| s.bg(pal.surface_sel))
                    .on_drop(cx.listener(move |app, drag: &TrackDrag, _, cx| {
                        super::menus::drop_on_playlist(app, &playlist, drag, cx);
                    }))
            };
            if selected {
                row.bg(pal.surface_sel)
            } else {
                row.hover_style(move |s| s.bg(pal.hover).text_color(pal.text))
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
            d.control(&pal, gpui::Role::Button)
                .aria_label(aulos_core::fl!("sidebar-expand"))
                .cursor_pointer()
                .tooltip(tip(aulos_core::fl!("sidebar-expand")))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sidebar(cx)))
        })
        .child(logo(app.accent.fill, pal.text));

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

    let converter = app.session.config.config.experimental_converter;
    if crate::host::TAG_EDITOR || converter {
        nav = nav.child(rule(&pal).w(dp(24.0)).my(dp(8.0)));
    }
    if crate::host::TAG_EDITOR {
        nav = nav.child(rail_row(app, Route::Tagger, cx));
    }
    if converter {
        nav = nav.child(rail_row(app, Route::Converter, cx));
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
