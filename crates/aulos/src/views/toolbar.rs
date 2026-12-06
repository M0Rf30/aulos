//! The 56 dp toolbar: history, the source switcher, search, and the view controls of the library
//! pages (view mode and sort).

use aulos_core::config::ViewMode;
use aulos_core::library::album_sort::AlbumSort;
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use crate::app::AulosApp;
use crate::route::Route;
use crate::theme::{dp, size};
use crate::widgets::{Dropdown, Icon, IconButton, Seg, Segmented, search_field};

/// What the toolbar shows for the current route.
fn browse_root(app: &AulosApp) -> Option<Route> {
    let root = app.route.root();
    if app.route.is_detail() {
        return None;
    }
    let populated = match root {
        Route::Albums => !app.session.library.albums.is_empty(),
        Route::Artists => !app.session.library.artists.is_empty(),
        Route::Genres => !app.session.library.genres.is_empty(),
        _ => return None,
    };
    populated.then_some(root)
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let compact = app.compact();
    let pal = app.pal;
    let button = if compact { size::TOUCH - 8.0 } else { 28.0 };
    let can_back = app.can_go_back();
    let can_forward = app.can_go_forward();
    let browse = browse_root(app);

    // Phones keep only Back (and only when there is somewhere to go).
    let back = (!compact || can_back).then(|| {
        IconButton::new("toolbar-back", Icon::CaretLeft, pal.text_1, pal.hover)
            .size(button, 15.0)
            .disabled(!can_back)
            .tip(aulos_core::fl!("toolbar-back"))
            .on_click(cx.listener(|app, _, _, cx| app.go_back(cx)))
    });
    let forward = (!compact).then(|| {
        IconButton::new("toolbar-forward", Icon::CaretRight, pal.text_1, pal.hover)
            .size(button, 15.0)
            .disabled(!can_forward)
            .tip(aulos_core::fl!("toolbar-forward"))
            .on_click(cx.listener(|app, _, _, cx| app.go_forward(cx)))
    });

    // With several sources, the hint names the one that is searched.
    let providers = &app.session.providers;
    let source = providers
        .active_index
        .filter(|_| providers.provider_list.len() > 1)
        .and_then(|i| providers.provider_list.get(i));
    let hint = match source {
        Some((_, name)) => aulos_core::fl!("toolbar-search-source", source = name.clone()),
        None if app.narrow() => aulos_core::fl!("toolbar-search-short"),
        None => aulos_core::fl!("toolbar-search-long"),
    };
    let entity = cx.entity();
    let search = search_field(&app.search, hint).on_cancel(move |window, cx| {
        entity.update(cx, |app, cx| app.clear_search(window, cx));
    });
    // min(320, 42% of the room) on desktop; on phones what the controls leave.
    let inner = app.width - sidebar_width(app) - 16.0 - app.page_pad();
    let search_box = div().flex_none().w(dp(if compact {
        (inner - 2.0 * button - 80.0).max(80.0)
    } else {
        320.0_f32.min(inner * 0.42)
    }));

    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(10.0))
        .h(dp(size::TOOLBAR))
        .pl(dp(16.0))
        .pr(dp(app.page_pad()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(dp(2.0))
                .children(back)
                .children(forward),
        )
        .children(super::sources::chip(app, cx))
        .child(search_box.child(search));

    if let Some(root) = browse {
        row = row
            .child(div().flex_1())
            .child(view_controls(app, &root, cx));
    }
    row.into_any_element()
}

fn sidebar_width(app: &AulosApp) -> f32 {
    if app.compact() {
        0.0
    } else {
        super::sidebar::width(app)
    }
}

/// The sort dropdown and the grid/list switch of Albums, Artists and Genres.
fn view_controls(app: &AulosApp, root: &Route, cx: &mut Context<AulosApp>) -> AnyElement {
    let cfg = &app.session.config.config;
    let (mode, current) = match root {
        Route::Albums => (cfg.albums_view_mode, cfg.albums_sort),
        Route::Artists => (cfg.artists_view_mode, cfg.artists_sort),
        _ => (cfg.genres_view_mode, cfg.genres_sort),
    };
    // Artists and genres have no separate "artist" key: Title is it.
    let sorts: Vec<AlbumSort> = AlbumSort::ALL
        .into_iter()
        .filter(|s| *s != AlbumSort::Artist || matches!(root, Route::Albums))
        .collect();
    let selected = sorts.iter().position(|s| *s == current).unwrap_or(0);
    let labels: Vec<String> = sorts
        .iter()
        .map(|s| {
            if app.narrow() {
                s.short_label()
            } else {
                s.label()
            }
        })
        .collect();
    let route = root.clone();
    let sort_menu = Dropdown::new(
        "toolbar-sort",
        labels,
        selected,
        cx.entity(),
        move |app, index, _, cx| {
            let Some(sort) = sorts.get(index).copied() else {
                return;
            };
            match route {
                Route::Albums => app.session.set_albums_sort(sort),
                Route::Artists => app.session.set_artists_sort(sort),
                _ => app.session.set_genres_sort(sort),
            }
            cx.notify();
        },
    );
    let route = root.clone();
    let view = Segmented::new(
        "toolbar-view-mode",
        [Seg::Icon(Icon::SquaresFour), Seg::Icon(Icon::List)],
        usize::from(mode == ViewMode::List),
    )
    .height(if app.compact() { 32.0 } else { 26.0 })
    .on_change({
        let entity = cx.entity();
        move |index, _, cx| {
            let mode = if index == 1 {
                ViewMode::List
            } else {
                ViewMode::Grid
            };
            let route = route.clone();
            entity.update(cx, |app, cx| {
                let cfg = &mut app.session.config.config;
                match route {
                    Route::Albums => cfg.albums_view_mode = mode,
                    Route::Artists => cfg.artists_view_mode = mode,
                    _ => cfg.genres_view_mode = mode,
                }
                app.session.config.save();
                cx.notify();
            });
        }
    });
    div()
        .flex()
        .items_center()
        .gap(dp(6.0))
        .child(sort_menu)
        .child(view)
        .into_any_element()
}
