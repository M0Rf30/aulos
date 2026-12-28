//! The artists page: a grid / list of artists, and the artist detail route.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use aulos_core::config::ViewMode;
use aulos_core::format::format_duration_coarse;
use aulos_core::library::display::bio_preview;
use aulos_core::library::{Artist, Track};
use aulos_core::provider::ProviderType;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment,
    ListState, ParentElement, Role, StatefulInteractiveElement, Styled, UniformListScrollHandle,
    Window, div, px, relative, uniform_list,
};

use super::zoom::zoomable;
use super::{PageKey, menus};
use crate::app::AulosApp;
use crate::overlay::MenuAnchor;
use crate::route::Route;
use crate::theme::{dp, font_mono, lerp_color, radius};
use crate::widgets::{
    Chip, Columns, ContextMenuExt, ControlExt, EmptyState, Icon, IconButton, Pill, PillKind,
    Subtitle, TrackAt, avatar, cover, cover_scrim, cover_track_row, current_key, hero_gradient,
    icon, more_trigger, phone_more, picked, play_disc, row_click, scanning_banner, section_title,
    seed_colors, selection_bar, skeleton, title_count,
};

/// Height of the tinted hero gradient on detail pages.
pub const HERO_HEIGHT: f32 = 274.0;

const GRID_MIN: f32 = 132.0;
const GRID_GAP_X: f32 = 20.0;
const GRID_GAP_Y: f32 = 26.0;
const LIST_ROW_H: f32 = 56.0;
/// A card of the artist page's discography, and the gap between two.
const DISC_W: f32 = 148.0;
const DISC_GAP: f32 = 20.0;

#[derive(Default)]
pub struct State {
    /// Library generation the photo/bio fetch was last requested for.
    info_epoch: Option<u64>,
    /// The "Favourites" chip is on.
    favourites_only: bool,
    /// `visible_epoch` the favourite rows were built for.
    fav_key: Option<u64>,
    /// Positions in `visible_artists()` of artists with a favourite track.
    fav_rows: Arc<Vec<usize>>,
    /// The biography is shown in full.
    bio_expanded: bool,
    /// Artist the detail state belongs to.
    detail: String,
    /// Derived data of the artist shown in the detail route.
    top: Option<TopTracks>,
    grid_scroll: UniformListScrollHandle,
    list_scroll: UniformListScrollHandle,
    /// The artist page's items: everything above the discography, then its rows of cards.
    detail_list: Option<ListState>,
}

/// The cached header summary of the open artist. The ranked "Top tracks" themselves live in
/// the session (`library.artist_top`).
struct TopTracks {
    name: String,
    epoch: u64,
    genres: String,
}

pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    match app.route.clone() {
        Route::Artist(name) => {
            let effect = app.session.fetch_artist_info_for(&name);
            app.run(effect, cx);
        }
        _ => {
            app.views.artists.info_epoch = Some(app.session.library.generation());
            let effect = app.session.fetch_artist_info_for_visible();
            app.run(effect, cx);
        }
    }
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    match app.route.clone() {
        Route::Artist(name) => detail(app, &name, cx),
        _ => browse(app, cx),
    }
}

/// Whether the active source is a Subsonic server, which supplies artist info itself.
fn server_info(app: &AulosApp) -> bool {
    app.session
        .providers
        .registry
        .active_shared()
        .is_some_and(|p| p.provider_type() == ProviderType::Subsonic)
}

fn photos_enabled(app: &AulosApp) -> bool {
    app.session.config.config.fetch_artist_photos || server_info(app)
}

fn bio_enabled(app: &AulosApp) -> bool {
    app.session.config.config.fetch_artist_bio || server_info(app)
}

// -- browse -------------------------------------------------------------------------------

/// Rebuilds the favourite-artist rows when the library or filter changed.
fn refresh_favourites(app: &mut AulosApp) {
    let state = &mut app.views.artists;
    if !state.favourites_only {
        return;
    }
    let lib = &app.session.library;
    let key = lib.visible_epoch();
    if state.fav_key == Some(key) {
        return;
    }
    state.fav_key = Some(key);
    state.fav_rows = Arc::new(
        lib.visible_artists()
            .iter()
            .enumerate()
            .filter(|(_, artist)| {
                artist
                    .albums
                    .iter()
                    .any(|a| a.tracks.iter().any(|t| t.is_favorite))
            })
            .map(|(i, _)| i)
            .collect(),
    );
}

fn browse(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let epoch = app.session.library.generation();
    if app.views.artists.info_epoch != Some(epoch) {
        app.views.artists.info_epoch = Some(epoch);
        let effect = app.session.fetch_artist_info_for_visible();
        app.run(effect, cx);
    }
    refresh_favourites(app);

    let pal = app.pal;
    let pad = app.page_pad();
    let list = app.session.config.config.artists_view_mode == ViewMode::List;
    let lib = &app.session.library;
    let favourites_only = app.views.artists.favourites_only;
    let rows: Option<Arc<Vec<usize>>> = favourites_only.then(|| app.views.artists.fav_rows.clone());
    let count = rows
        .as_ref()
        .map_or(lib.visible_artists().len(), |r| r.len());
    let split = app.session.config.config.split_artist_tags;
    let online = photos_enabled(app);
    let scanning_empty = lib.scanning && lib.artists.is_empty();
    let query = lib.search_query().trim().to_owned();

    let chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(dp(6.0))
        .child(
            Chip::new(
                "artists-album-artists",
                aulos_core::fl!("artists-filter-album-artists"),
                !split,
            )
            .on_click(cx.listener(|app, _, _, cx| set_split(app, false, cx))),
        )
        .child(
            Chip::new(
                "artists-all-credited",
                aulos_core::fl!("artists-filter-all-credited"),
                split,
            )
            .on_click(cx.listener(|app, _, _, cx| set_split(app, true, cx))),
        )
        .child(
            Chip::new(
                "artists-favourites",
                aulos_core::fl!("filter-favourites"),
                favourites_only,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                let state = &mut app.views.artists;
                state.favourites_only = !state.favourites_only;
                state.fav_key = None;
                cx.notify();
            })),
        );
    let head = div()
        .flex()
        .flex_col()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(16.0))
        .gap(dp(16.0))
        .children((!app.compact()).then(|| {
            title_count(
                aulos_core::fl!("artists"),
                Some(count.to_string()),
                pal,
                false,
            )
        }))
        .child(chips);

    let body: AnyElement = if scanning_empty {
        div()
            .flex()
            .flex_col()
            .px(dp(pad))
            .gap(dp(16.0))
            .child(scanning_banner(app, &aulos_core::fl!("genres-scanning")))
            .child(skeleton_grid(app, cx))
            .into_any_element()
    } else if count == 0 {
        empty(favourites_only, &query, cx)
    } else if list {
        list_body(app, rows, count, cx)
    } else {
        grid_body(app, rows, count, cx)
    };
    let hint = (count > 0 && !online && !scanning_empty).then(|| {
        div()
            .flex_none()
            .py(dp(10.0))
            .px(dp(pad))
            .w_full()
            .text_center()
            .text_size(dp(12.0))
            .text_color(pal.text_3)
            .child(aulos_core::fl!("artists-photos-hint"))
    });
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(body))
        .children(hint)
        .into_any_element()
}

fn set_split(app: &mut AulosApp, split: bool, cx: &mut Context<AulosApp>) {
    if app.session.config.config.split_artist_tags == split {
        return;
    }
    app.session.set_split_artist_tags(split);
    app.views.artists.fav_key = None;
    cx.notify();
}

/// Empty / no-result state of the artists page.
fn empty(favourites_only: bool, query: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    if !query.is_empty() {
        EmptyState::new(
            Icon::Microphone,
            aulos_core::fl!("artists-no-matches-title"),
            aulos_core::fl!("artists-no-matches-body", query = query),
        )
        .action(
            Pill::new(
                "artists-clear-search",
                aulos_core::fl!("albums-no-match-search-clear"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, window, cx| app.clear_search(window, cx))),
        )
        .into_any_element()
    } else if favourites_only {
        EmptyState::new(
            Icon::Heart,
            aulos_core::fl!("artists-no-favourites-title"),
            aulos_core::fl!("artists-no-favourites-body"),
        )
        .into_any_element()
    } else {
        EmptyState::new(
            Icon::Microphone,
            aulos_core::fl!("artists-empty-title"),
            aulos_core::fl!("artists-empty-body"),
        )
        .action(
            Pill::new(
                "artists-open-settings",
                aulos_core::fl!("home-open-settings"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Settings, cx))),
        )
        .into_any_element()
    }
}

fn content_width(app: &AulosApp) -> f32 {
    (app.width - super::sidebar::width(app) - 2.0 * app.page_pad()).max(GRID_MIN)
}

/// Loading placeholder: circles with two text bars.
fn skeleton_grid(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let w = content_width(app);
    let cols = (((w + GRID_GAP_X) / (GRID_MIN + GRID_GAP_X)).floor() as usize).max(1);
    let cw = (w - GRID_GAP_X * (cols as f32 - 1.0)) / cols as f32;
    let mut grid = div().flex().flex_col().gap(dp(GRID_GAP_Y));
    for r in 0..2 {
        let mut line = div().flex().flex_row().gap(dp(GRID_GAP_X));
        for c in 0..cols {
            let n = r * cols + c;
            line = line.child(
                div()
                    .w(dp(cw))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(dp(8.0))
                    .child(
                        div()
                            .size(dp(cw))
                            .rounded(dp(cw / 2.0))
                            .overflow_hidden()
                            .child(skeleton(("art-sk", n), None, cw, cx)),
                    )
                    .child(
                        div()
                            .w(relative(0.7))
                            .child(skeleton(("art-sk-n", n), None, 11.0, cx)),
                    )
                    .child(div().w(relative(0.45)).child(skeleton(
                        ("art-sk-m", n),
                        None,
                        10.0,
                        cx,
                    ))),
            );
        }
        grid = grid.child(line);
    }
    grid.into_any_element()
}

fn nth(
    app: &AulosApp,
    rows: Option<&Arc<Vec<usize>>>,
    i: usize,
) -> Option<aulos_core::library::Artist> {
    let index = match rows {
        Some(rows) => *rows.get(i)?,
        None => i,
    };
    app.session.library.visible_artists().get(index).cloned()
}

fn grid_body(
    app: &mut AulosApp,
    rows: Option<Arc<Vec<usize>>>,
    count: usize,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pad = app.page_pad();
    let w = content_width(app);
    let cols = (((w + GRID_GAP_X) / (GRID_MIN + GRID_GAP_X)).floor() as usize).max(1);
    let cw = (w - GRID_GAP_X * (cols as f32 - 1.0)) / cols as f32;
    let cell_h = cw + 10.0 + 18.0 + 16.0;
    let grid_rows = count.div_ceil(cols);
    uniform_list(
        "artists-grid",
        grid_rows,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            let playing = app
                .session
                .playback
                .current_track
                .as_ref()
                .map(|t| t.grouping_artist().to_owned());
            range
                .map(|r| {
                    let mut line = div()
                        .flex()
                        .flex_row()
                        .gap(dp(GRID_GAP_X))
                        .h(dp(cell_h + GRID_GAP_Y))
                        .flex_none();
                    for i in r * cols..((r + 1) * cols).min(count) {
                        let Some(artist) = nth(app, rows.as_ref(), i) else {
                            continue;
                        };
                        let is_playing = playing
                            .as_deref()
                            .is_some_and(|p| p.eq_ignore_ascii_case(&artist.name));
                        line = line.child(artist_cell(app, cx, i, &artist, cw, is_playing));
                    }
                    line
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.artists.grid_scroll)
    .size_full()
    .px(dp(pad))
    .into_any_element()
}

fn artist_cell(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    artist: &aulos_core::library::Artist,
    cw: f32,
    playing: bool,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let name = artist.name.clone();
    let open = name.clone();
    let menu_name = name.clone();
    let more_name = name.clone();
    let ring = div()
        .absolute()
        .top(dp(-3.0))
        .left(dp(-3.0))
        .size(dp(cw + 6.0))
        .rounded(dp((cw + 6.0) / 2.0))
        .border_2()
        .border_color(accent.fill);
    let ring = if playing {
        ring
    } else {
        ring.invisible().group_hover_style("acell", |s| s.visible())
    };
    let circle = div()
        .relative()
        .flex_none()
        .size(dp(cw))
        .child(avatar(app, &name, cw))
        .child(ring)
        .child(more_trigger("more", "acell", 18.0, cx, move |app| {
            menus::artist_menu(app, &more_name)
        }));
    div()
        .id(("artist", i))
        .control(&pal, Role::Link)
        .aria_label(name.clone())
        .group("acell")
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(cw))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            menus::artist_menu(app, &menu_name)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Artist(open.clone()), cx);
        }))
        .child(circle)
        .child(
            div()
                .mt(dp(10.0))
                .h(dp(18.0))
                .truncate()
                .text_center()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if playing { accent.text } else { pal.text })
                .child(artist.name.clone()),
        )
        .child(
            div()
                .h(dp(16.0))
                .truncate()
                .text_center()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(artist.albums_label()),
        )
        .into_any_element()
}

fn list_body(
    app: &mut AulosApp,
    rows: Option<Arc<Vec<usize>>>,
    count: usize,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let cell = |w: f32| div().flex_none().w(dp(w)).text_right();
    let caps = |text: String| text.to_uppercase();
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .h(dp(32.0))
        .mx(dp(pad))
        .px(dp(10.0))
        .gap(dp(14.0))
        .border_b_1()
        .border_color(pal.stroke)
        .text_size(dp(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text_3)
        .child(div().flex_none().w(dp(40.0)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(caps(aulos_core::fl!("artists-column-artist"))),
        )
        .child(cell(64.0).child(caps(aulos_core::fl!("albums"))))
        .child(cell(64.0).child(caps(aulos_core::fl!("songs"))))
        .child(cell(64.0).child(caps(aulos_core::fl!("artists-column-length"))))
        .child(div().flex_none().w(dp(16.0)));
    let compact = app.compact();
    let list = uniform_list(
        "artists-list",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .filter_map(|i| {
                    let artist = nth(app, rows.as_ref(), i)?;
                    Some(artist_row(app, cx, i, &artist))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.artists.list_scroll)
    .flex_1()
    .px(dp(pad));
    div()
        .size_full()
        .flex()
        .flex_col()
        .children((!compact).then_some(header))
        .child(list)
        .into_any_element()
}

/// The phone row: avatar, name over "1 album · 5 songs · 11m", and a 48 dp "⋮".
pub(crate) fn artist_row_phone(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    artist: &aulos_core::library::Artist,
) -> AnyElement {
    let pal = app.pal;
    let open = artist.name.clone();
    let menu_name = artist.name.clone();
    let more_name = artist.name.clone();
    let summary = aulos_core::fl!(
        "artists-summary",
        albums = artist.albums_label(),
        songs = aulos_core::fl!("artists-song-count", count = artist.track_count()),
        duration = format_duration_coarse(artist.total_secs)
    );
    div()
        .id(("artist-row", i))
        .control(&pal, Role::Link)
        .aria_label(artist.name.clone())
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
        .on_context_menu(cx.entity(), move |app, _| {
            menus::artist_menu(app, &menu_name)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Artist(open.clone()), cx);
        }))
        .child(avatar(app, &artist.name, 44.0))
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
                        .child(artist.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .text_color(pal.text_2)
                        .child(summary),
                ),
        )
        .child(phone_more(("artist-more", i), pal, cx, move |app| {
            menus::artist_menu(app, &more_name)
        }))
        .into_any_element()
}

fn artist_row(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    artist: &aulos_core::library::Artist,
) -> AnyElement {
    if app.compact() {
        return artist_row_phone(app, cx, i, artist);
    }
    let pal = app.pal;
    let open = artist.name.clone();
    let menu_name = artist.name.clone();
    let cell = |w: f32, text: String| {
        div()
            .flex_none()
            .w(dp(w))
            .text_right()
            .font_family(font_mono())
            .text_size(dp(12.0))
            .text_color(pal.text_2)
            .child(text)
    };
    div()
        .id(("artist-row", i))
        .control(&pal, Role::Link)
        .aria_label(artist.name.clone())
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .w_full()
        .h(dp(LIST_ROW_H))
        .px(dp(10.0))
        .gap(dp(14.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .on_context_menu(cx.entity(), move |app, _| {
            menus::artist_menu(app, &menu_name)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Artist(open.clone()), cx);
        }))
        .child(avatar(app, &artist.name, 40.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(artist.name.clone()),
        )
        .child(cell(64.0, artist.album_count().to_string()))
        .child(cell(64.0, artist.track_count().to_string()))
        .child(cell(64.0, format_duration_coarse(artist.total_secs)))
        .child(icon(Icon::CaretRight, 13.0, false, pal.text_4))
        .into_any_element()
}

// -- detail ---------------------------------------------------------------------------------

/// (Re)builds the artist's genre summary and asks the session to rank the "Top tracks" by play
/// count when the artist or the library changed.
fn refresh_top(app: &mut AulosApp, idx: usize, cx: &mut Context<AulosApp>) {
    let epoch = app.session.library.generation();
    let artist = &app.session.library.artists[idx];
    if app
        .views
        .artists
        .top
        .as_ref()
        .is_some_and(|t| t.name == artist.name && t.epoch == epoch)
    {
        return;
    }
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for track in artist.albums.iter().flat_map(|album| album.tracks.iter()) {
        if track.genre.is_empty() {
            continue;
        }
        match counts
            .iter_mut()
            .find(|(g, _)| g.eq_ignore_ascii_case(&track.genre))
        {
            Some(entry) => entry.1 += 1,
            None => counts.push((&track.genre, 1)),
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    let genres = counts
        .iter()
        .take(3)
        .map(|(g, _)| *g)
        .collect::<Vec<_>>()
        .join(", ");
    let name = artist.name.clone();
    app.views.artists.top = Some(TopTracks {
        name,
        epoch,
        genres,
    });
    let effect = app.session.load_artist_top(idx);
    app.run(effect, cx);
}

fn artist_tracks(app: &AulosApp, idx: usize) -> Vec<Track> {
    app.session
        .library
        .artists
        .get(idx)
        .map(Artist::tracks)
        .unwrap_or_default()
}

fn play_artist(
    app: &mut AulosApp,
    idx: usize,
    start_key: Option<&str>,
    cx: &mut Context<AulosApp>,
) {
    let tracks = artist_tracks(app, idx);
    let start = start_key
        .and_then(|k| tracks.iter().position(|t| t.has_key(k)))
        .unwrap_or(0);
    let update = app.session.play_tracks(tracks, start);
    app.run(update, cx);
}

fn detail(app: &mut AulosApp, name: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    if app.views.artists.detail != name {
        let state = &mut app.views.artists;
        state.detail = name.to_owned();
        // Another artist starts at the top; going back to the last one keeps its place.
        state.detail_list = None;
        state.bio_expanded = false;
        state.top = None;
    }
    let Some(idx) = app.session.library.find_artist(name) else {
        let lib = &app.session.library;
        if lib.scanning || (lib.artists.is_empty() && lib.albums.is_empty()) {
            return div()
                .size_full()
                .px(dp(pad))
                .pt(dp(4.0))
                .child(scanning_banner(app, &aulos_core::fl!("artists-loading")))
                .into_any_element();
        }
        return EmptyState::new(
            Icon::Microphone,
            aulos_core::fl!("artists-not-found-title"),
            aulos_core::fl!("artists-not-found-body", name = name),
        )
        .action(
            Pill::new(
                "artists-all",
                aulos_core::fl!("artists-all"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Artists, cx))),
        )
        .into_any_element();
    };
    refresh_top(app, idx, cx);

    // Only the rows on screen are built: a compilation "artist" can have hundreds of albums.
    let albums = app.session.library.artists[idx].albums.len();
    let per_row = (((content_width(app) + DISC_GAP) / (DISC_W + DISC_GAP)).floor() as usize).max(1);
    let rows = albums.div_ceil(per_row);
    let list = app
        .views
        .artists
        .detail_list
        .get_or_insert_with(|| ListState::new(0, ListAlignment::Top, px(600.0)))
        .clone();
    // Grown or shrunk at the end, so the scroll position stays.
    let (had, count) = (list.item_count(), 1 + rows);
    if count > had {
        list.splice(had..had, count - had);
    } else if count < had {
        list.splice(count..had, 0);
    }
    gpui::list(
        list,
        cx.processor(move |app, ix: usize, _window, cx| match ix.checked_sub(1) {
            None => page_head(app, idx, cx),
            Some(row) => {
                let range = row * per_row..((row + 1) * per_row).min(albums);
                disc_row(app, idx, range, row + 1 == rows, cx)
            }
        }),
    )
    .size_full()
    .into_any_element()
}

/// Everything above the discography's cards: the hero, "Top tracks", the biography and the
/// discography's heading.
fn page_head(app: &mut AulosApp, idx: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let pal = app.pal;
    let artist = app.session.library.artists[idx].clone();
    let tint = lerp_color(pal.bg, seed_colors(&artist.name).0, 0.45);
    let wide = app.width - super::sidebar::width(app) - 2.0 * pad >= 320.0 * 2.0 + 36.0;
    let top = top_tracks(app, idx, cx);
    let about = about(app, &artist.name, cx);

    let mut cols = div().flex().gap(dp(36.0));
    let mut body = div().flex().flex_col();
    if wide {
        cols = cols
            .flex_row()
            .child(div().flex_1().min_w_0().child(top))
            .child(div().flex_1().min_w_0().child(about));
        body = body.child(cols);
    } else {
        body = body.child(top).child(div().h(dp(28.0))).child(about);
    }
    let mut bottom = 32.0;
    if !artist.albums.is_empty() {
        bottom = 0.0;
        body = body
            .child(div().h(dp(26.0)))
            .child(section_title(aulos_core::fl!("albums"), pal))
            .child(div().h(dp(12.0)));
    }

    div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .child(hero_gradient(tint, pal.bg, HERO_HEIGHT))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .px(dp(pad))
                .pt(dp(4.0))
                .pb(dp(bottom))
                .child(hero(app, idx, cx))
                .child(div().h(dp(26.0)))
                .child(body),
        )
        .into_any_element()
}

/// The photo, name, summary and Play / Shuffle buttons.
fn hero(app: &mut AulosApp, idx: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let compact = app.compact();
    let artist = app.session.library.artists[idx].clone();
    let photo = if compact { 96.0 } else { 144.0 };
    let genres = app
        .views
        .artists
        .top
        .as_ref()
        .map(|t| t.genres.clone())
        .unwrap_or_default();
    let mut summary = aulos_core::fl!(
        "artists-summary",
        albums = artist.albums_label(),
        songs = aulos_core::fl!("artists-song-count", count = artist.track_count()),
        duration = format_duration_coarse(artist.total_secs)
    );
    if !genres.is_empty() {
        summary.push_str(" · ");
        summary.push_str(&genres);
    }
    let buttons = hero_buttons(idx, &artist.name, cx);
    let block = div()
        .flex_1()
        .min_w_0()
        .h(dp(photo))
        .flex()
        .flex_col()
        .justify_end()
        .gap(dp(if compact { 4.0 } else { 8.0 }))
        .child(
            div()
                .truncate()
                .text_size(dp(if compact { 26.0 } else { 42.0 }))
                .line_height(dp(if compact { 32.0 } else { 50.0 }))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.text)
                .child(artist.name.clone()),
        )
        .child(
            div()
                .text_size(dp(if compact { 12.0 } else { 13.0 }))
                .text_color(pal.text_15)
                .child(summary),
        )
        .children((!compact).then(|| div().mt(dp(6.0)).child(buttons)));
    let mut portrait = div()
        .id("artist-hero-photo")
        .flex_none()
        .rounded(dp(photo / 2.0))
        .shadow_lg()
        .child(avatar(app, &artist.name, photo));
    if app.covers.photo(&artist.name).is_some() {
        let name = artist.name.clone();
        portrait = zoomable(portrait, &pal).on_click(cx.listener(move |app, _, window, cx| {
            if let Some(picture) = app.covers.photo(&name) {
                app.zoom_image(name.clone(), picture, window, cx);
            }
        }));
    }
    let top = div()
        .flex()
        .flex_row()
        .gap(dp(24.0))
        .child(portrait)
        .child(block);
    if compact {
        div()
            .flex()
            .flex_col()
            .gap(dp(12.0))
            .child(top)
            .child(hero_buttons(idx, &artist.name, cx))
            .into_any_element()
    } else {
        top.into_any_element()
    }
}

/// Play, Shuffle and the "more" menu.
fn hero_buttons(idx: usize, name: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    let menu_name = name.to_owned();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(
            Pill::new("artist-play", aulos_core::fl!("play"), PillKind::Primary)
                .icon(Icon::Play)
                .height(34.0)
                .on_click(cx.listener(move |app, _, _, cx| play_artist(app, idx, None, cx))),
        )
        .child(
            Pill::new(
                "artist-shuffle",
                aulos_core::fl!("shuffle"),
                PillKind::Secondary,
            )
            .icon(Icon::Shuffle)
            .height(34.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                let tracks = artist_tracks(app, idx);
                super::home::play_shuffled(app, tracks, cx);
            })),
        )
        .child(
            IconButton::new(
                "artist-more",
                Icon::DotsThree,
                gpui::rgb(0xFFFFFF),
                gpui::rgba(0xFFFFFF22),
            )
            .size(34.0, 17.0)
            .round()
            .disc(gpui::rgba(0xFFFFFF1F))
            .tip(aulos_core::fl!("artists-more"))
            .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                let menu = menus::artist_menu(app, &menu_name);
                app.open_menu(menu, MenuAnchor::At(event.position()), window, cx);
            })),
        )
        .into_any_element()
}

fn top_tracks(app: &mut AulosApp, idx: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(top_name) = app.views.artists.top.as_ref().map(|t| t.name.clone()) else {
        return div().into_any_element();
    };
    let ranked: Vec<Arc<Track>> = match &app.session.library.artist_top {
        Some(t) if t.artist == top_name => t.tracks.iter().cloned().map(Arc::new).collect(),
        _ => Vec::new(),
    };
    if ranked.is_empty() {
        return div().into_any_element();
    }
    let current = current_key(app);
    let at: TrackAt = {
        let name = top_name.clone();
        Rc::new(move |app, i| match &app.session.library.artist_top {
            Some(t) if t.artist == name => t.tracks.get(i).cloned().map(Arc::new),
            _ => None,
        })
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(section_title(aulos_core::fl!("artists-top-tracks"), pal))
        .child(div().h(dp(4.0)))
        .children(selection_bar(app, cx));
    for (i, track) in ranked.iter().enumerate() {
        let key = track.key();
        column = column.child(cover_track_row(
            app,
            cx,
            ("top", i),
            track,
            (i + 1).to_string(),
            Subtitle::Album,
            Columns::media(false, false),
            current.as_deref().is_some_and(|k| track.has_key(k)),
            picked(app, track),
            Some(i),
            row_click(i, track.clone(), at.clone(), move |app, cx| {
                play_artist(app, idx, Some(&key), cx);
            }),
        ));
    }
    column.into_any_element()
}

fn about(app: &AulosApp, name: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let bio = app
        .session
        .artist_info
        .bios
        .get(name)
        .map(String::as_str)
        .filter(|b| !b.trim().is_empty());
    let mut head = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(section_title(aulos_core::fl!("artists-about"), pal));
    if bio.is_some() {
        head = head.child(
            div()
                .h(dp(20.0))
                .px(dp(6.0))
                .flex()
                .items_center()
                .rounded(dp(radius::XS))
                .border_1()
                .border_color(pal.stroke)
                .font_family(font_mono())
                .text_size(dp(10.5))
                .text_color(pal.text_3)
                .child(aulos_core::fl!("artists-bio-source")),
        );
    }
    let online = bio_enabled(app);
    let body: AnyElement = if let Some(bio) = bio {
        let expanded = app.views.artists.bio_expanded;
        let preview = bio_preview(bio, expanded);
        let mut column = div().flex().flex_col().gap(dp(6.0)).child(
            div()
                .text_size(dp(13.5))
                .line_height(dp(21.6))
                .text_color(pal.text_15)
                .child(preview.text.to_string()),
        );
        if preview.is_long {
            let label = if expanded {
                aulos_core::fl!("artist-bio-less")
            } else {
                aulos_core::fl!("artist-bio-more")
            };
            column = column.child(
                div()
                    .id("bio-toggle")
                    .control(&pal, Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(expanded)
                    .cursor_pointer()
                    .text_size(dp(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(app.accent.text)
                    .child(label)
                    .on_click(cx.listener(|app, _, _, cx| {
                        let state = &mut app.views.artists;
                        state.bio_expanded = !state.bio_expanded;
                        cx.notify();
                    })),
            );
        }
        column.into_any_element()
    } else if app.session.artist_info.pending.contains(name) {
        div()
            .flex()
            .flex_col()
            .gap(dp(8.0))
            .children(
                [1.0_f32, 0.92, 0.6]
                    .into_iter()
                    .enumerate()
                    .map(|(i, frac)| {
                        div()
                            .w(relative(frac))
                            .child(skeleton(("bio-sk", i), None, 11.0, cx))
                    }),
            )
            .into_any_element()
    } else if online {
        div()
            .text_size(dp(13.0))
            .text_color(pal.text_2)
            .child(aulos_core::fl!("artists-no-bio"))
            .into_any_element()
    } else {
        div()
            .text_size(dp(12.0))
            .text_color(pal.text_3)
            .child(aulos_core::fl!("artists-online-opt-in"))
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(head)
        .child(body)
        .into_any_element()
}

/// One row of the discography: the artist's albums in `range`.
fn disc_row(
    app: &mut AulosApp,
    idx: usize,
    range: Range<usize>,
    last: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let albums = app.session.library.artists[idx].albums[range.clone()].to_vec();
    let mut row = div()
        .flex()
        .flex_row()
        .w_full()
        .gap(dp(DISC_GAP))
        .px(dp(app.page_pad()))
        .pb(dp(if last { 32.0 } else { 24.0 }));
    for (i, album) in range.zip(&albums) {
        let pal = app.pal;
        let image = app
            .covers
            .thumb(&album.cover_key, &app.session.library.covers, cx);
        let art = cover(image, DISC_W, radius::MD, &album.cover_key, pal)
            .child(cover_scrim("dcard", radius::MD))
            .child(
                play_disc(
                    "play",
                    "dcard",
                    40.0,
                    app.compact(),
                    pal,
                    cx.listener(move |app, _: &ClickEvent, _, cx| {
                        let update = app.session.play_artist_album(idx, i, 0);
                        app.run(update, cx);
                    }),
                )
                .right(dp(10.0))
                .bottom(dp(10.0)),
            );
        let open = album.cover_key.clone();
        let menu_album = album.clone();
        row = row.child(
            div()
                .id(("disc", i))
                .control(&pal, Role::Link)
                .aria_label(super::albums::card_label(album))
                .group("dcard")
                .flex()
                .flex_col()
                .flex_none()
                .w(dp(DISC_W))
                .cursor_pointer()
                .on_context_menu(cx.entity(), move |app, _| {
                    menus::album_menu(app, &menu_album)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.navigate(Route::Album(open.clone()), cx);
                }))
                .child(art)
                .child(
                    div()
                        .mt(dp(8.0))
                        .h(dp(18.0))
                        .truncate()
                        .text_size(dp(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(super::albums::album_title(&album.title())),
                )
                .child(
                    div()
                        .h(dp(16.0))
                        .truncate()
                        .text_size(dp(12.5))
                        .text_color(pal.text_2)
                        .child(album.year_kind_label()),
                ),
        );
    }
    row.into_any_element()
}

pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let Route::Artist(name) = app.route.clone() else {
        return;
    };
    let Some(idx) = app.session.library.find_artist(&name) else {
        return;
    };
    let ranked: Vec<Track> = match &app.session.library.artist_top {
        Some(t) if t.artist == name => t.tracks.clone(),
        _ => return,
    };
    if ranked.is_empty() {
        return;
    }
    let at = app.views.selection.cursor_in(&ranked, |t, k| t.has_key(k));
    match key {
        PageKey::Down => {
            let i = at.map_or(0, |i| (i + 1).min(ranked.len() - 1));
            app.views.selection.move_to(i, Arc::new(ranked[i].clone()));
        }
        PageKey::Up => {
            let i = at.map_or(0, |i| i.saturating_sub(1));
            app.views.selection.move_to(i, Arc::new(ranked[i].clone()));
        }
        PageKey::Confirm => {
            if let Some(i) = at {
                let key = ranked[i].key();
                play_artist(app, idx, Some(&key), cx);
            }
        }
    }
    cx.notify();
}
