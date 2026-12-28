//! The properties sheet (port of `crates/aulos/src/views/properties.rs`): technical data and
//! library details for a track or album. Track data is read from the file in the background;
//! the Track/Album tabs switch to the album a track belongs to.

use aulos_core::format::{format_duration_exact, format_sample_rate, format_size};
use aulos_core::library::properties::{
    Loadable, MISSING, Subject, format_bit_depth, format_bitrate_line, format_bitrate_range,
    format_channels, format_codec, format_file_size, format_year_range, known_from_track,
    list_or_dash, merge, source_label, text_or_dash,
};
use aulos_core::library::{Album, CoverArt, Track};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::now_bar::page_link;
use super::zoom::zoomable;
use crate::app::AulosApp;
use crate::route::Route;
use crate::theme::{Quality, dp, size};
use crate::widgets::{
    EmptyState, Icon, IconButton, Seg, Segmented, cover, dotted, quality_badge, quality_of,
};

const HEADER_H: f32 = 52.0;
const KEY_W: f32 = 112.0;

/// The whole sheet body, header included.
pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let subject = app.session.properties.subject().cloned();

    let mut header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(10.0))
        .h(dp(HEADER_H))
        .pl(dp(16.0))
        .pr(dp(10.0))
        .child(
            div()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(aulos_core::fl!("properties")),
        );
    // The tabs switch between a track and its album. An album opened on its own has no track
    // to go to, so it gets no tabs.
    let tab_track = match &subject {
        Some(Subject::Track(track)) => Some(track.clone()),
        Some(Subject::Album(_)) => app.session.properties.origin().cloned(),
        None => None,
    };
    if let (Some(subject), Some(track)) = (&subject, tab_track) {
        let entity = cx.entity();
        let on_album = matches!(subject, Subject::Album(_));
        header = header.child(
            Segmented::new(
                "props-tabs",
                [
                    Seg::from(aulos_core::fl!("props-tab-track").as_str()),
                    Seg::from(aulos_core::fl!("props-tab-album").as_str()),
                ],
                usize::from(on_album),
            )
            .height(28.0)
            .on_change(move |index, _, cx| {
                let track = track.clone();
                entity.update(cx, |app, cx| {
                    if index == 1 {
                        open_album_of(app, track, cx);
                    } else {
                        let effect = app.session.open_track_properties(track);
                        app.run(effect, cx);
                    }
                });
            }),
        );
    }
    header = header.child(div().flex_1()).child(
        IconButton::new("sheet-close", Icon::X, pal.text_2, pal.hover)
            .size(
                if cfg!(target_os = "android") || crate::widgets::gesture::touch_ui() {
                    size::TOUCH
                } else {
                    28.0
                },
                14.0,
            )
            .tip(aulos_core::fl!("tagger-lookup-close"))
            .on_click(cx.listener(|app, _, _, cx| app.close_sheet(cx))),
    );

    let body = match &subject {
        None => div()
            .flex_1()
            .min_h_0()
            .child(EmptyState::new(
                Icon::Info,
                aulos_core::fl!("props-empty-title"),
                aulos_core::fl!("props-empty-hint"),
            ))
            .into_any_element(),
        Some(subject) => body(app, subject, cx),
    };

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .child(div().flex_none().h(dp(1.0)).bg(pal.stroke))
        .child(body)
        .into_any_element()
}

/// The Album tab on a track: open the properties of the album it belongs to.
fn open_album_of(app: &mut AulosApp, track: Track, cx: &mut Context<AulosApp>) {
    let album = app
        .session
        .library
        .find_album(track.grouping_artist(), &track.album)
        .and_then(|index| app.session.library.albums.get(index).cloned());
    match album {
        Some(album) => {
            let effect = app
                .session
                .open_album_properties(Album::clone(&album), Some(track));
            app.run(effect, cx);
        }
        None => app.toast_error(
            aulos_core::fl!("props-album-not-in-library", album = track.album.as_str()),
            cx,
        ),
    }
}

fn body(app: &mut AulosApp, subject: &Subject, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let (title, names, key, quality) = match subject {
        Subject::Track(track) => (
            track.title.clone(),
            dotted(vec![
                page_link(
                    track.grouping_artist().to_owned(),
                    app.artist_route(track),
                    cx,
                ),
                page_link(track.album.clone(), app.album_route(track), cx),
            ]),
            track.cover_key(),
            Quality::of(track),
        ),
        Subject::Album(album) => (
            album.name.clone(),
            vec![page_link(
                album.artist.clone(),
                Some(Route::Artist(album.artist.clone())),
                cx,
            )],
            CoverArt::album_key(&album.artist, &album.name),
            quality_of(album.quality),
        ),
    };
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let cover_track = match subject {
        Subject::Track(track) => Some(track.clone()),
        Subject::Album(album) => album.tracks.first().map(|track| Track::clone(track)),
    }
    .filter(|_| image.is_some());
    let mut art = div()
        .id("props-cover")
        .flex_none()
        .rounded(dp(6.0))
        .child(cover(image, 56.0, 6.0, &key, pal));
    if let Some(track) = cover_track {
        art = zoomable(art, &pal).on_click(cx.listener(move |app, _, window, cx| {
            app.zoom_cover(&key, &track, track.album.clone(), window, cx);
        }));
    }
    let rows = match subject {
        Subject::Track(track) => track_rows(app, track),
        Subject::Album(album) => album_rows(app, album),
    };

    let mut column = div().flex().flex_col().pt(dp(12.0)).pb(dp(12.0)).child(
        div()
            .flex()
            .flex_row()
            .gap(dp(12.0))
            .px(dp(16.0))
            .pt(dp(14.0))
            .pb(dp(16.0))
            .child(art)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(dp(1.0))
                    .child(
                        div()
                            .text_size(dp(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(dp(12.0))
                            .text_color(pal.text_2)
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .children(names.into_iter().enumerate().map(|(ix, name)| {
                                name.element(("props-name", ix), pal.text).max_w_full()
                            })),
                    )
                    .children(quality.map(|q| div().mt(dp(4.0)).child(quality_badge(q, pal)))),
            ),
    );
    for line in rows {
        column = column.child(match line {
            Line::Status(text) => div()
                .px(dp(16.0))
                .pb(dp(4.0))
                .text_size(dp(12.0))
                .text_color(pal.text_3)
                .child(text)
                .into_any_element(),
            Line::Row(key, value) => row(app, key, value),
        });
    }
    div()
        .id("props-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(column)
        .into_any_element()
}

enum Line {
    Status(String),
    Row(String, String),
}

fn track_rows(app: &AulosApp, track: &Track) -> Vec<Line> {
    let state = app.session.properties.track_info();
    let loaded = match state {
        Loadable::Loaded(info) => Some(info),
        _ => None,
    };
    let info = merge(loaded, known_from_track(track));
    let mut lines = Vec::new();
    match state {
        Loadable::Loading => lines.push(Line::Status(aulos_core::fl!("props-reading-file"))),
        // A browser cannot probe files: there only what the library knows is shown.
        Loadable::Failed(message) if !cfg!(target_arch = "wasm32") => {
            lines.push(Line::Status(aulos_core::fl!(
                "props-read-file-failed",
                error = message.as_str()
            )));
        }
        Loadable::Failed(_) | Loadable::Idle | Loadable::Loaded(_) => {}
    }
    let rows: Vec<(String, String)> = vec![
        (aulos_core::fl!("props-artist"), track.artist.clone()),
        (
            aulos_core::fl!("props-album"),
            text_or_dash(Some(&track.album)),
        ),
        (
            aulos_core::fl!("props-duration"),
            info.duration
                .map_or(MISSING.to_string(), format_duration_exact),
        ),
        (aulos_core::fl!("props-source"), source_label(track)),
        (
            aulos_core::fl!("props-container"),
            text_or_dash(info.container.as_ref()),
        ),
        (aulos_core::fl!("props-codec"), format_codec(&info)),
        (aulos_core::fl!("props-bitrate"), format_bitrate_line(&info)),
        (
            aulos_core::fl!("props-sample-rate"),
            info.sample_rate
                .map_or(MISSING.to_string(), format_sample_rate),
        ),
        (
            aulos_core::fl!("props-bit-depth"),
            format_bit_depth(info.bits_per_sample, info.lossless),
        ),
        (
            aulos_core::fl!("props-channels"),
            format_channels(info.channels, info.channel_layout.as_deref()),
        ),
        (aulos_core::fl!("props-size"), format_file_size(&info)),
        (
            aulos_core::fl!("props-encoder"),
            text_or_dash(info.encoder.as_ref()),
        ),
        (
            aulos_core::fl!("props-tag-formats"),
            list_or_dash(&info.tag_formats),
        ),
        (
            aulos_core::fl!("props-date"),
            text_or_dash(info.date.as_ref()),
        ),
        (
            aulos_core::fl!("props-replaygain-track"),
            text_or_dash(info.replay_gain.track_gain.as_ref()),
        ),
        (
            aulos_core::fl!("props-replaygain-album"),
            text_or_dash(info.replay_gain.album_gain.as_ref()),
        ),
        (
            aulos_core::fl!("props-location"),
            text_or_dash(info.remote_path.as_ref()),
        ),
    ];
    lines.extend(
        rows.into_iter()
            .filter(|(_, v)| !cfg!(target_arch = "wasm32") || v != MISSING)
            .map(|(k, v)| Line::Row(k, v)),
    );
    lines
}

fn album_rows(app: &AulosApp, album: &Album) -> Vec<Line> {
    let state = app.session.properties.album_summary();
    let summary = match state {
        Loadable::Loaded(summary) => Some(summary),
        _ => None,
    };
    let mut lines = Vec::new();
    match state {
        Loadable::Loading => lines.push(Line::Status(aulos_core::fl!("props-reading-files"))),
        Loadable::Failed(message) => lines.push(Line::Status(aulos_core::fl!(
            "props-read-files-failed",
            error = message.as_str()
        ))),
        Loadable::Idle | Loadable::Loaded(_) => {}
    }

    let total: std::time::Duration = album.tracks.iter().map(|t| t.duration).sum();
    let year = match summary {
        Some(s) => format_year_range(s.year_min, s.year_max),
        None => text_or_dash((album.year > 0).then(|| album.year.to_string())),
    };
    let mut rows: Vec<(String, String)> = vec![
        (aulos_core::fl!("props-artist"), album.artist.clone()),
        (aulos_core::fl!("props-year"), year),
        (
            aulos_core::fl!("props-tracks"),
            album.tracks.len().to_string(),
        ),
        (
            aulos_core::fl!("props-duration"),
            format_duration_exact(summary.map_or(total, |s| s.total_duration)),
        ),
    ];
    if let Some(s) = summary {
        let rates: Vec<String> = s
            .sample_rates
            .iter()
            .map(|r| format_sample_rate(*r))
            .collect();
        rows.push((
            aulos_core::fl!("props-size"),
            s.total_size.map_or(MISSING.to_string(), format_size),
        ));
        rows.push((aulos_core::fl!("props-formats"), list_or_dash(&s.formats)));
        rows.push((aulos_core::fl!("props-sample-rates"), list_or_dash(&rates)));
        rows.push((
            aulos_core::fl!("props-bit-depths"),
            list_or_dash(&s.bit_depths),
        ));
        rows.push((
            aulos_core::fl!("props-bitrate"),
            format_bitrate_range(s.bitrate_min_kbps, s.bitrate_max_kbps),
        ));
        if s.unprobed > 0 {
            rows.push((
                aulos_core::fl!("props-not-read"),
                aulos_core::fl!("props-not-read-count", count = s.unprobed),
            ));
        }
    }
    lines.extend(rows.into_iter().map(|(k, v)| Line::Row(k, v)));
    lines
}

/// One key/value row: a 112 dp key, the value wrapping in the rest, a hairline below.
fn row(app: &AulosApp, key: String, value: String) -> AnyElement {
    let pal = app.pal;
    div()
        .px(dp(16.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .py(dp(6.0))
                .border_b_1()
                .border_color(pal.stroke)
                .child(
                    div()
                        .flex_none()
                        .w(dp(KEY_W))
                        .text_size(dp(12.0))
                        .text_color(pal.text_2)
                        .child(key),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(dp(12.5))
                        .text_color(pal.text)
                        .child(value),
                ),
        )
        .into_any_element()
}
