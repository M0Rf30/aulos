//! The albums page (grid / list) and the album detail route.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use aulos_core::config::ViewMode;
use aulos_core::format::format_duration;
use aulos_core::library::Album;
use aulos_core::library::album_filter::{AlbumFilter, AlbumFilterCache};
use aulos_core::library::queue_source::QueueSource;
use aulos_core::library::release_kind::ReleaseKind;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, ElementId, FontWeight, InteractiveElement, IntoElement,
    ListAlignment, ListState, MouseButton, ParentElement, Role, Stateful,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, px, relative,
    uniform_list,
};

use super::zoom::zoomable;
use super::{PageKey, menus};
use crate::app::AulosApp;
use crate::overlay::{CustomDialog, Menu, MenuAnchor};
use crate::route::Route;
use crate::theme::{Palette, dp, font_mono, radius};
use crate::widgets::{
    AnchorProbe, Chip, Columns, ContextMenuExt, ControlExt, EmptyState, Icon, Pill, PillKind,
    TrackHeader, artist_line, brand_mark, cover, cover_scrim, current_key, icon, keycap,
    more_trigger, picked, play_disc, quality_badge, quality_of, row_click, scanning_banner,
    selection_bar, skeleton, title_count, track_row,
};

pub const MIN_CARD: f32 = 148.0;
pub const GRID_GAP_X: f32 = 20.0;
pub const GRID_GAP_Y: f32 = 24.0;
/// Space under a card's cover: gap, title line, artist line.
pub const CARD_TEXT_H: f32 = 9.0 + 18.0 + 17.0;
const LIST_ROW_H: f32 = 52.0;
const LIST_HEADER_H: f32 = 32.0;

pub struct State {
    filter: AlbumFilter,
    cache: AlbumFilterCache,
    /// Cached `(cover_key, index in library.albums)` of the open album.
    detail: Option<(String, usize)>,
    grid_scroll: UniformListScrollHandle,
    list_scroll: UniformListScrollHandle,
    /// The album detail's rows, virtualised (the hero is the first item).
    detail_list: ListState,
    /// The album `detail_list` is scrolled for.
    scrolled: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            filter: AlbumFilter::default(),
            cache: AlbumFilterCache::default(),
            detail: None,
            grid_scroll: UniformListScrollHandle::default(),
            list_scroll: UniformListScrollHandle::default(),
            detail_list: ListState::new(0, ListAlignment::Top, px(600.0)),
            scrolled: String::new(),
        }
    }
}

pub fn enter(app: &mut AulosApp, _cx: &mut Context<AulosApp>) {
    // Another album starts at its top; going back to the last one keeps its place.
    if let Route::Album(key) = &app.route
        && app.views.albums.scrolled != *key
    {
        app.views.albums.scrolled.clone_from(key);
        app.views.albums.detail_list = ListState::new(0, ListAlignment::Top, px(600.0));
    }
}

/// The name shown for an album; untagged files have none.
pub fn album_title(name: &str) -> String {
    if name.trim().is_empty() {
        aulos_core::fl!("unknown-album")
    } else {
        name.to_owned()
    }
}

pub fn year_suffix(year: u32) -> String {
    if year > 0 {
        format!(" · {year}")
    } else {
        String::new()
    }
}

pub fn columns_for(width: f32) -> usize {
    (((width + GRID_GAP_X) / (MIN_CARD + GRID_GAP_X)).floor() as usize).max(1)
}

pub fn card_width(width: f32, cols: usize, gap: f32) -> f32 {
    ((width - gap * (cols as f32 - 1.0)) / cols as f32).max(40.0)
}

/// The grid's `(columns, card width, gap)`: two columns on a phone (three from 600 dp), as many
/// as fit elsewhere.
pub fn grid_layout(app: &AulosApp, width: f32) -> (usize, f32, f32) {
    let (cols, gap) = if app.compact() {
        (if app.width >= 600.0 { 3 } else { 2 }, 12.0)
    } else {
        (columns_for(width), GRID_GAP_X)
    };
    (cols, card_width(width, cols, gap), gap)
}

/// Width of the page's content column in dp.
fn content_width(app: &AulosApp) -> f32 {
    (app.width - super::sidebar::width(app) - 2.0 * app.page_pad()).max(MIN_CARD)
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    match app.route.clone() {
        Route::Album(key) => detail(app, &key, cx),
        _ => list_page(app, window, cx),
    }
}

// ---------------------------------------------------------------------------
// Album cards
// ---------------------------------------------------------------------------

/// A grid card: cover with hover play / "…" and the playing marks, name and artist. A click
/// opens the album.
pub fn album_card(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    id: impl Into<ElementId>,
    album: &Arc<Album>,
    width: f32,
) -> Stateful<gpui::Div> {
    let pal = app.pal;
    let accent = app.accent;
    let key = album.cover_key.clone();
    let playing = app.now_playing_key().as_deref() == Some(key.as_str());
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let touch = app.compact();
    let mut art = cover(image, width, radius::MD, &key, pal);
    art = art.child(cover_scrim("card", radius::MD));
    if playing {
        art = art
            .child(
                div()
                    .absolute()
                    .size_full()
                    .rounded(dp(radius::MD))
                    .border_2()
                    .border_color(accent.fill),
            )
            .child(
                div()
                    .absolute()
                    .left(dp(8.0))
                    .bottom(dp(8.0))
                    .h(dp(24.0))
                    .px(dp(9.0))
                    .flex()
                    .items_center()
                    .gap(dp(5.0))
                    .rounded(dp(12.0))
                    .bg(gpui::rgba(0x0F0E0DCC))
                    .text_size(dp(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent.fill)
                    .child(icon(Icon::SpeakerHigh, 12.0, false, accent.fill))
                    .child(aulos_core::fl!("albums-playing-badge")),
            );
    }
    let play_key = key.clone();
    art = art.child(
        play_disc(
            "play",
            "card",
            40.0,
            touch,
            pal,
            cx.listener(move |app, _: &ClickEvent, _, cx| app.play_album(&play_key, 0, cx)),
        )
        .right(dp(10.0))
        .bottom(dp(10.0)),
    );
    let menu_album = album.clone();
    art = art.child(more_trigger("more", "card", 22.0, cx, move |app| {
        menus::album_menu(app, &menu_album)
    }));

    let quality = quality_of(album.quality);
    let title_color = if playing {
        accent.text
    } else if album.name.trim().is_empty() {
        pal.text_3
    } else {
        pal.text
    };
    let open_key = key.clone();
    let menu_album = album.clone();
    div()
        .id(id)
        .control(&pal, Role::Link)
        .aria_label(card_label(album))
        .group("card")
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            menus::album_menu(app, &menu_album)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Album(open_key.clone()), cx);
        }))
        .child(art)
        .child(
            div()
                .mt(dp(9.0))
                .h(dp(18.0))
                .truncate()
                .text_size(dp(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(title_color)
                .child(album_title(&album.title())),
        )
        .child(
            div()
                .h(dp(17.0))
                .flex()
                .items_center()
                .gap(dp(6.0))
                .child(
                    artist_line(app, cx, &album.artist, year_suffix(album.year))
                        .flex_1()
                        .text_size(dp(12.5))
                        .text_color(pal.text_2),
                )
                .children(quality.map(|q| quality_badge(q, pal))),
        )
}

/// What a screen reader says for an album card: "Album, Artist".
pub fn card_label(album: &Album) -> String {
    let name = album_title(&album.title());
    if album.artist.is_empty() {
        name
    } else {
        format!("{name}, {}", album.artist)
    }
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

fn list_page(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let library = &app.session.library;
    let total = library.albums.len();
    let scanning = library.scanning;
    let query = library.search_query().trim().to_owned();
    let searching = !query.is_empty();

    let title_only = |count: String| {
        div().flex_none().px(dp(pad)).pt(dp(4.0)).child(title_count(
            aulos_core::fl!("albums"),
            Some(count),
            pal,
            app.compact(),
        ))
    };

    if total == 0 {
        let body = if scanning {
            loading_state(app, cx)
        } else {
            library_empty_state(app, cx)
        };
        return div()
            .size_full()
            .flex()
            .flex_col()
            .child(title_only("0".into()))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(dp(pad))
                    .pt(dp(16.0))
                    .child(body),
            )
            .into_any_element();
    }

    let (visible, decades, genres) = {
        let lib = &app.session.library;
        app.views.albums.cache.get(
            lib.visible_epoch(),
            &app.views.albums.filter,
            lib.visible_albums(),
        )
    };
    let mut head = div()
        .flex()
        .flex_col()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(9.0))
        .children((!app.compact()).then(|| {
            title_count(
                aulos_core::fl!("albums"),
                Some(visible.len().to_string()),
                pal,
                false,
            )
        }))
        .child(div().h(dp(if app.compact() { 4.0 } else { 17.0 })))
        .child(filter_chips(app, &decades, &genres, cx));
    if searching {
        head = head.child(div().h(dp(10.0))).child(search_banner(
            app,
            visible.len(),
            total,
            &query,
            cx,
        ));
    }
    if scanning {
        head = head
            .child(div().h(dp(12.0)))
            .child(scanning_banner(app, &aulos_core::fl!("albums-scanning")));
    }

    let body: AnyElement = if visible.is_empty() {
        let (title, text, button) = if searching {
            (
                aulos_core::fl!("albums-no-match-search-title"),
                aulos_core::fl!("albums-no-match-search-body"),
                aulos_core::fl!("albums-no-match-search-clear"),
            )
        } else {
            (
                aulos_core::fl!("albums-no-match-filters-title"),
                aulos_core::fl!("albums-no-match-filters-body"),
                aulos_core::fl!("albums-no-match-filters-clear"),
            )
        };
        EmptyState::new(Icon::VinylRecord, title, text)
            .action(
                Pill::new("albums-no-match-clear", button, PillKind::Secondary).on_click(
                    cx.listener(move |app, _, window, cx| {
                        if searching {
                            app.clear_search(window, cx);
                        } else {
                            app.views.albums.filter = AlbumFilter::default();
                            cx.notify();
                        }
                    }),
                ),
            )
            .into_any_element()
    } else {
        match app.session.config.config.albums_view_mode {
            ViewMode::Grid => grid(app, visible, cx),
            ViewMode::List => list(app, visible, cx),
        }
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn filter_chips(
    app: &AulosApp,
    decades: &Arc<Vec<u32>>,
    genres: &Arc<Vec<String>>,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let filter = &app.views.albums.filter;
    let kinds: [(String, Option<ReleaseKind>); 6] = [
        (aulos_core::fl!("albums-filter-all"), None),
        (aulos_core::fl!("albums"), Some(ReleaseKind::Album)),
        (aulos_core::fl!("albums-filter-eps"), Some(ReleaseKind::Ep)),
        (
            aulos_core::fl!("albums-filter-singles"),
            Some(ReleaseKind::Single),
        ),
        (
            aulos_core::fl!("albums-filter-compilations"),
            Some(ReleaseKind::Compilation),
        ),
        (
            aulos_core::fl!("albums-filter-live"),
            Some(ReleaseKind::Live),
        ),
    ];
    let row = div()
        .id("album-filters")
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(6.0));
    // A phone keeps the chips on one swipeable line; wider windows wrap them.
    let mut row = if app.compact() {
        row.w_full().overflow_x_scroll()
    } else {
        row.flex_wrap()
    };
    for (i, (label, kind)) in kinds.into_iter().enumerate() {
        row = row.child(
            Chip::new(("kind", i), label, filter.kind == kind).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.views.albums.filter.set_kind(kind);
                    cx.notify();
                },
            )),
        );
    }
    let separator = || div().w(dp(1.0)).h(dp(18.0)).mx(dp(4.0)).bg(pal.stroke);
    if !decades.is_empty() {
        let current = filter.decade;
        let label = match current {
            Some(d) => format!("{d}s"),
            None => aulos_core::fl!("albums-filter-decade"),
        };
        let probe = AnchorProbe::new();
        let trigger = probe.clone();
        let decades = decades.clone();
        row = row.child(separator()).child(
            div().relative().child(probe.element()).child(
                Chip::new("decade", label, current.is_some())
                    .trailing(Icon::CaretDown)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let mut menu = Menu::new().width(140.0).item(
                            crate::overlay::MenuItem::new(
                                None,
                                aulos_core::fl!("albums-filter-any-decade"),
                            )
                            .checked(current.is_none())
                            .on_select(|app, _, cx| {
                                app.views.albums.filter.set_decade(None);
                                cx.notify();
                            }),
                        );
                        for &d in decades.iter().rev() {
                            menu = menu.item(
                                crate::overlay::MenuItem::new(None, format!("{d}s"))
                                    .checked(current == Some(d))
                                    .on_select(move |app, _, cx| {
                                        app.views.albums.filter.set_decade(Some(d));
                                        cx.notify();
                                    }),
                            );
                        }
                        app.open_menu(menu, MenuAnchor::Below(trigger.bounds()), window, cx);
                    })),
            ),
        );
    }
    if !genres.is_empty() {
        let current = filter.genre.clone();
        let label = current
            .clone()
            .unwrap_or_else(|| aulos_core::fl!("genre-label"));
        let genres = genres.clone();
        row = row.child(
            Chip::new("genre", label, current.is_some())
                .trailing(Icon::CaretDown)
                .on_click(cx.listener(move |app, _, window, cx| {
                    open_genre_picker(app, genres.clone(), window, cx);
                })),
        );
    }
    row = row.child(
        Chip::new(
            "favourites",
            aulos_core::fl!("albums-filter-favourites"),
            filter.favourites,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            let on = app.views.albums.filter.favourites;
            app.views.albums.filter.set_favourites(!on);
            cx.notify();
        })),
    );
    row.into_any_element()
}

/// The genre chip's list: a dialog, because a library can have far more genres than a menu fits.
fn open_genre_picker(
    app: &mut AulosApp,
    genres: Arc<Vec<String>>,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    let body: crate::overlay::DialogBody = Rc::new(move |app, _window, cx| {
        let pal = app.pal;
        let current = app.views.albums.filter.genre.clone();
        let option = |id: ElementId,
                      label: String,
                      on: bool,
                      value: Option<String>,
                      cx: &mut Context<AulosApp>| {
            div()
                .id(id)
                .control(&pal, Role::Button)
                .aria_label(label.clone())
                .aria_selected(on)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(dp(30.0))
                .px(dp(10.0))
                .rounded(dp(radius::SM))
                .cursor_pointer()
                .text_size(dp(13.0))
                .text_color(if on { pal.text } else { pal.text_1 })
                .when_selected(on, pal)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.views.albums.filter.set_genre(value.clone());
                    app.close_dialog(cx);
                }))
                .child(div().truncate().child(label))
                .children(on.then(|| icon(Icon::Check, 14.0, false, pal.text_2)))
        };
        let mut list = div()
            .id("genre-picker-list")
            .flex()
            .flex_col()
            .max_h(dp(360.0))
            .overflow_y_scroll()
            .child(option(
                "genre-any".into(),
                aulos_core::fl!("albums-filter-any-genre"),
                current.is_none(),
                None,
                cx,
            ));
        for (i, genre) in genres.iter().enumerate() {
            let on = current
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(genre));
            list = list.child(option(
                ("genre", i).into(),
                genre.clone(),
                on,
                Some(genre.clone()),
                cx,
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(dp(10.0))
            .child(
                div()
                    .text_size(dp(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(aulos_core::fl!("genre-label")),
            )
            .child(list)
            .into_any_element()
    });
    app.open_dialog(CustomDialog { width: 300.0, body }, window, cx);
}

/// Tiny extension: a selected-row background.
trait SelectedBg: Styled + InteractiveElement + Sized {
    fn when_selected(self, on: bool, pal: Palette) -> Self;
}

impl SelectedBg for Stateful<gpui::Div> {
    fn when_selected(self, on: bool, pal: Palette) -> Self {
        if on {
            self.bg(pal.row_sel)
        } else {
            self.hover_style(move |s| s.bg(pal.hover))
        }
    }
}

fn search_banner(
    app: &AulosApp,
    matches: usize,
    total: usize,
    query: &str,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let artists = app.session.library.visible_artists().len();
    let songs = app.session.library.visible_tracks().len();
    let link = |id: &'static str, text: String, route: Route, cx: &mut Context<AulosApp>| {
        div()
            .id(id)
            .control(&pal, Role::Link)
            .aria_label(text.clone())
            .cursor_pointer()
            .text_size(dp(13.0))
            .text_color(pal.text_1)
            .underline()
            .child(text)
            .on_click(cx.listener(move |app, _, _, cx| app.navigate(route.clone(), cx)))
    };
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .text_size(dp(13.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(matches.to_string()),
        )
        .child(div().text_color(pal.text_2).child(aulos_core::fl!(
            "albums-search-match-summary",
            total = total,
            query = query
        )))
        .child(div().text_color(pal.text_5).child("·"))
        .child(link(
            "search-artists",
            aulos_core::fl!("albums-search-artist-count", count = artists),
            Route::Artists,
            cx,
        ))
        .child(link(
            "search-songs",
            aulos_core::fl!("albums-search-song-count", count = songs),
            Route::Songs,
            cx,
        ))
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .items_center()
                .gap(dp(8.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("albums-search-clears"))
                .children((!app.compact()).then(|| keycap(aulos_core::fl!("key-esc"), pal))),
        )
        .into_any_element()
}

fn loading_state(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let width = content_width(app);
    let (cols, card, gap) = grid_layout(app, width);
    let rows = 3;
    let mut grid = div().flex().flex_col().gap(dp(GRID_GAP_Y));
    for r in 0..rows {
        let mut line = div().flex().flex_row().gap(dp(gap));
        for c in 0..cols {
            let n = r * cols + c;
            line = line.child(
                div()
                    .w(dp(card))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(dp(8.0))
                    .child(div().w(dp(card)).h(dp(card)).child(skeleton(
                        ("alb-sk", n),
                        None,
                        card,
                        cx,
                    )))
                    .child(
                        div()
                            .w(relative(0.78))
                            .child(skeleton(("alb-sk-t", n), None, 11.0, cx)),
                    )
                    .child(div().w(relative(0.52)).child(skeleton(
                        ("alb-sk-a", n),
                        None,
                        10.0,
                        cx,
                    ))),
            );
        }
        grid = grid.child(line);
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(16.0))
        .child(scanning_banner(app, &aulos_core::fl!("albums-scanning")))
        .child(grid)
        .into_any_element()
}

/// The empty-library state with the brand bars and the two ways to get music in.
fn library_empty_state(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let go = |id: &'static str,
              label: String,
              glyph: Icon,
              kind: PillKind,
              w: f32,
              cx: &mut Context<AulosApp>| {
        Pill::new(id, label, kind)
            .icon(glyph)
            .height(34.0)
            .min_width(w)
            .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Settings, cx)))
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(dp(8.0))
        .child(brand_mark(pal))
        .child(div().h(dp(16.0)))
        .child(
            div()
                .text_size(dp(21.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("albums-empty-title")),
        )
        .child(
            div()
                .max_w(dp(440.0))
                .text_size(dp(14.0))
                .text_color(pal.text_2)
                .text_center()
                .child(aulos_core::fl!("albums-empty-body")),
        )
        .child(div().h(dp(6.0)))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(dp(8.0))
                .child(go(
                    "albums-add-folder",
                    aulos_core::fl!("albums-empty-add-folder"),
                    Icon::FolderPlus,
                    PillKind::Accent,
                    170.0,
                    cx,
                ))
                .child(go(
                    "albums-connect",
                    aulos_core::fl!("albums-empty-connect-server"),
                    Icon::Plug,
                    PillKind::Secondary,
                    190.0,
                    cx,
                )),
        )
        .into_any_element()
}

fn grid(app: &mut AulosApp, visible: Arc<Vec<usize>>, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let width = content_width(app);
    let (cols, card, gap) = grid_layout(app, width);
    let row_height = card + CARD_TEXT_H + GRID_GAP_Y;
    let total = visible.len();
    let rows = total.div_ceil(cols);
    uniform_list(
        "albums-grid",
        rows,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .map(|row| {
                    let mut line = div()
                        .flex()
                        .flex_row()
                        .gap(dp(gap))
                        .h(dp(row_height))
                        .flex_none();
                    for slot in row * cols..((row + 1) * cols).min(total) {
                        let vi = visible[slot];
                        let Some(album) = app.session.library.visible_albums().get(vi).cloned()
                        else {
                            continue;
                        };
                        line = line.child(album_card(app, cx, ("album", slot), &album, card));
                    }
                    line
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.albums.grid_scroll)
    .size_full()
    .px(dp(pad))
    .into_any_element()
}

/// Column widths of the list view; the album column takes the rest.
struct ListCols;

impl ListCols {
    const GAP: f32 = 14.0;
    const YEAR: f32 = 56.0;
    const KIND: f32 = 90.0;
    const TRACKS: f32 = 56.0;
    const LENGTH: f32 = 64.0;
    const QUALITY: f32 = 60.0;
}

/// A fixed-width cell.
fn cell(w: f32) -> gpui::Div {
    div().flex_none().w(dp(w)).truncate()
}

fn list_header(app: &AulosApp) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let narrow = app.narrow();
    let caps = |text: String, w: f32, right: bool| {
        let mut c = cell(w)
            .text_size(dp(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text_3)
            .child(text.to_uppercase());
        if right {
            c = c.text_right();
        }
        c
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(LIST_HEADER_H))
        .mx(dp(pad))
        .px(dp(10.0))
        .gap(dp(ListCols::GAP))
        .border_b_1()
        .border_color(pal.stroke)
        .child(div().flex_none().w(dp(44.0)))
        .child(
            div()
                .flex_1()
                .min_w(dp(40.0))
                .text_size(dp(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_3)
                .child(aulos_core::fl!("albums-column-album").to_uppercase()),
        )
        .child(caps(
            aulos_core::fl!("albums-column-year"),
            ListCols::YEAR,
            false,
        ))
        .children(
            (!narrow).then(|| caps(aulos_core::fl!("albums-column-kind"), ListCols::KIND, false)),
        )
        .child(caps(
            aulos_core::fl!("albums-column-tracks"),
            ListCols::TRACKS,
            true,
        ))
        .child(caps(
            aulos_core::fl!("albums-column-length"),
            ListCols::LENGTH,
            true,
        ))
        .child(caps(
            aulos_core::fl!("albums-column-quality"),
            ListCols::QUALITY,
            false,
        ))
        .into_any_element()
}

fn list(app: &mut AulosApp, visible: Arc<Vec<usize>>, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let narrow = app.narrow();
    let total = visible.len();
    let header = list_header(app);
    let rows = uniform_list(
        "albums-list",
        total,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .filter_map(|slot| {
                    let vi = visible[slot];
                    let album = app.session.library.visible_albums().get(vi).cloned()?;
                    Some(album_row(app, cx, slot, &album, narrow))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.albums.list_scroll)
    .flex_1()
    .px(dp(pad));
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .child(rows)
        .into_any_element()
}

fn album_row(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    slot: usize,
    album: &Arc<Album>,
    narrow: bool,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let key = album.cover_key.clone();
    let playing = app.now_playing_key().as_deref() == Some(key.as_str());
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let play_key = key.clone();
    let open_key = key.clone();
    let menu_album = album.clone();
    let art = cover(image, 40.0, radius::XS, &key, pal)
        .child(
            div()
                .absolute()
                .size_full()
                .invisible()
                .group_hover_style("arow", |s| s.visible())
                .bg(gpui::rgba(0x00000073)),
        )
        .child(
            div()
                .id("play")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_hover_style("arow", |s| s.visible())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| app.play_album(&play_key, 0, cx)))
                .child(icon(Icon::Play, 16.0, true, gpui::rgb(0xFFFFFF))),
        );
    let year = if album.year > 0 {
        album.year.to_string()
    } else {
        "—".to_owned()
    };
    let kind = if album.is_compilation() {
        aulos_core::fl!("albums-kind-compilation")
    } else {
        aulos_core::fl!("albums-kind-album")
    };
    let mono_cell = |w: f32, text: String, right: bool| {
        let mut c = cell(w)
            .font_family(font_mono())
            .text_size(dp(12.0))
            .text_color(pal.text_2)
            .child(text);
        if right {
            c = c.text_right();
        }
        c
    };
    let mut row = div()
        .id(("album-row", slot))
        .control(&pal, Role::Link)
        .aria_label(card_label(album))
        .group("arow")
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(LIST_ROW_H))
        .w_full()
        .px(dp(10.0))
        .gap(dp(ListCols::GAP))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            menus::album_menu(app, &menu_album)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Album(open_key.clone()), cx);
        }))
        .child(div().flex_none().w(dp(44.0)).child(art))
        .child(
            div()
                .flex_1()
                .min_w(dp(40.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if playing { accent.text } else { pal.text })
                        .child(album_title(&album.title())),
                )
                .child(
                    artist_line(app, cx, &album.artist, String::new())
                        .text_size(dp(12.0))
                        .text_color(pal.text_2),
                ),
        )
        .child(mono_cell(ListCols::YEAR, year, false));
    if !narrow {
        row = row.child(
            cell(ListCols::KIND)
                .text_size(dp(13.0))
                .text_color(pal.text_2)
                .child(kind),
        );
    }
    row = row
        .child(mono_cell(
            ListCols::TRACKS,
            album.tracks.len().to_string(),
            true,
        ))
        .child(mono_cell(
            ListCols::LENGTH,
            format_duration(album.total_secs),
            true,
        ))
        .child(
            div()
                .flex_none()
                .w(dp(ListCols::QUALITY))
                .children(quality_of(album.quality).map(|q| quality_badge(q, pal))),
        );
    row = if playing {
        row.bg(accent.row_tint)
    } else {
        row.hover_style(move |s| s.bg(pal.hover))
    };
    row.into_any_element()
}

// ---------------------------------------------------------------------------
// Album detail
// ---------------------------------------------------------------------------

/// Index in `library.albums` of the album with `key` (memoised in the state).
fn find_album(app: &mut AulosApp, key: &str) -> Option<usize> {
    let albums = &app.session.library.albums;
    if let Some((k, i)) = &app.views.albums.detail
        && k == key
        && albums.get(*i).is_some_and(|a| a.cover_key == key)
    {
        return Some(*i);
    }
    let idx = albums.iter().position(|a| a.cover_key == key)?;
    app.views.albums.detail = Some((key.to_owned(), idx));
    Some(idx)
}

fn duration_text(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    if h > 0 {
        aulos_core::fl!("albums-duration-hours", hours = h, minutes = m)
    } else {
        aulos_core::fl!(
            "albums-duration-minutes",
            minutes = ((secs as f64 / 60.0).round() as u64)
        )
    }
}

fn detail(app: &mut AulosApp, key: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let Some(idx) = find_album(app, key) else {
        let (title, body) = if app.session.library.scanning {
            (
                aulos_core::fl!("albums-detail-loading-title"),
                aulos_core::fl!("albums-detail-loading-body"),
            )
        } else {
            (
                aulos_core::fl!("albums-detail-missing-title"),
                aulos_core::fl!("albums-detail-missing-body"),
            )
        };
        return div()
            .size_full()
            .px(dp(pad))
            .child(
                EmptyState::new(Icon::VinylRecord, title, body).action(
                    Pill::new(
                        "back-to-albums",
                        aulos_core::fl!("back-to-albums"),
                        PillKind::Secondary,
                    )
                    .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Albums, cx))),
                ),
            )
            .into_any_element();
    };
    let Some(album) = app.session.library.albums.get(idx).cloned() else {
        return div().into_any_element();
    };
    let rows = Rc::new(detail_rows(&album));
    // Items: the hero and a gap, the disc headers and tracks, a bottom gap.
    let count = 2 + rows.len() + 1;
    if app.views.albums.detail_list.item_count() != count {
        app.views.albums.detail_list.reset(count);
    }
    let rendered = album.clone();
    gpui::list(
        app.views.albums.detail_list.clone(),
        cx.processor(move |app, ix: usize, _window, cx| {
            let pad = app.page_pad();
            let pal = app.pal;
            let padded = |el: AnyElement| div().px(dp(pad)).child(el).into_any_element();
            match ix {
                0 => {
                    let hero = hero(app, &rendered, idx, cx);
                    return padded(div().pt(dp(4.0)).child(hero).into_any_element());
                }
                1 => {
                    return div()
                        .flex()
                        .flex_col()
                        .pt(dp(24.0))
                        .children(selection_bar(app, cx).map(|bar| div().px(dp(pad)).child(bar)))
                        .into_any_element();
                }
                i if i == count - 1 => return div().h(dp(32.0)).into_any_element(),
                _ => {}
            }
            let cols = Columns::album_detail(app.class);
            let height = crate::widgets::row_height(app.compact());
            let multi = &rows[ix - 2];
            let element = match *multi {
                DetailRow::Header => {
                    let header = (!app.compact()).then(|| TrackHeader::new(cols, "#", pal));
                    div().children(header).into_any_element()
                }
                DetailRow::Disc(number) => div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .h(dp(32.0))
                    .px(dp(12.0))
                    .gap(dp(8.0))
                    .text_size(dp(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_2)
                    .child(icon(Icon::VinylRecord, 14.0, false, pal.text_3))
                    .child(aulos_core::fl!("albums-disc", number = number.max(1)))
                    .into_any_element(),
                DetailRow::Track(i) => {
                    let Some(track) = rendered.tracks.get(i).cloned() else {
                        return div().into_any_element();
                    };
                    let current = current_key(app);
                    let number = if track.track_number > 0 {
                        track.track_number.to_string()
                    } else {
                        (i + 1).to_string()
                    };
                    let play_key = rendered.cover_key.clone();
                    let at = Rc::new({
                        let rendered = rendered.clone();
                        move |_: &AulosApp, i: usize| rendered.tracks.get(i).cloned()
                    });
                    track_row(
                        app,
                        cx,
                        ("album-track", i),
                        &track,
                        number,
                        cols,
                        height,
                        current.as_deref().is_some_and(|k| track.has_key(k)),
                        picked(app, &track),
                        Some(i),
                        row_click(i, track.clone(), at, move |app, cx| {
                            app.play_album(&play_key, i, cx);
                        }),
                    )
                    .into_any_element()
                }
            };
            padded(element)
        }),
    )
    .size_full()
    .into_any_element()
}

/// One item of the album detail's list below the hero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DetailRow {
    /// The column header row.
    Header,
    /// A disc heading (multi-disc albums).
    Disc(u32),
    /// The track at this index of the album.
    Track(usize),
}

/// The rows of an album's track table: the column header, a heading per disc of a multi-disc
/// album, then the tracks.
fn detail_rows(album: &Album) -> Vec<DetailRow> {
    let multi_disc = album.tracks.iter().any(|t| t.disc_number > 1);
    let mut rows = vec![DetailRow::Header];
    let mut last_disc = None;
    for (i, track) in album.tracks.iter().enumerate() {
        if multi_disc && last_disc != Some(track.disc_number) {
            last_disc = Some(track.disc_number);
            rows.push(DetailRow::Disc(track.disc_number));
        }
        rows.push(DetailRow::Track(i));
    }
    rows
}

fn hero(
    app: &mut AulosApp,
    album: &Arc<Album>,
    idx: usize,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let compact = app.compact();
    let narrow = app.narrow();
    let size = if compact {
        112.0
    } else if narrow {
        150.0
    } else {
        184.0
    };
    let image = app
        .covers
        .thumb(&album.cover_key, &app.session.library.covers, cx);
    let menu_album = album.clone();
    let cover_track = image
        .is_some()
        .then(|| album.tracks.first().cloned())
        .flatten();
    let zoom = (album.cover_key.clone(), album_title(&album.title()));
    let art = div()
        .id("album-hero-cover")
        .flex_none()
        .rounded(dp(radius::MD))
        .when_shadow(!compact)
        .on_context_menu(cx.entity(), move |app, _| {
            menus::album_menu(app, &menu_album)
        })
        .when_some(cover_track, |d, track| {
            zoomable(d, &pal).on_click(cx.listener(move |app, _, window, cx| {
                app.zoom_cover(&zoom.0, &track, zoom.1.clone(), window, cx);
            }))
        })
        .child(cover(image, size, radius::MD, &album.cover_key, pal));

    let kind = if album.is_compilation() {
        aulos_core::fl!("albums-kind-compilation")
    } else {
        aulos_core::fl!("albums-kind-album")
    };
    let artist_text = album.artist.clone();
    let artist_go = album.artist.clone();
    let artist = div()
        .id("album-hero-artist")
        .link(artist_text.clone(), accent.text)
        .max_w_full()
        .truncate()
        .text_size(dp(if compact { 14.0 } else { 15.0 }))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_15)
        .child(artist_text)
        .on_click(cx.listener(move |app, _, _, cx| {
            if !artist_go.is_empty() {
                app.navigate(Route::Artist(artist_go.clone()), cx);
            }
        }));
    let mut parts = Vec::new();
    if album.year > 0 {
        parts.push(album.year.to_string());
    }
    parts.push(aulos_core::fl!(
        "albums-song-count",
        count = album.tracks.len()
    ));
    parts.push(duration_text(album.total_secs));
    let meta = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .text_size(dp(if compact { 12.5 } else { 13.0 }))
        .text_color(pal.text_2)
        .child(parts.join(" · "))
        .children(quality_of(album.quality).map(|q| quality_badge(q, pal)));

    let title_size = if compact {
        22.0
    } else if narrow {
        28.0
    } else {
        34.0
    };
    let buttons = hero_buttons(idx, album.cover_key.clone(), cx);
    let block = div()
        .flex_1()
        .min_w_0()
        .min_h(dp(size))
        .flex()
        .flex_col()
        .justify_end()
        .gap(dp(2.0))
        .child(
            div()
                .text_size(dp(if compact { 10.5 } else { 11.0 }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_3)
                .child(kind.to_uppercase()),
        )
        .child(
            div()
                .truncate()
                .text_size(dp(title_size))
                .line_height(dp(title_size + 8.0))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.text)
                .child(album_title(&album.title())),
        )
        .child(artist)
        .child(meta)
        .children((!compact).then(|| div().mt(dp(10.0)).child(buttons)));
    let top = div()
        .flex()
        .flex_row()
        .items_start()
        .gap(dp(if compact { 14.0 } else { 24.0 }))
        .child(art)
        .child(block);
    if compact {
        div()
            .flex()
            .flex_col()
            .gap(dp(12.0))
            .child(top)
            .child(hero_buttons(idx, album.cover_key.clone(), cx))
            .into_any_element()
    } else {
        top.into_any_element()
    }
}

trait WhenShadow: Styled + Sized {
    fn when_shadow(self, on: bool) -> Self;
}

impl<E: Styled + Sized> WhenShadow for E {
    fn when_shadow(self, on: bool) -> Self {
        if on { self.shadow_lg() } else { self }
    }
}

/// Play / Shuffle / Play next / Add to queue.
fn hero_buttons(idx: usize, key: String, cx: &mut Context<AulosApp>) -> AnyElement {
    let (play_key, shuffle_key) = (key.clone(), key);
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(dp(8.0))
        .child(
            Pill::new("hero-play", aulos_core::fl!("play"), PillKind::Primary)
                .icon(Icon::Play)
                .height(34.0)
                .on_click(cx.listener(move |app, _, _, cx| app.play_album(&play_key, 0, cx))),
        )
        .child(
            Pill::new(
                "hero-shuffle",
                aulos_core::fl!("shuffle"),
                PillKind::Secondary,
            )
            .icon(Icon::Shuffle)
            .height(34.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                if !app.session.config.config.shuffle {
                    app.toggle_shuffle(cx);
                }
                app.play_album(&shuffle_key, 0, cx);
            })),
        )
        .child(
            Pill::new(
                "hero-next",
                aulos_core::fl!("queue-play-next"),
                PillKind::Secondary,
            )
            .icon(Icon::Queue)
            .height(34.0)
            .on_click(cx.listener(move |app, _, _, cx| queue_album(app, idx, true, cx))),
        )
        .child(
            Pill::new(
                "hero-add",
                aulos_core::fl!("queue-add"),
                PillKind::Secondary,
            )
            .icon(Icon::ListPlus)
            .height(34.0)
            .on_click(cx.listener(move |app, _, _, cx| queue_album(app, idx, false, cx))),
        )
        .into_any_element()
}

fn queue_album(app: &mut AulosApp, album: usize, next: bool, cx: &mut Context<AulosApp>) {
    let update = app
        .session
        .queue_from(QueueSource::Album { album, track: None }, next);
    app.run(update, cx);
}

pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let Route::Album(cover_key) = app.route.clone() else {
        return;
    };
    let Some(idx) = find_album(app, &cover_key) else {
        return;
    };
    let Some(album) = app.session.library.albums.get(idx) else {
        return;
    };
    let tracks = &album.tracks;
    if tracks.is_empty() {
        return;
    }
    let rows = detail_rows(album);
    let at = app.views.selection.cursor_in(tracks, |t, k| t.has_key(k));
    match key {
        PageKey::Down => {
            let i = at.map_or(0, |i| (i + 1).min(tracks.len() - 1));
            app.views.selection.move_to(i, tracks[i].clone());
        }
        PageKey::Up => {
            let i = at.map_or(0, |i| i.saturating_sub(1));
            app.views.selection.move_to(i, tracks[i].clone());
        }
        PageKey::Confirm => {
            if let Some(i) = at {
                app.play_album(&cover_key, i, cx);
            }
        }
    }
    // Keep the cursor row on screen (items 0 and 1 are the hero and its gap).
    if let Some((i, _)) = app.views.selection.cursor()
        && let Some(at) = rows.iter().position(|r| *r == DetailRow::Track(i))
    {
        app.views.albums.detail_list.scroll_to_reveal_item(2 + at);
    }
    cx.notify();
}
