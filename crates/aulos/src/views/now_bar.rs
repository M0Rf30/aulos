//! The bar at the bottom (port of `crates/aulos/src/views/now_bar.rs`): the track with its
//! quality badge, favourite and rating; transport and seek; and the side controls (queue,
//! properties, lyrics, visualizer, expand, volume). On the compact layout it is the phone's
//! player strip instead.

use std::time::Duration;

use aulos_core::config::RepeatMode;
use aulos_core::format::format_duration;
use aulos_core::library::Track;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::{Menu, Sheet};
use crate::route::Route;
use crate::theme::{Quality, dp, font_mono, radius, size};
use crate::widgets::gesture::{self, PanPhase, Swipe};
use crate::widgets::{
    AnchorProbe, ContextMenuExt, Icon, IconButton, Marquee, Part, RatingStars, TrackDrag, cover,
    icon, quality_badge,
};

use super::menus;

fn clock(d: Duration) -> String {
    format_duration(d.as_secs())
}

/// `text`, a link to `route` when there is one.
pub(super) fn page_link(text: String, route: Option<Route>, cx: &mut Context<AulosApp>) -> Part {
    match route {
        Some(route) => Part::link(
            text,
            cx.listener(move |app, _: &gpui::ClickEvent, _, cx| app.navigate(route.clone(), cx)),
        ),
        None => Part::text(text),
    }
}

/// Width of the elapsed / remaining labels: fits `−1:00:00`.
const LABEL_W: f32 = 56.0;

/// What the seek row shows of the current track: its length (zero when it has none or is a live
/// stream) and whether it is live.
fn timeline(app: &AulosApp) -> (Duration, bool) {
    match &app.session.playback.current_track {
        Some(track) if track.is_live_stream() => (Duration::ZERO, true),
        Some(track) => (track.duration, false),
        None => (Duration::ZERO, false),
    }
}

fn speaker_icon(volume: f32) -> Icon {
    if volume <= 0.001 {
        Icon::SpeakerX
    } else if volume < 0.4 {
        Icon::SpeakerLow
    } else {
        Icon::SpeakerHigh
    }
}

/// The track block: cover (opens the expanded view), title, artist with the quality badge,
/// heart and rating. Right click opens the track menu.
fn track_info(
    app: &mut AulosApp,
    track: Option<Track>,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let reduce = app.session.config.config.reduce_motion;
    let Some(track) = track else {
        return div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(12.0))
            .w(dp(width))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .size(dp(52.0))
                    .rounded(dp(radius::SM))
                    .bg(pal.surface_2)
                    .child(icon(Icon::MusicNotes, 20.0, false, pal.text_4)),
            )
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
                            .text_size(dp(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_2)
                            .child(aulos_core::fl!("nowbar-nothing-playing")),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(dp(12.5))
                            .text_color(pal.text_3)
                            .child(aulos_core::fl!("nowbar-pick-something")),
                    ),
            )
            .into_any_element();
    };
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let fav = app
        .session
        .library
        .favorite_state(Some(&track), &track.key())
        .unwrap_or(track.is_favorite);
    let current = track.rating.unwrap_or(0);

    let heart = IconButton::new(
        "nowbar-heart",
        Icon::Heart,
        if fav { accent.fill } else { pal.text_3 },
        pal.hover,
    )
    .size(24.0, 16.0)
    .tip(if fav {
        aulos_core::fl!("nowbar-favorite-remove")
    } else {
        aulos_core::fl!("nowbar-favorite-add")
    })
    .when(fav, IconButton::filled)
    .on_click(cx.listener(move |app, _, _, cx| {
        if let Some(track) = app.session.playback.current_track.clone() {
            app.toggle_favorite(&track, cx);
        }
    }));
    let this = cx.entity();
    let stars = RatingStars::new("nowbar-rating", current, cx)
        .size(20.0)
        .colors(accent.fill, pal.text_3, pal.text)
        .backdrop(pal.bg_bar)
        .on_rate(move |stars, _, cx| {
            this.update(cx, |app, cx| {
                if let Some(track) = app.session.playback.current_track.clone() {
                    app.rate(&track, stars, cx);
                }
            });
        });

    let title = page_link(track.title.clone(), app.album_route(&track), cx);
    let artist = page_link(track.artist.clone(), app.artist_route(&track), cx);
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(dp(2.0))
        .child(
            Marquee::of("nowbar-title", vec![title])
                .size(13.5, 17.0)
                .weight(FontWeight::SEMIBOLD)
                .color(pal.text)
                .bg(pal.bg_bar)
                .reduce_motion(reduce),
        );
    let mut sub = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .h(dp(17.0))
        .child(
            artist
                .element("nowbar-artist", pal.text)
                .min_w_0()
                .truncate()
                .text_size(dp(12.5))
                .text_color(pal.text_2),
        );
    if let Some(quality) = Quality::of(&track) {
        sub = sub.child(quality_badge(quality, pal));
    }
    text = text.child(sub);

    div()
        .id("nowbar-track")
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .w(dp(width))
        .on_context_menu(cx.entity(), |app, _| {
            let Some(track) = app.session.playback.current_track.clone() else {
                return Menu::new();
            };
            menus::track_menu(app, &track, Some(app.session.stop_after_armed()))
        })
        .child(
            div()
                .id("nowbar-cover")
                .flex_none()
                .cursor_pointer()
                .on_click(cx.listener(|app, _, _, cx| app.set_expanded(true, cx)))
                .child(cover(image, 52.0, radius::SM, &key, pal)),
        )
        .child(text)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(dp(2.0))
                .child(heart)
                .when(width > 300.0, |d| d.child(stars)),
        )
        .into_any_element()
}

/// Transport buttons, then the times around the seek slider.
fn transport(app: &mut AulosApp, width: f32, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let narrow = app.narrow();
    let playback = &app.session.playback;
    let playing = playback.is_playing();
    let has_track = playback.current_track.is_some();
    let config = &app.session.config.config;
    let (shuffle, repeat) = (config.shuffle, config.repeat_mode);
    let stop_after = app.session.stop_after_armed();

    let ghost = |id: &'static str, glyph: Icon, color, glyph_size: f32| {
        IconButton::new(id, glyph, color, pal.hover).size(30.0, glyph_size)
    };
    let mut buttons = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(dp(6.0))
        .h(dp(36.0))
        .child(
            ghost(
                "shuffle",
                Icon::Shuffle,
                if shuffle { accent.text } else { pal.text_2 },
                16.0,
            )
            .when(shuffle, |b| b.dot(accent.text))
            .toggled(shuffle)
            .tip(aulos_core::fl!("nowbar-shuffle"))
            .on_click(cx.listener(|app, _, _, cx| app.toggle_shuffle(cx))),
        )
        .child(
            ghost("previous", Icon::SkipBack, pal.text, 17.0)
                .filled()
                .disabled(!has_track)
                .tip(aulos_core::fl!("nowbar-previous"))
                .on_click(cx.listener(|app, _, _, cx| app.previous_track(cx))),
        )
        .child(
            IconButton::new(
                "play",
                if playing { Icon::Pause } else { Icon::Play },
                accent.on_fill,
                pal.hover,
            )
            .size(36.0, 17.0)
            .filled()
            .disc(accent.fill)
            .disabled(!has_track)
            .tip(if playing {
                aulos_core::fl!("nowbar-pause")
            } else {
                aulos_core::fl!("nowbar-play")
            })
            .on_click(cx.listener(|app, _, _, cx| app.toggle_play(cx))),
        );
    if !narrow {
        let stop = ghost("stop", Icon::Stop, pal.text_2, 15.0)
            .filled()
            .disabled(!has_track)
            .when(stop_after, |b| b.dot(accent.text))
            .tip(aulos_core::fl!("nowbar-stop"))
            .on_click(cx.listener(|app, _, _, cx| app.stop(cx)));
        buttons = buttons.child(
            div()
                .flex_none()
                .when(has_track, |d| {
                    d.on_context_menu(cx.entity(), |app, _| {
                        menus::stop_menu(app.session.stop_after_armed())
                    })
                })
                .child(stop),
        );
    }
    buttons = buttons
        .child(
            ghost("next", Icon::SkipForward, pal.text, 17.0)
                .filled()
                .disabled(!has_track)
                .tip(aulos_core::fl!("nowbar-next"))
                .on_click(cx.listener(|app, _, _, cx| app.next_track(cx))),
        )
        .child(
            ghost(
                "repeat",
                if repeat == RepeatMode::One {
                    Icon::RepeatOnce
                } else {
                    Icon::Repeat
                },
                if repeat != RepeatMode::None {
                    accent.text
                } else {
                    pal.text_2
                },
                16.0,
            )
            .when(repeat != RepeatMode::None, |b| b.dot(accent.text))
            .toggled(repeat != RepeatMode::None)
            .tip(match repeat {
                RepeatMode::None => aulos_core::fl!("nowbar-repeat"),
                RepeatMode::All => aulos_core::fl!("nowbar-repeat-all"),
                RepeatMode::One => aulos_core::fl!("nowbar-repeat-one"),
            })
            .on_click(cx.listener(|app, _, _, cx| app.cycle_repeat(cx))),
        );

    let seek_row = app.frame.seek_row.clone().cached(
        StyleRefinement::default()
            .w(dp(width.min(520.0)))
            .h(dp(16.0)),
    );

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(dp(6.0))
        .w(dp(width))
        .child(buttons)
        .child(seek_row)
        .into_any_element()
}

/// Queue, properties, lyrics, visualizer, expand, and the volume.
fn side_controls(app: &mut AulosApp, width: f32, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let narrow = app.narrow();
    let sheet = app.sheet;
    let volume = app.current_volume();
    let muted = volume <= 0.001;
    let speaker = speaker_icon(volume);
    let volume_open = app.views.chrome.volume_open;

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(dp(2.0))
        .w(dp(width))
        .child(
            // Tracks dropped on the button join the queue.
            div()
                .id("queue-drop")
                .on_drag_over::<TrackDrag>(move |s, _, _, _| s.bg(pal.surface_sel).rounded(dp(6.0)))
                .on_drop(cx.listener(|app, drag: &TrackDrag, _, cx| {
                    menus::drop_on_queue(app, drag, cx);
                }))
                .child(
                    IconButton::toggle("queue", Icon::Queue, sheet == Some(Sheet::Queue), cx)
                        .size(30.0, 16.0)
                        .tip(aulos_core::fl!("nowbar-queue"))
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_sheet(Sheet::Queue, cx))),
                ),
        )
        .child(
            IconButton::ghost("lyrics", Icon::MicrophoneStage, cx)
                .size(30.0, 16.0)
                .tip(aulos_core::fl!("nowbar-lyrics"))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.views.expanded.show_lyrics = true;
                    app.set_expanded(true, cx);
                })),
        );
    if !narrow {
        row = row.child(
            IconButton::toggle(
                "properties",
                Icon::Info,
                sheet == Some(Sheet::Properties),
                cx,
            )
            .size(30.0, 16.0)
            .tip(aulos_core::fl!("nowbar-properties"))
            .on_click(cx.listener(|app, _, _, cx| {
                if app.sheet == Some(Sheet::Properties) {
                    app.close_sheet(cx);
                    return;
                }
                if let Some(track) = app.session.playback.current_track.clone() {
                    let effect = app.session.open_track_properties(track);
                    app.run(effect, cx);
                }
                app.open_sheet(Sheet::Properties, cx);
            })),
        );
        if crate::viz::supported() {
            row = row.child(
                IconButton::ghost("visualizer", Icon::Waveform, cx)
                    .size(30.0, 16.0)
                    .tip(aulos_core::fl!("nowbar-visualizer"))
                    .on_click(cx.listener(|app, _, _, cx| app.set_visualizer(true, cx))),
            );
        }
    }
    row = row.child(
        IconButton::ghost("expand", Icon::ArrowsOutSimple, cx)
            .size(30.0, 16.0)
            .tip(aulos_core::fl!("nowbar-expand"))
            .on_click(cx.listener(|app, _, _, cx| app.set_expanded(true, cx))),
    );
    row = row.child(div().w(dp(4.0)));

    let speaker_color = if muted { pal.danger } else { pal.text_2 };
    let mut speaker_btn = IconButton::new("mute", speaker, speaker_color, pal.hover)
        .size(30.0, 16.0)
        .tip(if narrow {
            aulos_core::fl!("nowbar-volume")
        } else {
            aulos_core::fl!("nowbar-mute")
        });
    speaker_btn = if narrow {
        speaker_btn.on_click(cx.listener(|app, _, _, cx| {
            let state = &mut app.views.chrome;
            state.volume_open = !state.volume_open;
            cx.notify();
        }))
    } else {
        speaker_btn.on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx)))
    };
    // The popover closes on a press outside it, which must not include the button that
    // toggles it: its click would open it again.
    let speaker_probe = AnchorProbe::new();
    row = row.child(
        div()
            .relative()
            .flex_none()
            .child(speaker_probe.element())
            .child(speaker_btn),
    );
    if !narrow {
        row = row.child(
            div()
                .w(dp(84.0))
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(app.volume.clone()),
        );
    } else if volume_open {
        let this = cx.entity();
        row = row.child(
            div()
                .id("nowbar-volume-popover")
                .absolute()
                .bottom(dp(size::NOW_BAR - 4.0))
                .right(dp(0.0))
                .w(dp(180.0))
                .h(dp(40.0))
                .px(dp(10.0))
                .rounded(dp(radius::LG))
                .bg(pal.surface_3)
                .border_1()
                .border_color(pal.stroke_strong)
                .shadow_md()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .occlude()
                .on_mouse_down_out(move |event, _, cx| {
                    if speaker_probe.bounds().contains(&event.position) {
                        return;
                    }
                    this.update(cx, |app, cx| {
                        app.views.chrome.volume_open = false;
                        cx.notify();
                    });
                })
                .child(
                    IconButton::new("mute-popover", speaker, speaker_color, pal.hover)
                        .size(28.0, 16.0)
                        .tip(if muted {
                            aulos_core::fl!("nowbar-unmute")
                        } else {
                            aulos_core::fl!("nowbar-mute")
                        })
                        .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
                )
                .child(div().flex_1().child(app.volume.clone())),
        );
    }
    row.relative().into_any_element()
}

/// The seek row: elapsed time, the seek slider and the time left. Its own view (`Position`),
/// the only part of the window the playback clock renders.
pub fn seek_row(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let (duration, live) = timeline(app);
    let position = app.shown_position();
    let fraction = if duration.is_zero() {
        0.0
    } else {
        (position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    app.seek.update(cx, |s, cx| {
        s.set_value(fraction, cx);
        s.set_enabled(!duration.is_zero() && !live, cx);
    });
    let (dragging, held) = {
        let seek = app.seek.read(cx);
        (seek.dragging(), seek.value())
    };
    let position = app.shown_position();
    let shown = if dragging {
        duration.mul_f32(held)
    } else {
        position
    };
    let elapsed = if live {
        aulos_core::fl!("nowbar-live")
    } else {
        clock(shown)
    };
    let remaining = if live || duration < Duration::from_secs(1) {
        String::new()
    } else {
        format!("\u{2212}{}", clock(duration.saturating_sub(shown)))
    };
    let mono = |text: String, right: bool| {
        let d = div()
            .w(dp(LABEL_W))
            .flex_none()
            .font_family(font_mono())
            .text_size(dp(11.0))
            .text_color(pal.text_2)
            .child(text);
        if right { d } else { d.text_right() }
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .size_full()
        .child(mono(elapsed, false))
        .child(div().flex_1().child(app.seek.clone()))
        .child(mono(remaining, true))
        .into_any_element()
}

/// The phone strip's progress rail: a hairline along its top edge.
pub fn rail(app: &AulosApp) -> AnyElement {
    let (duration, _) = timeline(app);
    let fraction = if duration.is_zero() {
        0.0
    } else {
        (app.shown_position().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    div()
        .size_full()
        .bg(app.pal.surface_2)
        .child(
            div()
                .h_full()
                .w(gpui::relative(fraction))
                .bg(app.accent.fill),
        )
        .into_any_element()
}

/// The bar at the bottom: the now bar, or the phone's player strip over its tab bar.
pub fn bars(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let volume = app.current_volume();
    app.volume.update(cx, |s, cx| s.set_value(volume, cx));
    if app.compact() {
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(render_compact(app, cx))
            .child(super::tabbar::render(app, cx))
            .into_any_element()
    } else {
        render(app, window, cx)
    }
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let track = app.session.playback.current_track.clone();

    // Columns: gap 16; wide splits what is left 1 : 1.3 : 1, narrow gives the controls a fixed
    // width and the rest 2.2 : 1.2.
    let gap = 16.0;
    let inner = app.width - 12.0 - 16.0;
    let (left_w, mid_w, right_w) = if app.narrow() {
        let right = 3.0 * 30.0 + 2.0 * 2.0 + 6.0 + 30.0;
        let flex = inner - 2.0 * gap - right;
        (flex / 2.2, flex * 1.2 / 2.2, right)
    } else {
        let flex = inner - 2.0 * gap;
        (flex / 3.3, flex * 1.3 / 3.3, flex / 3.3)
    };
    let left = track_info(app, track, left_w.max(0.0), cx);
    let mid = transport(app, mid_w.max(0.0), cx);
    let right = side_controls(app, right_w.max(0.0), cx);

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(gap))
        .w_full()
        .h(dp(size::NOW_BAR))
        .flex_none()
        .pl(dp(12.0))
        .pr(dp(16.0))
        .bg(pal.bg_bar)
        .border_t_1()
        .border_color(pal.stroke)
        .child(left)
        .child(mid)
        .child(right)
        .into_any_element()
}

/// The compact layout's player strip: cover and title (tap opens the full player), play/pause,
/// next, and a hairline progress rail on top.
pub fn render_compact(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let track = app.session.playback.current_track.clone();
    let has_track = track.is_some();
    let playing = app.session.playback.is_playing();

    let info = match &track {
        Some(track) => {
            let key = track.cover_key();
            let image = app.covers.thumb(&key, &app.session.library.covers, cx);
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(dp(10.0))
                .child(cover(image, 44.0, radius::SM, &key, pal))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(12.0))
                                .text_color(pal.text_2)
                                .child(track.artist.clone()),
                        ),
                )
        }
        None => div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(dp(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_none()
                    .size(dp(44.0))
                    .rounded(dp(radius::SM))
                    .bg(pal.surface_2)
                    .child(icon(Icon::MusicNotes, 20.0, false, pal.text_4)),
            )
            .child(
                div()
                    .truncate()
                    .text_size(dp(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_2)
                    .child(aulos_core::fl!("nowbar-nothing-playing")),
            ),
    };
    // A tap opens the expanded view; on touch a swipe up does too, a swipe sideways skips, and
    // a long press opens the track's menu.
    let info = info
        .id("mini-open")
        .relative()
        .cursor_pointer()
        .when(has_track, |d| {
            let this = cx.entity();
            d.on_click(cx.listener(|app, _, _, cx| app.set_expanded(true, cx)))
                .on_context_menu(this.clone(), |app, _| {
                    let Some(track) = app.session.playback.current_track.clone() else {
                        return Menu::new();
                    };
                    menus::track_menu(app, &track, Some(app.session.stop_after_armed()))
                })
                .child(gesture::pan_zone(
                    "bar-swipe",
                    None,
                    |_| true,
                    move |update, _, cx| {
                        if let PanPhase::Ended(release) = update.phase {
                            let swipe = release.swipe();
                            log::debug!(target: "aulos::touch", "now bar released: {swipe:?}");
                            this.update(cx, |app, cx| match swipe {
                                Some(Swipe::Up) => app.set_expanded(true, cx),
                                Some(Swipe::Left) => app.next_track(cx),
                                Some(Swipe::Right) => app.previous_track(cx),
                                _ => {}
                            });
                        }
                    },
                ))
        });

    let play = IconButton::new(
        "mini-play",
        if playing { Icon::Pause } else { Icon::Play },
        if has_track {
            accent.on_fill
        } else {
            pal.text_4
        },
        pal.hover,
    )
    .size(size::TOUCH, 17.0)
    .filled()
    .disc(if has_track {
        accent.fill
    } else {
        pal.surface_2
    })
    .disabled(!has_track)
    .tip(if playing {
        aulos_core::fl!("nowbar-pause")
    } else {
        aulos_core::fl!("nowbar-play")
    })
    .on_click(cx.listener(|app, _, _, cx| app.toggle_play(cx)));
    let next = IconButton::new(
        "mini-next",
        Icon::SkipForward,
        if has_track { pal.text } else { pal.text_4 },
        pal.hover,
    )
    .size(size::TOUCH, 18.0)
    .filled()
    .disabled(!has_track)
    .tip(aulos_core::fl!("nowbar-next"))
    .on_click(cx.listener(|app, _, _, cx| app.next_track(cx)));

    div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .w_full()
        .h(dp(size::MINI_BAR))
        .flex_none()
        .px(dp(12.0))
        .bg(pal.bg_bar)
        .border_t_1()
        .border_color(pal.stroke)
        .child(
            app.frame.rail.clone().cached(
                StyleRefinement::default()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(dp(2.0)),
            ),
        )
        .child(info)
        .child(play)
        .child(next)
        .into_any_element()
}
