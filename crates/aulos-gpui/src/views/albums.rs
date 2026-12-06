//! Albums: a virtualised grid of covers, and the track list of the album that was opened.

use std::ops::Range;
use std::sync::Arc;

use aulos_core::library::Album;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, uniform_list,
};

use super::{PageKey, menus};
use crate::app::AulosApp;
use crate::route::Route;
use crate::theme::{FONT_MONO, dp, radius, sp};
use crate::widgets::{Button, ContextMenuExt, Icon, IconButton, ListRow, cover};

const MIN_CARD: f32 = 148.0;
const GAP_X: f32 = 20.0;
const GAP_Y: f32 = 24.0;
/// Space under a card's cover: gap, title line, artist line.
const CARD_TEXT: f32 = 9.0 + 18.0 + 17.0;
const PAD: f32 = sp::S10;
const BADGE_INSET: f32 = 8.0;

/// UI-only state: the grid's scroll position and the highlighted track of an open album.
#[derive(Default)]
pub struct State {
    grid_scroll: UniformListScrollHandle,
    selected_track: usize,
}

pub fn enter(app: &mut AulosApp, _cx: &mut Context<AulosApp>) {
    app.views.albums.selected_track = 0;
}

/// Up / Down move the highlighted track of an open album, Enter plays from it.
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let Route::Album(cover_key) = app.route.clone() else {
        return;
    };
    let count = app
        .session
        .library
        .albums
        .iter()
        .find(|a| a.cover_key == cover_key)
        .map_or(0, |a| a.tracks.len());
    let state = &mut app.views.albums;
    match key {
        PageKey::Up => state.selected_track = state.selected_track.saturating_sub(1),
        PageKey::Down => {
            state.selected_track = (state.selected_track + 1).min(count.saturating_sub(1))
        }
        PageKey::Confirm => {
            let start = state.selected_track;
            app.play_album(&cover_key, start, cx);
        }
    }
    cx.notify();
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let page = div().flex_1().min_w_0().h_full().flex().flex_col();
    if let Route::Album(key) = app.route.clone() {
        let album = app
            .session
            .library
            .albums
            .iter()
            .find(|a| a.cover_key == key)
            .cloned();
        return match album {
            Some(album) => page.child(detail(app, album, cx)).into_any_element(),
            None => {
                app.navigate(Route::Albums, cx);
                page.child(grid(app, window, cx)).into_any_element()
            }
        };
    }
    page.child(grid(app, window, cx)).into_any_element()
}

fn heading(app: &AulosApp, title: String, count: Option<usize>) -> impl IntoElement {
    let pal = app.pal;
    div()
        .flex()
        .items_baseline()
        .gap(dp(sp::S6))
        .px(dp(PAD))
        .pt(dp(sp::S9))
        .pb(dp(sp::S7))
        .child(
            div()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(count.map(|n| {
            div()
                .font_family(FONT_MONO)
                .text_size(dp(13.0))
                .text_color(pal.text_3)
                .child(n.to_string())
        }))
}

fn grid(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let total = app.session.library.visible_albums().len();
    let head = heading(app, aulos_core::fl!("albums"), (total > 0).then_some(total));
    if total == 0 {
        let (title, body) = if app.session.library.scanning {
            (aulos_core::fl!("albums-scanning"), String::new())
        } else {
            (
                aulos_core::fl!("albums-empty-title"),
                aulos_core::fl!("albums-empty-body"),
            )
        };
        return div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(dp(sp::S4))
                    .child(
                        div()
                            .text_size(dp(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().text_color(pal.text_3).child(body)),
            )
            .into_any_element();
    }

    let avail = (app.width - super::sidebar::width(app) - 2.0 * PAD).max(MIN_CARD);
    let cols = (((avail + GAP_X) / (MIN_CARD + GAP_X)).floor() as usize).max(1);
    let card = (avail - GAP_X * (cols - 1) as f32) / cols as f32;
    let row_height = card + CARD_TEXT + GAP_Y;
    let rows = total.div_ceil(cols);

    let list = uniform_list(
        "albums-grid",
        rows,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .map(|row| {
                    let mut line = div()
                        .flex()
                        .flex_row()
                        .gap(dp(GAP_X))
                        .h(dp(row_height))
                        .flex_none();
                    for index in row * cols..((row + 1) * cols).min(total) {
                        let album = Arc::clone(&app.session.library.visible_albums()[index]);
                        line = line.child(album_card(app, index, &album, card, cx));
                    }
                    line
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.albums.grid_scroll)
    .flex_1()
    .px(dp(PAD));
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(head)
        .child(list)
        .into_any_element()
}

fn album_card(
    app: &mut AulosApp,
    index: usize,
    album: &Album,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> impl IntoElement {
    let pal = app.pal;
    let accent = app.accent;
    let playing = app.now_playing_key().as_deref() == Some(album.cover_key.as_str());
    let image = app
        .covers
        .thumb(&album.cover_key, &app.session.library.covers, cx);
    let key = album.cover_key.clone();
    let mut art = cover(image, width, radius::MD, &album.cover_key, pal);
    if playing {
        art = art.child(
            div()
                .absolute()
                .size_full()
                .rounded(dp(radius::MD))
                .border_2()
                .border_color(accent.fill),
        );
        art = art.child(
            div()
                .absolute()
                .top(dp(BADGE_INSET))
                .left(dp(BADGE_INSET))
                .px(dp(sp::S3))
                .h(dp(20.0))
                .flex()
                .items_center()
                .rounded(dp(10.0))
                .bg(accent.fill)
                .text_color(accent.on_fill)
                .text_size(dp(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(aulos_core::fl!("albums-playing-badge")),
        );
    }
    let subtitle = if album.year > 0 {
        format!("{} · {}", album.artist, album.year)
    } else {
        album.artist.clone()
    };
    let menu_album = album.clone();
    div()
        .id(("album", index))
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            menus::album_menu(app, &menu_album)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.navigate(Route::Album(key.clone()), cx);
        }))
        .child(art)
        .child(
            div()
                .mt(dp(9.0))
                .h(dp(18.0))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(album.name.clone()),
        )
        .child(
            div()
                .h(dp(17.0))
                .truncate()
                .text_size(dp(12.5))
                .text_color(pal.text_2)
                .child(subtitle),
        )
}

fn detail(app: &mut AulosApp, album: Arc<Album>, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let image = app
        .covers
        .thumb(&album.cover_key, &app.session.library.covers, cx);
    let current = app
        .session
        .playback
        .current_track
        .as_ref()
        .map(|t| (t.provider_id.clone(), t.source_uri.clone()));
    let selected = app.views.albums.selected_track;
    let play_key = album.cover_key.clone();

    let facts = [
        (!album.artist.is_empty()).then(|| album.artist.clone()),
        (album.year > 0).then(|| album.year.to_string()),
        Some(aulos_core::fl!(
            "albums-song-count",
            count = album.tracks.len()
        )),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    let header = div()
        .flex()
        .items_end()
        .gap(dp(sp::S9))
        .px(dp(PAD))
        .pb(dp(sp::S9))
        .child(cover(image, 160.0, radius::MD, &album.cover_key, pal))
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .min_w_0()
                .gap(dp(sp::S4))
                .child(
                    div()
                        .text_size(dp(26.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(album.name.clone()),
                )
                .child(div().text_color(pal.text_2).child(facts))
                .child(
                    div().pt(dp(sp::S4)).child(
                        Button::new(
                            "album-play",
                            aulos_core::fl!("nowbar-play"),
                            accent.fill,
                            accent.on_fill,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let start = app.views.albums.selected_track;
                            app.play_album(&play_key, start, cx);
                        })),
                    ),
                ),
        );

    let mut rows = div().flex().flex_col().px(dp(PAD)).pb(dp(sp::S9));
    for (i, track) in album.tracks.iter().enumerate() {
        let is_current = current
            .as_ref()
            .is_some_and(|(p, u)| *p == track.provider_id && *u == track.source_uri);
        let bg = if is_current {
            Some(accent.row_tint)
        } else if i == selected {
            Some(pal.row_sel)
        } else {
            None
        };
        let key = album.cover_key.clone();
        rows = rows.child(
            ListRow::new(("track", i), 44.0, pal.hover)
                .selected(bg)
                .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
                    app.views.albums.selected_track = i;
                    if event.click_count() >= 2 {
                        app.play_album(&key, i, cx);
                    } else {
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .w(dp(32.0))
                        .flex_none()
                        .text_right()
                        .font_family(FONT_MONO)
                        .text_size(dp(12.5))
                        .text_color(pal.text_3)
                        .child(if track.track_number > 0 {
                            track.track_number.to_string()
                        } else {
                            String::new()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_current { accent.text } else { pal.text })
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(FONT_MONO)
                        .text_size(dp(12.5))
                        .text_color(pal.text_3)
                        .child(aulos_core::format::format_duration(
                            track.duration.as_secs(),
                        )),
                ),
        );
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div().px(dp(PAD - 8.0)).pt(dp(sp::S6)).pb(dp(sp::S6)).child(
                IconButton::new("album-back", Icon::CaretLeft, pal.text_2, pal.hover)
                    .on_click(cx.listener(|app, _, _, cx| app.go_back(cx))),
            ),
        )
        .child(header)
        .child(
            div()
                .id("album-tracks")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(rows),
        )
        .into_any_element()
}
