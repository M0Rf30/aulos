//! The bar at the bottom: current track, transport, seek and volume.

use std::time::Duration;

use aulos_core::config::RepeatMode;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Styled, div, px, relative,
};

use crate::app::{AulosApp, Route};
use crate::theme::{FONT_MONO, radius, size, sp};
use crate::widgets::{Icon, IconButton, cover};

fn clock(d: Duration) -> String {
    aulos_core::format::format_duration(d.as_secs())
}

pub fn render(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let accent = app.accent;
    let playback = &app.session.playback;
    let playing = playback.is_playing();
    let position = playback.position;
    let (title, artist, duration, has_track) = match &playback.current_track {
        Some(t) => (
            t.title.clone(),
            t.artist.clone(),
            if t.is_live_stream() {
                Duration::ZERO
            } else {
                t.duration
            },
            true,
        ),
        None => (
            aulos_core::fl!("nowbar-nothing-playing"),
            aulos_core::fl!("nowbar-pick-something"),
            Duration::ZERO,
            false,
        ),
    };
    let config = &app.session.config.config;
    let (shuffle, repeat) = (config.shuffle, config.repeat_mode);
    let image = app.now_playing_key().and_then(|k| app.cover_image(&k));

    // The seek rail follows playback unless the user holds it.
    let fraction = if duration.is_zero() {
        0.0
    } else {
        (position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
    };
    app.seek.update(cx, |s, cx| {
        s.set_value(fraction, cx);
        s.set_enabled(!duration.is_zero(), cx);
    });
    let (dragging, held) = {
        let seek = app.seek.read(cx);
        (seek.dragging(), seek.value())
    };
    let shown = if dragging {
        duration.mul_f32(held)
    } else {
        position
    };
    let volume = app.current_volume();
    app.volume.update(cx, |s, cx| s.set_value(volume, cx));

    let ghost = |id: &'static str, icon: Icon, on: bool| {
        IconButton::new(
            id,
            icon,
            if on { accent.text } else { pal.text_2 },
            pal.hover,
        )
    };
    let transport = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(sp::S4))
        .child(
            ghost("shuffle", Icon::Shuffle, shuffle)
                .on_click(cx.listener(|app, _, _, cx| app.toggle_shuffle(cx))),
        )
        .child(
            ghost("previous", Icon::SkipBack, false)
                .filled()
                .on_click(cx.listener(|app, _, _, cx| app.previous_track(cx))),
        )
        .child(
            IconButton::new(
                "play",
                if playing { Icon::Pause } else { Icon::Play },
                accent.on_fill,
                pal.hover,
            )
            .size(36.0, 18.0)
            .filled()
            .disc(accent.fill)
            .disabled(!has_track)
            .on_click(cx.listener(|app, _, _, cx| app.toggle_play(cx))),
        )
        .child(
            ghost("stop", Icon::Stop, false)
                .filled()
                .disabled(!has_track)
                .on_click(cx.listener(|app, _, _, cx| app.stop(cx))),
        )
        .child(
            ghost("next", Icon::SkipForward, false)
                .filled()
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
                repeat != RepeatMode::None,
            )
            .on_click(cx.listener(|app, _, _, cx| app.cycle_repeat(cx))),
        );

    let mono = |text: String| {
        div()
            .w(px(44.0))
            .flex_none()
            .font_family(FONT_MONO)
            .text_size(px(11.0))
            .text_color(pal.text_3)
            .child(text)
    };
    let remaining = if duration.is_zero() {
        String::new()
    } else {
        format!("−{}", clock(duration.saturating_sub(shown)))
    };
    let seek_row = div()
        .flex()
        .items_center()
        .gap(px(sp::S4))
        .w_full()
        .child(mono(clock(shown)).text_right())
        .child(div().flex_1().child(app.seek.clone()))
        .child(mono(remaining));

    let speaker = if volume <= 0.001 {
        Icon::SpeakerX
    } else if volume < 0.5 {
        Icon::SpeakerLow
    } else {
        Icon::SpeakerHigh
    };
    let mute_tip_active = volume <= 0.001;

    let left = div()
        .flex()
        .items_center()
        .gap(px(sp::S6))
        .w(relative(0.3))
        .min_w_0()
        .child(cover(image, 52.0, radius::SM, pal.surface_hi, pal.text_5))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(match &app.notice {
                    Some(notice) => div()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(pal.danger)
                        .child(notice.clone()),
                    None => div()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(pal.text_2)
                        .child(artist),
                }),
        );
    let middle = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .w(relative(0.4))
        .child(transport)
        .child(seek_row);
    let right = div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(sp::S4))
        .w(relative(0.3))
        .child(
            IconButton::new("visualizer", Icon::Waveform, pal.text_2, pal.hover)
                .on_click(cx.listener(|app, _, _, cx| app.navigate(Route::Visualizer, cx))),
        )
        .child(
            IconButton::new(
                "mute",
                speaker,
                if mute_tip_active {
                    pal.text_4
                } else {
                    pal.text_2
                },
                pal.hover,
            )
            .filled()
            .on_click(cx.listener(|app, _, _, cx| app.toggle_mute(cx))),
        )
        .child(div().w(px(84.0)).flex_none().child(app.volume.clone()));

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(sp::S7))
        .w_full()
        .h(px(size::NOW_BAR))
        .flex_none()
        .px(px(sp::S7))
        .bg(pal.bg_bar)
        .border_t_1()
        .border_color(pal.stroke)
        .child(left)
        .child(middle)
        .child(right)
        .into_any_element()
}
