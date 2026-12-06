//! The songs page: every track of the library (or the search results) in one virtualised list.

use std::ops::Range;

use aulos_core::format::format_thousands;
use aulos_core::library::state::SortField;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, ScrollStrategy, Styled,
    UniformListScrollHandle, Window, div, uniform_list,
};

use super::{PageKey, home};
use crate::app::AulosApp;
use crate::theme::dp;
use crate::widgets::{
    Columns, EmptyState, HEADER_HEIGHT, Icon, Pill, PillKind, TrackHeader, current_key, row_height,
    skeleton, title_count, track_row,
};

#[derive(Default)]
pub struct State {
    /// `Track::key` of the selected (clicked) track.
    selected: Option<String>,
    /// `(visible_epoch, total seconds)` of the list the title row shows.
    totals: Option<(u64, u64)>,
    /// Active sort column (`None` = the library's initial title order).
    sort: Option<SortField>,
    scroll: UniformListScrollHandle,
}

/// The column the list is sorted by.
pub fn sorted(app: &AulosApp) -> SortField {
    app.views.songs.sort.unwrap_or(SortField::Title)
}

/// Sorts the list by `field` (the column header on desktop, the toolbar's sort menu on phones).
pub fn set_sort(app: &mut AulosApp, field: SortField, cx: &mut Context<AulosApp>) {
    app.views.songs.sort = Some(field);
    app.session.sort_tracks(field);
    cx.notify();
}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// `13 d 6 h`, `2 h 44 m`, `5 m`.
fn total_label(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, (secs % 86_400) / 3600, (secs % 3600) / 60);
    if d > 0 {
        aulos_core::fl!("songs-total-days-hours", days = d, hours = h)
    } else if h > 0 {
        aulos_core::fl!("songs-total-hours-minutes", hours = h, minutes = m)
    } else {
        aulos_core::fl!("songs-total-minutes", minutes = m)
    }
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let library = &app.session.library;
    let count = library.visible_tracks().len();
    let has_tracks = !library.tracks.is_empty();
    let scanning = library.scanning;
    let query = library.search_query().trim().to_owned();

    let epoch = library.visible_epoch();
    let total_secs = match app.views.songs.totals {
        Some((e, s)) if e == epoch => s,
        _ => {
            let s = library
                .visible_tracks()
                .iter()
                .map(|t| t.duration.as_secs())
                .sum();
            app.views.songs.totals = Some((epoch, s));
            s
        }
    };

    let count_text = (count > 0).then(|| {
        format!(
            "{} · {}",
            format_thousands(count as u64),
            total_label(total_secs)
        )
    });
    let shuffle = Pill::new(
        "songs-shuffle",
        aulos_core::fl!("songs-shuffle-all"),
        PillKind::Primary,
    )
    .icon(Icon::Shuffle)
    .height(if app.compact() { 40.0 } else { 30.0 })
    .enabled(has_tracks)
    .on_click(cx.listener(|app, _, _, cx| {
        let tracks = app.session.library.tracks.clone();
        home::play_shuffled(app, tracks, cx);
    }));
    let head = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(14.0))
        .child(title_count(
            aulos_core::fl!("songs"),
            count_text,
            pal,
            app.compact(),
        ))
        .child(shuffle);

    let body: AnyElement = if count == 0 {
        if !has_tracks && scanning {
            loading(app, f32::from(window.viewport_size().height), cx)
        } else if !has_tracks {
            EmptyState::new(
                Icon::MusicNotes,
                aulos_core::fl!("songs-empty-title"),
                aulos_core::fl!("songs-empty-body"),
            )
            .into_any_element()
        } else {
            EmptyState::new(
                Icon::MagnifyingGlass,
                aulos_core::fl!("songs-no-search-matches-title"),
                aulos_core::fl!("songs-no-search-matches-body", query = query.as_str()),
            )
            .action(
                Pill::new(
                    "songs-clear-search",
                    aulos_core::fl!("albums-no-match-search-clear"),
                    PillKind::Secondary,
                )
                .on_click(cx.listener(|app, _, window, cx| app.clear_search(window, cx))),
            )
            .into_any_element()
        }
    } else {
        let cols = Columns::songs(app.class);
        let height = row_height(app.compact());
        let this = cx.entity();
        let header = TrackHeader::new(cols, aulos_core::fl!("songs-column-number"), pal)
            .sorted(Some(sorted(app)))
            .on_sort(move |field, _, cx| {
                this.update(cx, |app, cx| set_sort(app, field, cx));
            });
        let list = uniform_list(
            "songs-list",
            count,
            cx.processor(move |app, range: Range<usize>, _window, cx| {
                let current = current_key(app);
                let selected = app.views.songs.selected.clone();
                range
                    .filter_map(|i| {
                        let track = app.session.library.visible_tracks().get(i)?.clone();
                        let is_current = current.as_deref().is_some_and(|k| track.has_key(k));
                        let is_selected = selected.as_deref().is_some_and(|k| track.has_key(k));
                        let key = track.key();
                        Some(track_row(
                            app,
                            cx,
                            ("song", i),
                            &track,
                            (i + 1).to_string(),
                            cols,
                            height,
                            is_current,
                            is_selected,
                            move |app, _, _, cx| {
                                app.views.songs.selected = Some(key.clone());
                                play_at(app, i, cx);
                            },
                        ))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&app.views.songs.scroll)
        .flex_1()
        .px(dp(pad));
        div()
            .size_full()
            .flex()
            .flex_col()
            .children((!app.compact()).then(|| div().px(dp(pad)).flex_none().child(header)))
            .child(list)
            .into_any_element()
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

/// Plays visible row `i`.
pub(crate) fn play_at(app: &mut AulosApp, i: usize, cx: &mut Context<AulosApp>) {
    let real = app.session.library.track_index(i);
    let update = app.session.play_library_track(real);
    app.run(update, cx);
}

/// Skeleton rows while the first scan has not produced any track yet.
fn loading(app: &AulosApp, window_height: f32, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let height = row_height(app.compact());
    let rows = (((window_height - 120.0) / height) as usize).clamp(4, 16);
    div()
        .flex()
        .flex_col()
        .px(dp(pad))
        .pt(dp(HEADER_HEIGHT))
        .children((0..rows).map(|i| {
            div()
                .h(dp(height))
                .flex()
                .flex_row()
                .items_center()
                .px(dp(10.0))
                .child(div().w(gpui::relative(0.32)).child(skeleton(
                    ("songs-sk-title", i),
                    None,
                    14.0,
                    cx,
                )))
                .child(div().w(gpui::relative(0.23)))
                .child(div().w(gpui::relative(0.2)).child(skeleton(
                    ("songs-sk-album", i),
                    None,
                    14.0,
                    cx,
                )))
        }))
        .into_any_element()
}

pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let library = &app.session.library;
    let tracks = library.visible_tracks();
    if tracks.is_empty() {
        return;
    }
    let at = app
        .views
        .songs
        .selected
        .as_deref()
        .and_then(|k| tracks.iter().position(|t| t.has_key(k)));
    let target = match key {
        PageKey::Down => at.map_or(0, |i| (i + 1).min(tracks.len() - 1)),
        PageKey::Up => at.map_or(0, |i| i.saturating_sub(1)),
        PageKey::Confirm => {
            if let Some(i) = at {
                play_at(app, i, cx);
            }
            return;
        }
    };
    let selected = tracks[target].key();
    app.views.songs.selected = Some(selected);
    app.views
        .songs
        .scroll
        .scroll_to_item(target, ScrollStrategy::Nearest);
    cx.notify();
}
