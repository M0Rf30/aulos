//! The genres page: a grid / list of genre cards, and the genre detail route.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use web_time::{Duration, Instant};

use aulos_core::config::ViewMode;
use aulos_core::format::format_duration_coarse;
use aulos_core::library::{Track, genre};
use gpui::ColorExt as _;
use gpui::context::AppContextTask as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListState,
    ObjectFit, ParentElement, RenderImage, Role, StatefulInteractiveElement, Styled, StyledImage,
    UniformListScrollHandle, Window, div, img, list, px, relative, uniform_list,
};

use super::{PageKey, menus};
use crate::app::{AppEvent, AulosApp, Incoming};
use crate::route::Route;
use crate::theme::{dp, font_mono, lerp_color, radius};
use crate::widgets::{
    Columns, ContextMenuExt, ControlExt, EmptyState, Icon, Pill, PillKind, Subtitle, TrackAt,
    avatar, cover_track_row, current_key, diagonal, hero_gradient, icon, more_trigger, picked,
    row_click, scanning_banner, selection_bar, skeleton, title_count,
};

/// How long an in-flight load shows the loading state before the page concludes there is
/// nothing to show.
const LOAD_GRACE: Duration = Duration::from_secs(3);

/// Side (dp) of the cover tile on a genre card, before it is tilted.
const TILE: f32 = 64.0;

const GRID_MIN: f32 = 188.0;
const GRID_GAP: f32 = 14.0;
const CARD_H: f32 = 108.0;
const LIST_ROW_H: f32 = 56.0;
const HERO_H: f32 = 260.0;

pub struct State {
    /// When the genre list was last requested.
    requested: Option<Instant>,
    /// When the tracks of the open genre were last requested.
    tracks_requested: Option<Instant>,
    /// Counts and cover keys per genre, for the cards.
    meta: Option<GenreMeta>,
    /// The library generation a count is running for.
    meta_pending: Option<u64>,
    /// Summary of the open genre.
    stats: Option<GenreStats>,
    /// Genre the detail state belongs to.
    detail: String,
    /// The open genre's tracks as shared rows, built once per load rather than per frame.
    rows: Option<Rows>,
    grid_scroll: UniformListScrollHandle,
    list_scroll: UniformListScrollHandle,
    /// The detail page: hero, then one item per track.
    detail_list: ListState,
}

impl Default for State {
    fn default() -> Self {
        Self {
            requested: None,
            tracks_requested: None,
            meta: None,
            meta_pending: None,
            stats: None,
            detail: String::new(),
            rows: None,
            grid_scroll: UniformListScrollHandle::default(),
            list_scroll: UniformListScrollHandle::default(),
            detail_list: ListState::new(0, ListAlignment::Top, px(600.0)),
        }
    }
}

/// The tracks of the open genre, shared so a row does not copy its track.
struct Rows {
    /// Which load they were built from: genre, track count and the list's address.
    from: (Option<usize>, usize, usize),
    tracks: Arc<Vec<Arc<Track>>>,
}

/// The tracks of the open genre, for Ctrl+A.
pub fn picked_rows(app: &AulosApp) -> Vec<Arc<Track>> {
    app.views
        .genres
        .rows
        .as_ref()
        .map_or_else(Vec::new, |r| r.tracks.to_vec())
}

/// Rebuilds the shared rows when the library's list of the open genre changed.
fn refresh_rows(app: &mut AulosApp) {
    let lib = &app.session.library;
    let tracks = &lib.genre_tracks;
    let from = (lib.selected_genre, tracks.len(), tracks.as_ptr() as usize);
    if app
        .views
        .genres
        .rows
        .as_ref()
        .is_some_and(|r| r.from == from)
    {
        return;
    }
    let shared = tracks.iter().cloned().map(Arc::new).collect();
    app.views.genres.rows = Some(Rows {
        from,
        tracks: Arc::new(shared),
    });
}

/// Per-genre song counts and a few album covers, built from the library.
pub struct GenreMeta {
    generation: u64,
    /// Lower-cased genre -> song count.
    counts: HashMap<String, u32>,
    /// Lower-cased genre -> cover keys of some of its albums.
    covers: HashMap<String, Vec<String>>,
}

/// Summary of the tracks loaded for the open genre.
struct GenreStats {
    /// `(genre row, track count, library generation)` this was built for.
    key: (usize, usize, u64),
    albums: usize,
    secs: u64,
    /// Most represented artists, best first.
    artists: Vec<String>,
}

pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.genres.requested = Some(Instant::now());
    if app.route == Route::Genres {
        app.session.library.selected_genre = None;
        app.session.library.genre_tracks.clear();
    }
    let effect = app.session.load_genres();
    app.run(effect, cx);
    wake_after_grace(cx);
}

/// Re-renders once the loading grace is over, so the empty state can replace the skeletons.
fn wake_after_grace(cx: &mut Context<AulosApp>) {
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(LOAD_GRACE + Duration::from_millis(50))
            .await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    match app.route.clone() {
        Route::Genre(name) => detail(app, &name, cx),
        _ => browse(app, cx),
    }
}

fn recent(at: Option<Instant>) -> bool {
    at.is_some_and(|t| t.elapsed() < LOAD_GRACE)
}

fn colors(name: &str) -> (gpui::Rgba, gpui::Rgba) {
    let (a, b) = genre::gradient_rgb8(name);
    let rgb =
        |c: [u8; 3]| gpui::rgb(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
    (rgb(a), rgb(b))
}

fn songs_label(count: u32) -> String {
    aulos_core::fl!("genres-song-count", count = count)
}

fn content_width(app: &AulosApp) -> f32 {
    (app.width - super::sidebar::width(app) - 2.0 * app.page_pad()).max(GRID_MIN)
}

// -- browse -----------------------------------------------------------------------------

/// Starts counting songs and picking covers per genre when the library changed. The count
/// walks every track, so it runs on the blocking pool; the cards show no numbers until it
/// reports ([`apply_meta`]).
fn refresh_meta(app: &mut AulosApp) {
    let lib = &app.session.library;
    let generation = lib.generation();
    let state = &mut app.views.genres;
    if state
        .meta
        .as_ref()
        .is_some_and(|m| m.generation == generation)
        || state.meta_pending == Some(generation)
    {
        return;
    }
    state.meta_pending = Some(generation);
    let (tracks, albums) = (lib.tracks.clone(), lib.albums.clone());
    let tx = app.tx.clone();
    app.spawner.spawn_blocking(move || {
        let mut counts: HashMap<String, u32> = HashMap::new();
        for track in &tracks {
            if !track.genre.is_empty() {
                *counts.entry(track.genre.to_lowercase()).or_default() += 1;
            }
        }
        let mut covers: HashMap<String, Vec<String>> = HashMap::new();
        for album in &albums {
            let Some(track) = album.tracks.first() else {
                continue;
            };
            if track.genre.is_empty() {
                continue;
            }
            let keys = covers.entry(track.genre.to_lowercase()).or_default();
            if keys.len() < 4 {
                keys.push(album.cover_key.clone());
            }
        }
        let meta = GenreMeta {
            generation,
            counts,
            covers,
        };
        let _ = tx.unbounded_send(Incoming::App(AppEvent::GenreMeta(meta)));
    });
}

/// The counts for the cards arrived.
pub fn apply_meta(app: &mut AulosApp, meta: GenreMeta, cx: &mut Context<AulosApp>) {
    let state = &mut app.views.genres;
    if state.meta_pending == Some(meta.generation) {
        state.meta_pending = None;
    }
    state.meta = Some(meta);
    cx.notify();
}

fn browse(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    refresh_meta(app);
    let pal = app.pal;
    let pad = app.page_pad();
    let list = app.session.config.config.genres_view_mode == ViewMode::List;
    let lib = &app.session.library;
    let count = lib.visible_genres().len();
    let loading =
        count == 0 && lib.genres.is_empty() && (lib.scanning || recent(app.views.genres.requested));
    let scanning = lib.scanning;
    let query = lib.search_query().trim().to_owned();

    let head = div()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(if app.compact() { 4.0 } else { 18.0 }))
        .children((!app.compact()).then(|| {
            title_count(
                aulos_core::fl!("genres"),
                Some(count.to_string()),
                pal,
                false,
            )
        }));
    let body: AnyElement = if loading {
        let mut column = div().flex().flex_col().px(dp(pad)).gap(dp(14.0));
        if scanning {
            column = column.child(scanning_banner(app, &aulos_core::fl!("genres-scanning")));
        }
        column.child(skeleton_grid(app, cx)).into_any_element()
    } else if count == 0 {
        if query.is_empty() {
            EmptyState::new(
                Icon::Shapes,
                aulos_core::fl!("genres-empty-title"),
                aulos_core::fl!("genres-empty-body"),
            )
            .into_any_element()
        } else {
            EmptyState::new(
                Icon::Shapes,
                aulos_core::fl!("genres-no-matches-title"),
                aulos_core::fl!("genres-no-matches-body", query = query.as_str()),
            )
            .action(
                Pill::new(
                    "genres-clear-search",
                    aulos_core::fl!("albums-no-match-search-clear"),
                    PillKind::Secondary,
                )
                .on_click(cx.listener(|app, _, window, cx| app.clear_search(window, cx))),
            )
            .into_any_element()
        }
    } else if list {
        list_body(app, count, cx)
    } else {
        grid_body(app, count, cx)
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

/// Two columns on a phone (three from 600 dp), as many as fit elsewhere.
fn grid_cols(app: &AulosApp, w: f32) -> usize {
    if app.compact() {
        if app.width >= 600.0 { 3 } else { 2 }
    } else {
        (((w + GRID_GAP) / (GRID_MIN + GRID_GAP)).floor() as usize).max(1)
    }
}

fn skeleton_grid(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let w = content_width(app);
    let cols = grid_cols(app, w);
    let cw = (w - GRID_GAP * (cols as f32 - 1.0)) / cols as f32;
    let mut grid = div().flex().flex_col().gap(dp(GRID_GAP));
    for r in 0..3 {
        let mut line = div().flex().flex_row().gap(dp(GRID_GAP));
        for c in 0..cols {
            line = line.child(
                div()
                    .w(dp(cw))
                    .h(dp(CARD_H))
                    .flex_none()
                    .rounded(dp(radius::LG))
                    .overflow_hidden()
                    .child(skeleton(("gen-sk", r * cols + c), None, CARD_H, cx)),
            );
        }
        grid = grid.child(line);
    }
    grid.into_any_element()
}

fn grid_body(app: &mut AulosApp, count: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let w = content_width(app);
    let cols = grid_cols(app, w);
    let cw = (w - GRID_GAP * (cols as f32 - 1.0)) / cols as f32;
    let rows = count.div_ceil(cols);
    uniform_list(
        "genres-grid",
        rows,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .map(|r| {
                    let mut line = div()
                        .flex()
                        .flex_row()
                        .gap(dp(GRID_GAP))
                        .h(dp(CARD_H + GRID_GAP))
                        .flex_none();
                    for i in r * cols..((r + 1) * cols).min(count) {
                        let Some(name) = app.session.library.visible_genres().get(i).cloned()
                        else {
                            continue;
                        };
                        line = line.child(genre_card(app, cx, i, &name, cw));
                    }
                    line
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.genres.grid_scroll)
    .size_full()
    .px(dp(pad))
    .into_any_element()
}

/// The tilted cover of album `key`; starts making it on a background thread when missing.
fn tilted_cover(
    app: &mut AulosApp,
    key: &str,
    cx: &mut Context<AulosApp>,
) -> Option<Arc<RenderImage>> {
    if let Some(image) = app.covers.tilted(key) {
        return Some(image);
    }
    let encoded = app.covers.begin_tilt(key, &app.session.library.covers)?;
    let key = key.to_owned();
    cx.spawn(async move |this, cx| {
        let image = cx
            .background_spawn(async move { crate::widgets::tilt(&encoded) })
            .await;
        let _ = this.update(cx, |app, cx| {
            app.covers.finish_tilt(key, image);
            cx.notify();
        });
    })
    .detach();
    None
}

fn genre_card(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    name: &str,
    width: f32,
) -> AnyElement {
    let (from, to) = colors(name);
    let lower = name.to_lowercase();
    let (keys, count) = match app.views.genres.meta.as_ref() {
        Some(m) => (
            m.covers.get(&lower).cloned().unwrap_or_default(),
            m.counts.get(&lower).copied(),
        ),
        None => (Vec::new(), None),
    };
    let tilted = keys.iter().find_map(|k| tilted_cover(app, k, cx));
    let open = name.to_owned();
    let menu_name = name.to_owned();
    let more_name = name.to_owned();
    let white = gpui::rgb(0xFFFFFF);
    let mut card = div()
        .id(("genre", i))
        .control(&app.pal, Role::Link)
        .aria_label(name.to_owned())
        .group("gcard")
        .relative()
        .flex_none()
        .w(dp(width))
        .h(dp(CARD_H))
        .rounded(dp(radius::LG))
        .overflow_hidden()
        .cursor_pointer()
        .bg(diagonal(from, to))
        .on_context_menu_rounded(cx.entity(), radius::LG, move |_, _| {
            menus::genre_menu(&menu_name)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Genre(open.clone()), cx);
        }));
    if let Some(image) = tilted {
        // The tilted tile (64 dp) sits centred 18 dp in from the card's corner; the image is the
        // tile's bounding square, so it overhangs the tile by half the difference.
        let side = TILE * crate::widgets::tilt_box_scale();
        let inset = -14.0 - (side - TILE) / 2.0;
        card = card.child(
            img(image)
                .absolute()
                .right(dp(inset))
                .bottom(dp(inset))
                .size(dp(side))
                .object_fit(ObjectFit::Fill),
        );
    }
    card = card
        .child(
            div()
                .absolute()
                .size_full()
                .invisible()
                .group_hover_style("gcard", |s| s.visible())
                .bg(white.opacity(0.08)),
        )
        .child(more_trigger("more", "gcard", 22.0, cx, move |_| {
            menus::genre_menu(&more_name)
        }))
        .child(
            div()
                .absolute()
                .left(dp(14.0))
                .top(dp(12.0))
                .w(dp((width - 28.0).max(0.0)))
                .h(dp(22.0))
                .truncate()
                .text_size(dp(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(white)
                .child(name.to_owned()),
        );
    if let Some(count) = count {
        card = card.child(
            div()
                .absolute()
                .left(dp(14.0))
                .bottom(dp(12.0))
                .w(dp((width - 28.0).max(0.0)))
                .h(dp(16.0))
                .truncate()
                .text_size(dp(12.0))
                .text_color(white.opacity(0.9))
                .child(songs_label(count)),
        );
    }
    card.into_any_element()
}

fn list_body(app: &mut AulosApp, count: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    uniform_list(
        "genres-list",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .filter_map(|i| {
                    let name = app.session.library.visible_genres().get(i)?.clone();
                    Some(genre_row(app, cx, i, &name))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.genres.list_scroll)
    .size_full()
    .px(dp(pad))
    .into_any_element()
}

fn genre_row(app: &AulosApp, cx: &mut Context<AulosApp>, i: usize, name: &str) -> AnyElement {
    let pal = app.pal;
    let (from, to) = colors(name);
    let count = app
        .views
        .genres
        .meta
        .as_ref()
        .and_then(|m| m.counts.get(&name.to_lowercase()).copied());
    let open = name.to_owned();
    let menu_name = name.to_owned();
    div()
        .id(("genre-row", i))
        .control(&pal, Role::Link)
        .aria_label(name.to_owned())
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
        .on_context_menu(cx.entity(), move |_, _| menus::genre_menu(&menu_name))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Genre(open.clone()), cx);
        }))
        .child(
            div()
                .flex_none()
                .size(dp(40.0))
                .rounded(dp(8.0))
                .bg(diagonal(from, to)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(name.to_owned()),
        )
        .child(
            div()
                .flex_none()
                .w(dp(96.0))
                .text_right()
                .font_family(font_mono())
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .children(count.map(songs_label)),
        )
        .child(icon(Icon::CaretRight, 13.0, false, pal.text_4))
        .into_any_element()
}

// -- detail -----------------------------------------------------------------------------

fn refresh_stats(app: &mut AulosApp, idx: usize) {
    let lib = &app.session.library;
    let key = (idx, lib.genre_tracks.len(), lib.generation());
    if app
        .views
        .genres
        .stats
        .as_ref()
        .is_some_and(|s| s.key == key)
    {
        return;
    }
    let tracks = &lib.genre_tracks;
    let mut albums: HashSet<(&str, &str)> = HashSet::new();
    let mut by_artist: HashMap<&str, usize> = HashMap::new();
    let mut secs = 0;
    for track in tracks {
        albums.insert((track.grouping_artist(), track.album.as_str()));
        *by_artist.entry(track.grouping_artist()).or_default() += 1;
        secs += track.duration.as_secs();
    }
    let mut ranked: Vec<(&str, usize)> = by_artist
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let artists = ranked
        .into_iter()
        .take(5)
        .map(|(name, _)| name.to_owned())
        .collect();
    app.views.genres.stats = Some(GenreStats {
        key,
        albums: albums.len(),
        secs,
        artists,
    });
}

fn genre_index(app: &AulosApp, name: &str) -> Option<usize> {
    app.session
        .library
        .genres
        .iter()
        .position(|g| g.eq_ignore_ascii_case(name))
}

fn detail(app: &mut AulosApp, name: &str, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    if app.views.genres.detail != name {
        let state = &mut app.views.genres;
        state.detail = name.to_owned();
        state.rows = None;
        state.stats = None;
        state.tracks_requested = None;
        state.detail_list = ListState::new(0, ListAlignment::Top, px(600.0));
    }
    let Some(idx) = genre_index(app, name) else {
        let lib = &app.session.library;
        if lib.scanning || recent(app.views.genres.requested) {
            return div()
                .size_full()
                .px(dp(pad))
                .pt(dp(4.0))
                .child(skeleton_grid(app, cx))
                .into_any_element();
        }
        return EmptyState::new(
            Icon::Shapes,
            aulos_core::fl!("genres-not-found-title"),
            aulos_core::fl!("genres-not-found-body", name = name),
        )
        .action(
            Pill::new(
                "genres-all",
                aulos_core::fl!("genres-all"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Genres, cx))),
        )
        .into_any_element();
    };
    if app.session.library.selected_genre != Some(idx) {
        let effect = app.session.load_genre_tracks(idx);
        app.run(effect, cx);
        app.views.genres.tracks_requested = Some(Instant::now());
        wake_after_grace(cx);
    }
    refresh_stats(app, idx);
    refresh_rows(app);
    let at: TrackAt = Rc::new(|app, i| app.views.genres.rows.as_ref()?.tracks.get(i).cloned());

    let lib = &app.session.library;
    let n = lib.genre_tracks.len();
    // Items: the hero, the tracks (or one placeholder), a bottom gap.
    let count = 1 + n.max(1) + 1;
    let state = &app.views.genres.detail_list;
    if state.item_count() != count {
        state.reset(count);
    }
    list(
        state.clone(),
        cx.processor(move |app, ix: usize, _window, cx| {
            let pad = app.page_pad();
            let n = app.session.library.genre_tracks.len();
            if ix == 0 {
                let hero = genre_hero(app, idx, cx);
                return match selection_bar(app, cx) {
                    Some(bar) => div()
                        .flex()
                        .flex_col()
                        .child(hero)
                        .child(div().px(dp(pad)).child(bar))
                        .into_any_element(),
                    None => hero,
                };
            }
            if ix == count - 1 {
                return div().h(dp(24.0)).into_any_element();
            }
            if n == 0 {
                return div()
                    .px(dp(pad))
                    .child(if loading_rows(app) {
                        skeleton_rows(cx)
                    } else {
                        EmptyState::new(
                            Icon::MusicNotes,
                            aulos_core::fl!("genres-detail-empty-title"),
                            aulos_core::fl!("genres-detail-empty-body"),
                        )
                        .into_any_element()
                    })
                    .into_any_element();
            }
            let i = ix - 1;
            let Some(track) = app
                .views
                .genres
                .rows
                .as_ref()
                .and_then(|r| r.tracks.get(i))
                .cloned()
            else {
                return div().into_any_element();
            };
            let current = current_key(app);
            div()
                .px(dp(pad))
                .child(cover_track_row(
                    app,
                    cx,
                    ("genre-track", i),
                    &track,
                    (i + 1).to_string(),
                    Subtitle::Artist,
                    Columns::media(true, false),
                    current.as_deref().is_some_and(|k| track.has_key(k)),
                    picked(app, &track),
                    Some(i),
                    row_click(i, track.clone(), at.clone(), move |app, cx| {
                        let update = app.session.play_genre_track(i);
                        app.run(update, cx);
                    }),
                ))
                .into_any_element()
        }),
    )
    .size_full()
    .into_any_element()
}

/// Whether the (empty) track list is still inside the loading grace.
fn loading_rows(app: &AulosApp) -> bool {
    recent(app.views.genres.tracks_requested)
}

fn skeleton_rows(cx: &mut Context<AulosApp>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .children((0..8_u32).map(|i| {
            div()
                .h(dp(44.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(12.0))
                .px(dp(8.0))
                .child(div().w(dp(24.0)))
                .child(
                    div()
                        .size(dp(36.0))
                        .child(skeleton(("gen-row-c", i), None, 36.0, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(dp(4.0))
                        .w(relative(0.25))
                        .child(skeleton(("gen-row-t", i), None, 11.0, cx))
                        .child(div().w(relative(0.6)).child(skeleton(
                            ("gen-row-s", i),
                            None,
                            9.0,
                            cx,
                        ))),
                )
        }))
        .into_any_element()
}

/// The gradient hero: label, name, summary, the two buttons and the top-artist chips.
fn genre_hero(app: &mut AulosApp, idx: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let white = gpui::rgb(0xFFFFFF);
    let name = app.session.library.genres[idx].clone();
    let n = app.session.library.genre_tracks.len();
    let (from, _) = colors(&name);
    let tint = lerp_color(pal.bg, from, 0.9);
    let summary = match app.views.genres.stats.as_ref().filter(|_| n > 0) {
        Some(stats) => aulos_core::fl!(
            "genres-summary",
            songs = songs_label(n as u32),
            albums = aulos_core::fl!("genres-album-count", count = stats.albums),
            duration = format_duration_coarse(stats.secs)
        ),
        None => songs_label(n as u32),
    };
    let has = n > 0;
    let buttons = div()
        .flex()
        .flex_row()
        .gap(dp(8.0))
        .child(
            Pill::new(
                "genre-shuffle",
                aulos_core::fl!("shuffle"),
                PillKind::Primary,
            )
            .icon(Icon::Shuffle)
            .height(34.0)
            .enabled(has)
            .on_click(cx.listener(|app, _, _, cx| {
                let update = app.session.shuffle_genre();
                app.run(update, cx);
            })),
        )
        .child(
            Pill::new(
                "genre-play",
                aulos_core::fl!("genres-play-in-order"),
                PillKind::Secondary,
            )
            .icon(Icon::Play)
            .height(34.0)
            .enabled(has)
            .on_click(cx.listener(|app, _, _, cx| {
                let update = app.session.play_genre_track(0);
                app.run(update, cx);
            })),
        );
    div()
        .relative()
        .w_full()
        .flex()
        .flex_col()
        .child(hero_gradient(tint, pal.bg, HERO_H))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .px(dp(pad))
                .pt(dp(28.0))
                .pb(dp(22.0))
                .child(
                    div()
                        .text_size(dp(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white.opacity(0.82))
                        .child(aulos_core::fl!("genre-label").to_uppercase()),
                )
                .child(
                    div()
                        .mt(dp(8.0))
                        .truncate()
                        .text_size(dp(48.0))
                        .line_height(dp(56.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(white)
                        .child(name),
                )
                .child(
                    div()
                        .mt(dp(8.0))
                        .text_size(dp(13.0))
                        .text_color(white.opacity(0.86))
                        .child(summary),
                )
                .child(div().mt(dp(16.0)).child(buttons))
                .child(div().mt(dp(22.0)).child(top_artists(app, cx))),
        )
        .into_any_element()
}

fn top_artists(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(stats) = app
        .views
        .genres
        .stats
        .as_ref()
        .filter(|s| !s.artists.is_empty())
    else {
        return div().into_any_element();
    };
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .child(
            div()
                .h(dp(30.0))
                .flex()
                .items_center()
                .pr(dp(4.0))
                .text_size(dp(13.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("genres-top-artists")),
        );
    for (i, artist) in stats.artists.iter().enumerate() {
        let open = artist.clone();
        let menu_name = artist.clone();
        row = row.child(
            div()
                .id(("top-artist", i))
                .control(&pal, Role::Link)
                .aria_label(artist.clone())
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .h(dp(30.0))
                .pl(dp(4.0))
                .pr(dp(12.0))
                .rounded(dp(15.0))
                .bg(pal.surface_2)
                .hover_style(move |s| s.bg(pal.surface_hi))
                .cursor_pointer()
                .text_size(dp(13.0))
                .text_color(pal.text)
                .on_context_menu_rounded(cx.entity(), 15.0, move |app, _| {
                    menus::artist_menu(app, &menu_name)
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.navigate(Route::Artist(open.clone()), cx);
                }))
                .child(avatar(app, artist, 22.0))
                .child(artist.clone()),
        );
    }
    row.into_any_element()
}

pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    if !matches!(app.route, Route::Genre(_)) {
        return;
    }
    let Some(rows) = app.views.genres.rows.as_ref().map(|r| r.tracks.clone()) else {
        return;
    };
    let tracks = &rows;
    if tracks.is_empty() {
        return;
    }
    let at = app.views.selection.cursor_in(tracks, |t, k| t.has_key(k));
    let target = match key {
        PageKey::Down => at.map_or(0, |i| (i + 1).min(tracks.len() - 1)),
        PageKey::Up => at.map_or(0, |i| i.saturating_sub(1)),
        PageKey::Confirm => {
            if let Some(i) = at {
                let update = app.session.play_genre_track(i);
                app.run(update, cx);
            }
            return;
        }
    };
    app.views.selection.move_to(target, tracks[target].clone());
    app.views
        .genres
        .detail_list
        .scroll_to_reveal_item(target + 1);
    cx.notify();
}
