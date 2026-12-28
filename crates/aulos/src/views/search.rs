//! The phone layout's Search destination: a pill field and All / Artists / Albums / Songs chips
//! over grouped results. The query is the same one the toolbar field drives on desktop.

use std::sync::Arc;

use aulos_core::library::Album;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::route::Route;
use crate::theme::{dp, radius};
use crate::widgets::{
    Chip, Columns, ControlExt, EmptyState, Icon, RowClick, TextField, cover, current_key,
    phone_more, row_height, track_row,
};

/// Rows per group on the "All" tab; a single group shows up to [`LIMIT`].
const PREVIEW: (usize, usize, usize) = (5, 5, 15);
const LIMIT: usize = 100;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Artists,
    Albums,
    Songs,
}

#[derive(Default)]
pub struct State {
    scope: Scope,
    /// Focus the field on the next frame (set when the page opens).
    focus: bool,
    scroll: gpui::ScrollHandle,
}

pub fn enter(app: &mut AulosApp, _cx: &mut Context<AulosApp>) {
    app.views.search.focus = true;
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    if std::mem::take(&mut app.views.search.focus) {
        app.search.focus(window, cx);
    }
    let pad = app.page_pad();
    let scope = app.views.search.scope;
    let query = app.session.library.search_query().trim().to_owned();

    let entity = cx.entity();
    let field = TextField::new(&app.search)
        .placeholder(aulos_core::fl!("toolbar-search-long"))
        .leading(Icon::MagnifyingGlass)
        .height(48.0)
        .on_cancel(move |window, cx| {
            entity.update(cx, |app, cx| app.clear_search(window, cx));
        });

    let mut chips = div()
        .id("search-scopes")
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0))
        .w_full()
        .overflow_x_scroll()
        .px(dp(pad));
    for (i, (label, value)) in [
        (aulos_core::fl!("albums-filter-all"), Scope::All),
        (aulos_core::fl!("artists"), Scope::Artists),
        (aulos_core::fl!("albums"), Scope::Albums),
        (aulos_core::fl!("songs"), Scope::Songs),
    ]
    .into_iter()
    .enumerate()
    {
        chips = chips.child(
            Chip::new(("search-scope", i), label, scope == value).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.views.search.scope = value;
                    cx.notify();
                },
            )),
        );
    }

    let body = if query.is_empty() {
        EmptyState::new(
            Icon::MagnifyingGlass,
            aulos_core::fl!("search-empty-title"),
            aulos_core::fl!("search-empty-body"),
        )
        .into_any_element()
    } else {
        results(app, scope, &query, cx)
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(div().flex_none().px(dp(pad)).pb(dp(4.0)).child(field))
        .child(chips)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn heading(app: &AulosApp, text: String) -> AnyElement {
    div()
        .flex_none()
        .px(dp(4.0))
        .pt(dp(16.0))
        .pb(dp(4.0))
        .text_size(dp(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(app.pal.text_2)
        .child(text)
        .into_any_element()
}

fn results(
    app: &mut AulosApp,
    scope: Scope,
    query: &str,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pad = app.page_pad();
    let single = scope != Scope::All;
    let limit = |preview: usize| if single { LIMIT } else { preview };
    let lib = &app.session.library;
    // How many a single group matches, to say when the list is cut short.
    let total = match scope {
        Scope::All => 0,
        Scope::Artists => lib.visible_artists().len(),
        Scope::Albums => lib.visible_albums().len(),
        Scope::Songs => lib.visible_tracks().len(),
    };
    let artists: Vec<_> = if matches!(scope, Scope::All | Scope::Artists) {
        lib.visible_artists()
            .iter()
            .take(limit(PREVIEW.0))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let albums: Vec<Arc<Album>> = if matches!(scope, Scope::All | Scope::Albums) {
        lib.visible_albums()
            .iter()
            .take(limit(PREVIEW.1))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let songs: Vec<(usize, Arc<aulos_core::library::Track>)> =
        if matches!(scope, Scope::All | Scope::Songs) {
            lib.visible_tracks()
                .iter()
                .enumerate()
                .take(limit(PREVIEW.2))
                .map(|(i, t)| (i, t.clone()))
                .collect()
        } else {
            Vec::new()
        };
    if artists.is_empty() && albums.is_empty() && songs.is_empty() {
        return EmptyState::new(
            Icon::MagnifyingGlass,
            aulos_core::fl!("search-no-results-title"),
            aulos_core::fl!("search-no-results-body", query = query),
        )
        .into_any_element();
    }

    let mut column = div().flex().flex_col().px(dp(pad)).pb(dp(16.0));
    if !artists.is_empty() {
        if !single {
            column = column.child(heading(app, aulos_core::fl!("artists")));
        }
        for (i, artist) in artists.iter().enumerate() {
            column = column.child(super::artists::artist_row_phone(app, cx, i, artist));
        }
    }
    if !albums.is_empty() {
        if !single {
            column = column.child(heading(app, aulos_core::fl!("albums")));
        }
        for (i, album) in albums.iter().enumerate() {
            column = column.child(album_row(app, cx, i, album));
        }
    }
    if !songs.is_empty() {
        if !single {
            column = column.child(heading(app, aulos_core::fl!("songs")));
        }
        let current = current_key(app);
        let cols = Columns::songs(app.class);
        let height = row_height(true);
        for (i, track) in songs {
            let is_current = current.as_deref().is_some_and(|k| track.has_key(k));
            column = column.child(track_row(
                app,
                cx,
                ("search-song", i),
                &track,
                (i + 1).to_string(),
                cols,
                height,
                is_current,
                false,
                None,
                RowClick::new(move |app, _, _, cx| super::songs::play_at(app, i, cx)),
            ));
        }
    }
    if total > LIMIT {
        column = column.child(heading(
            app,
            aulos_core::fl!("search-showing", shown = LIMIT, total = total),
        ));
    }
    div()
        .id("search-results")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&app.views.search.scroll)
        .child(column)
        .into_any_element()
}

fn album_row(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    album: &Arc<Album>,
) -> AnyElement {
    let pal = app.pal;
    let key = album.cover_key.clone();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let open = key.clone();
    let more = album.clone();
    div()
        .id(("search-album", i))
        .control(&pal, Role::Link)
        .aria_label(super::albums::card_label(album))
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .w_full()
        .h(dp(64.0))
        .pl(dp(10.0))
        .pr(dp(2.0))
        .gap(dp(14.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Album(open.clone()), cx);
        }))
        .child(cover(image, 44.0, radius::SM, &key, pal))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(2.0))
                .child(
                    div()
                        .truncate()
                        .text_size(dp(16.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(super::albums::album_title(&album.title())),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .text_color(pal.text_2)
                        .child(format!(
                            "{}{}",
                            album.artist,
                            super::albums::year_suffix(album.year)
                        )),
                ),
        )
        .child(phone_more(("search-album-more", i), pal, cx, move |app| {
            super::menus::album_menu(app, &more)
        }))
        .into_any_element()
}
