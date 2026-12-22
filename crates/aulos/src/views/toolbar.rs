//! The 56 dp toolbar: history, the source switcher, search, and the view controls of the library
//! pages (view mode and sort).

use aulos_core::config::ViewMode;
use aulos_core::library::album_sort::AlbumSort;
use aulos_core::library::state::SortField;
use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::route::{Route, Tab};
use crate::theme::{dp, size};
use crate::widgets::{AnchorProbe, Dropdown, Icon, IconButton, Seg, Segmented, search_field};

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

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    if app.compact() {
        return render_compact(app, window, cx);
    }
    let pal = app.pal;
    let button = 28.0;
    let can_back = app.can_go_back();
    let can_forward = app.can_go_forward();
    let browse = browse_root(app);

    let back = IconButton::new("toolbar-back", Icon::CaretLeft, pal.text_1, pal.hover)
        .size(button, 15.0)
        .disabled(!can_back)
        .tip(aulos_core::fl!("toolbar-back"))
        .on_click(cx.listener(|app, _, _, cx| app.go_back(cx)));
    let forward = IconButton::new("toolbar-forward", Icon::CaretRight, pal.text_1, pal.hover)
        .size(button, 15.0)
        .disabled(!can_forward)
        .tip(aulos_core::fl!("toolbar-forward"))
        .on_click(cx.listener(|app, _, _, cx| app.go_forward(cx)));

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
    // min(320, 42% of the room).
    let inner = app.width - super::sidebar::width(app) - 16.0 - app.page_pad();
    let search_box = div().flex_none().w(dp(320.0_f32.min(inner * 0.42)));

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
                .child(back)
                .child(forward),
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

// -- phone layout ---------------------------------------------------------------------------

/// Pages behind the overflow menu, in order.
fn overflow_routes(converter: bool) -> Vec<Route> {
    let mut routes = vec![Route::Radio, Route::Podcasts];
    if crate::host::FILE_TOOLS {
        routes.push(Route::Tagger);
        if converter {
            routes.push(Route::Converter);
        }
    }
    routes.push(Route::Settings);
    routes
}

/// The title the toolbar shows: the destination's name on the tab pages (the page itself then
/// leaves its own heading out), nothing on Home and on detail pages.
fn compact_title(app: &AulosApp) -> Option<String> {
    match app.route.tab()? {
        Tab::Library if !app.route.is_detail() => Some(aulos_core::fl!("sidebar-library")),
        Tab::Search => Some(Route::Search.label()),
        Tab::Playlists => Some(Route::Playlists.label()),
        _ => None,
    }
}

/// Title and icon buttons: back (detail pages and the overflow pages), sort, view mode and the
/// overflow menu. Nothing is clipped: the title takes what the buttons leave.
fn render_compact(
    app: &mut AulosApp,
    _window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let button = |id: &'static str, icon: Icon| {
        IconButton::new(id, icon, pal.text_1, pal.hover).size(size::TOUCH, 24.0)
    };
    let section_open = app.route == Route::Settings && app.views.settings.open;
    let show_back =
        section_open || (app.can_go_back() && (app.route.is_detail() || app.route.tab().is_none()));
    let back = show_back.then(|| {
        button("toolbar-back", Icon::CaretLeft)
            .tip(aulos_core::fl!("toolbar-back"))
            .on_click(cx.listener(|app, _, _, cx| app.go_back(cx)))
    });
    let title = compact_title(app);
    let browse = browse_root(app);
    let songs = app.route == Route::Songs && !app.session.library.tracks.is_empty();

    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(0.0))
        .h(dp(size::TOOLBAR))
        .pl(dp(if show_back { 4.0 } else { app.page_pad() }))
        .pr(dp(4.0))
        .children(back)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .children(title),
        )
        .children(super::sources::chip(app, cx));

    if browse.is_some() || songs {
        let probe = AnchorProbe::new();
        let sort = {
            let probe = probe.clone();
            button("toolbar-sort", Icon::SortAscending)
                .tip(aulos_core::fl!("toolbar-sort"))
                .on_click(cx.listener(move |app, _, window, cx| {
                    let menu = sort_menu(app);
                    app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
                }))
        };
        row = row.child(div().relative().child(probe.element()).child(sort));
    }
    if let Some(root) = browse {
        let cfg = &app.session.config.config;
        let list = match root {
            Route::Albums => cfg.albums_view_mode,
            Route::Artists => cfg.artists_view_mode,
            _ => cfg.genres_view_mode,
        } == ViewMode::List;
        row = row.child(
            button(
                "toolbar-view-mode",
                if list { Icon::SquaresFour } else { Icon::List },
            )
            .tip(if list {
                aulos_core::fl!("toolbar-view-grid")
            } else {
                aulos_core::fl!("toolbar-view-list")
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                let cfg = &mut app.session.config.config;
                let mode = if list { ViewMode::Grid } else { ViewMode::List };
                match root {
                    Route::Albums => cfg.albums_view_mode = mode,
                    Route::Artists => cfg.artists_view_mode = mode,
                    _ => cfg.genres_view_mode = mode,
                }
                app.session.config.save();
                cx.notify();
            })),
        );
    }
    let probe = AnchorProbe::new();
    let more = {
        let probe = probe.clone();
        button("toolbar-more", Icon::DotsThreeVertical)
            .tip(aulos_core::fl!("tabbar-more"))
            .on_click(cx.listener(move |app, _, window, cx| {
                let converter = app.session.config.config.experimental_converter;
                let current = app.route.root();
                let mut menu = Menu::new().width(220.0);
                for route in overflow_routes(converter) {
                    let selected = current == route;
                    let target = route.clone();
                    menu = menu.item(
                        MenuItem::new(Some(route.icon()), route.label())
                            .checked(selected)
                            .on_select(move |app, _, cx| app.navigate(target, cx)),
                    );
                }
                app.open_menu(menu, MenuAnchor::Below(probe.bounds()), window, cx);
            }))
    };
    row = row.child(div().relative().child(probe.element()).child(more));

    let chips = super::library::shows_chips(app).then(|| super::library::chips(app, cx));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .child(row)
        .children(chips)
        .into_any_element()
}

/// The sort menu of the current library page, the active order checked.
fn sort_menu(app: &AulosApp) -> Menu {
    let mut menu = Menu::new().width(220.0);
    if app.route == Route::Songs {
        let current = super::songs::sorted(app);
        for (field, label) in [
            (SortField::Title, aulos_core::fl!("sort-title")),
            (SortField::Artist, aulos_core::fl!("sort-artist")),
            (SortField::Album, aulos_core::fl!("sidebar-albums")),
            (SortField::Duration, aulos_core::fl!("sort-duration")),
        ] {
            menu = menu.item(
                MenuItem::new(None, label)
                    .checked(field == current)
                    .on_select(move |app, _, cx| super::songs::set_sort(app, field, cx)),
            );
        }
        return menu;
    }
    let root = app.route.root();
    let cfg = &app.session.config.config;
    let current = match root {
        Route::Albums => cfg.albums_sort,
        Route::Artists => cfg.artists_sort,
        _ => cfg.genres_sort,
    };
    for sort in AlbumSort::ALL
        .into_iter()
        .filter(|s| *s != AlbumSort::Artist || matches!(root, Route::Albums))
    {
        let route = root.clone();
        menu = menu.item(
            MenuItem::new(None, sort.label())
                .checked(sort == current)
                .on_select(move |app, _, cx| {
                    match route {
                        Route::Albums => app.session.set_albums_sort(sort),
                        Route::Artists => app.session.set_artists_sort(sort),
                        _ => app.session.set_genres_sort(sort),
                    }
                    cx.notify();
                }),
        );
    }
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_holds_every_page_the_tabs_do_not() {
        let routes = overflow_routes(false);
        assert_eq!(routes.first(), Some(&Route::Radio));
        assert_eq!(routes.last(), Some(&Route::Settings));
        assert!(routes.contains(&Route::Podcasts));
        assert!(!routes.contains(&Route::Converter));
        assert!(overflow_routes(true).contains(&Route::Converter));
        assert!(routes.iter().all(|r| r.tab().is_none()));
    }
}
