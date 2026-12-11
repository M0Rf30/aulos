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
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::Sheet;
use crate::theme::{Quality, dp, font_mono, radius, size};
use crate::widgets::gesture::{self, PanPhase, Swipe};
use crate::widgets::{
    ContextMenuExt, Icon, IconButton, Marquee, RatingStars, cover, icon, quality_badge,
};

use super::menus;

fn clock(d: Duration) -> String {
    format_duration(d.as_secs())
}

/// Width of the elapsed / remaining labels: fits `−1:00:00`.
const LABEL_W: f32 = 56.0;

/// Syncs the shared seek and volume sliders with the player.
fn sync_sliders(app: &mut AulosApp, duration: Duration, live: bool, cx: &mut Context<AulosApp>) {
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
    let volume = app.current_volume();
    app.volume.update(cx, |s, cx| s.set_value(volume, cx));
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

    let heart_track = track.clone();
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
    .on_click(cx.listener(move |app, _, _, cx| app.toggle_favorite(&heart_track, cx)));
    let rate_track = track.clone();
    let this = cx.entity();
    let stars = RatingStars::new("nowbar-rating", current, cx)
        .size(20.0)
        .colors(accent.fill, pal.text_3, pal.text)
        .backdrop(pal.bg_bar)
        .on_rate(move |stars, _, cx| {
            let track = rate_track.clone();
            this.update(cx, |app, cx| app.rate(&track, stars, cx));
        });

    let menu_track = track.clone();
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(dp(2.0))
        .child(
            Marquee::new("nowbar-title", track.title.clone())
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
            div()
                .min_w_0()
                .truncate()
                .text_size(dp(12.5))
                .text_color(pal.text_2)
                .child(track.artist.clone()),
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
        .on_context_menu(cx.entity(), move |app, _| {
            menus::track_menu(
                app,
                &menu_track,
                Some(aulos_core::player::party::stop_after_flag()),
            )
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
fn transport(
    app: &mut AulosApp,
    track_live: bool,
    duration: Duration,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let narrow = app.narrow();
    let playback = &app.session.playback;
    let playing = playback.is_playing();
    let has_track = playback.current_track.is_some();
    let config = &app.session.config.config;
    let (shuffle, repeat) = (config.shuffle, config.repeat_mode);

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
        buttons = buttons.child(
            ghost("stop", Icon::Stop, pal.text_2, 15.0)
                .filled()
                .disabled(!has_track)
                .tip(aulos_core::fl!("nowbar-stop"))
                .on_click(cx.listener(|app, _, _, cx| app.stop(cx))),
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
            .tip(aulos_core::fl!("nowbar-repeat"))
            .on_click(cx.listener(|app, _, _, cx| app.cycle_repeat(cx))),
        );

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
    let elapsed = if track_live {
        aulos_core::fl!("nowbar-live")
    } else {
        clock(shown)
    };
    let remaining = if track_live || duration < Duration::from_secs(1) {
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
    let seek_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .w(dp(width.min(520.0)))
        .h(dp(16.0))
        .child(mono(elapsed, false))
        .child(div().flex_1().child(app.seek.clone()))
        .child(mono(remaining, true));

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
            IconButton::toggle("queue", Icon::Queue, sheet == Some(Sheet::Queue), cx)
                .size(30.0, 16.0)
                .tip(aulos_core::fl!("nowbar-queue"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_sheet(Sheet::Queue, cx))),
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
        if crate::viz::SUPPORTED {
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
    row = row.child(speaker_btn);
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
                .on_mouse_down_out(move |_, _, cx| {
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

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let track = app.session.playback.current_track.clone();
    let live = track.as_ref().is_some_and(Track::is_live_stream);
    let duration = match &track {
        Some(t) if !live => t.duration,
        _ => Duration::ZERO,
    };
    sync_sliders(app, duration, live, cx);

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
    let mid = transport(app, live, duration, mid_w.max(0.0), cx);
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
    let live = track.as_ref().is_some_and(Track::is_live_stream);
    let duration = track.as_ref().map_or(Duration::ZERO, |t| t.duration);
    let fraction = if live || duration.is_zero() {
        0.0
    } else {
        (app.shown_position().as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };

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
    let info =
        info.id("mini-open")
            .relative()
            .cursor_pointer()
            .when_some(track.clone(), |d, track| {
                let this = cx.entity();
                d.on_click(cx.listener(|app, _, _, cx| app.set_expanded(true, cx)))
                    .on_context_menu(this.clone(), move |app, _| {
                        menus::track_menu(
                            app,
                            &track,
                            Some(aulos_core::player::party::stop_after_flag()),
                        )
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
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(dp(2.0))
                .bg(pal.surface_2)
                .child(div().h_full().w(gpui::relative(fraction)).bg(accent.fill)),
        )
        .child(info)
        .child(play)
        .child(next)
        .into_any_element()
}
