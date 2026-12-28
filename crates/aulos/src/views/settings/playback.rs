//! The Playback and Equalizer sections.

use std::sync::{Arc, LazyLock};

use aulos_core::config::{AutoPlayMode, ReplayGainMode};
use aulos_core::headphones;
use aulos_core::player::parametric::HeadphoneProfile;
use aulos_core::player::response::Response;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, ColorExt as _, Context, Div, FontWeight, Image, ImageFormat, InteractiveElement,
    IntoElement, PaintQuad, ParentElement, PathBuilder, Rgba, Role, StatefulInteractiveElement,
    Styled, canvas, div, img, point, px, size,
};

use super::controls::{Env, heading, note, section, seg_row, select_row, slider_row, toggle_row};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::theme::{dp, font_mono, radius};
use crate::widgets::{
    AnchorProbe, ControlExt as _, Icon, InputField, Pill, PillKind, TextField, icon,
};

/// Most genre suggestions listed by the party-mode "+ Genre" menu.
const MAX_GENRE_SUGGESTIONS: usize = 60;

const REPLAY_GAIN: [ReplayGainMode; 4] = [
    ReplayGainMode::Off,
    ReplayGainMode::Track,
    ReplayGainMode::Album,
    ReplayGainMode::Auto,
];

const AUTO_PLAY: [AutoPlayMode; 3] = [
    AutoPlayMode::Off,
    AutoPlayMode::Random,
    AutoPlayMode::Similar,
];

fn replay_gain_label(mode: ReplayGainMode) -> String {
    match mode {
        ReplayGainMode::Off => aulos_core::fl!("replay-gain-off"),
        ReplayGainMode::Track => aulos_core::fl!("replay-gain-track"),
        ReplayGainMode::Album => aulos_core::fl!("replay-gain-album"),
        ReplayGainMode::Auto => aulos_core::fl!("replay-gain-auto"),
    }
}

fn auto_play_label(mode: AutoPlayMode) -> String {
    match mode {
        AutoPlayMode::Off => aulos_core::fl!("auto-play-off"),
        AutoPlayMode::Random => aulos_core::fl!("auto-play-random"),
        AutoPlayMode::Similar => aulos_core::fl!("auto-play-similar"),
    }
}

/// Crossfade length picked by the slider at fraction `f` (0 to 12 s in half-second steps).
pub fn crossfade_of(f: f32) -> f32 {
    (f * 12.0 * 2.0).round() / 2.0
}

/// Fade length picked by the slider at fraction `f` (0 to the maximum in tenths of a second).
pub fn fade_of(f: f32) -> f32 {
    let max = playcore::fade::MAX_FADE_SECS;
    (f * max * 10.0).round() / 10.0
}

/// Pre-amp gain in dB picked by the slider at fraction `f` (-20 to +10 dB in half-dB steps).
pub fn preamp_of(f: f32) -> f32 {
    ((f * 30.0 - 20.0) * 2.0).round() / 2.0
}

/// Band gain in dB picked at fraction `f` from the top of the band (+12 to -12 dB).
pub fn band_of(f: f32) -> f32 {
    ((12.0 - f * 24.0) * 2.0).round() / 2.0
}

pub fn view(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let cfg = &app.session.config.config;
    let (gapless, stop_after, crossfade, fade, replay, auto, party) = (
        cfg.gapless,
        cfg.stop_after_current,
        cfg.crossfade_duration_secs,
        cfg.fade_duration_secs,
        cfg.replay_gain_mode,
        cfg.auto_play_mode,
        cfg.party_mode,
    );
    let max_fade = playcore::fade::MAX_FADE_SECS;
    env.f
        .crossfade
        .update(cx, |s, cx| s.set_value(crossfade / 12.0, cx));
    env.f
        .fade
        .update(cx, |s, cx| s.set_value(fade / max_fade, cx));

    let secs_label = |v: f32| {
        if v < 0.05 {
            aulos_core::fl!("settings-off")
        } else {
            aulos_core::fl!("settings-seconds", value = format!("{v:.1}"))
        }
    };
    let replay_at = REPLAY_GAIN.iter().position(|m| *m == replay).unwrap_or(0);
    let auto_at = AUTO_PLAY.iter().position(|m| *m == auto).unwrap_or(0);

    section(heading(env, aulos_core::fl!("settings-playback"), "").mb(dp(6.0)))
        .children(output_device_row(app, env, cx))
        .child(toggle_row(
            env,
            "set-gapless",
            aulos_core::fl!("settings-gapless-title"),
            aulos_core::fl!("settings-gapless-desc"),
            false,
            gapless,
            |app, on, _, _| app.session.set_gapless(on),
        ))
        .child(toggle_row(
            env,
            "set-stop-after",
            aulos_core::fl!("settings-stop-after-title"),
            aulos_core::fl!("settings-stop-after-desc"),
            false,
            stop_after,
            |app, on, _, _| app.session.set_stop_after_each_track(on),
        ))
        // The browser's audio output has neither.
        .when(cfg!(not(target_arch = "wasm32")), |d| {
            d.child(slider_row(
                env,
                aulos_core::fl!("settings-crossfade-title"),
                aulos_core::fl!("settings-crossfade-desc"),
                &env.f.crossfade,
                secs_label(crossfade),
            ))
            .child(slider_row(
                env,
                aulos_core::fl!("settings-fade-title"),
                aulos_core::fl!("settings-fade-desc"),
                &env.f.fade,
                secs_label(fade),
            ))
        })
        .child(seg_row(
            env,
            "replaygain",
            "ReplayGain",
            aulos_core::fl!("settings-replaygain-desc"),
            REPLAY_GAIN.iter().map(|m| replay_gain_label(*m)).collect(),
            replay_at,
            |app, i, _, cx| {
                let effect = app.session.set_replay_gain_mode(REPLAY_GAIN[i]);
                app.run(effect, cx);
                app.session.config.save();
            },
        ))
        .child(seg_row(
            env,
            "autoplay",
            aulos_core::fl!("settings-autoplay-title"),
            aulos_core::fl!("settings-autoplay-desc"),
            AUTO_PLAY.iter().map(|m| auto_play_label(*m)).collect(),
            auto_at,
            |app, i, _, _| {
                app.session.set_auto_play_mode(AUTO_PLAY[i]);
                app.session.config.save();
            },
        ))
        .child(toggle_row(
            env,
            "set-party",
            aulos_core::fl!("settings-party-title"),
            aulos_core::fl!("settings-party-desc"),
            false,
            party,
            |app, on, _, cx| {
                let update = app.session.set_party_mode(on);
                app.run(update, cx);
                app.session.config.save();
            },
        ))
        .child(party_genres(app, env, cx))
}

/// The audio output picker: "System default" and the devices of the last scan
/// (rescanned off the UI thread when the list is old). The browser and
/// Android have no choice to offer.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn output_device_row(_: &mut AulosApp, _: &Env, _: &mut Context<AulosApp>) -> Option<Div> {
    None
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn output_device_row(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Option<Div> {
    let scan = app.session.scan_output_devices();
    app.run(scan, cx);
    let default = aulos_core::fl!("settings-output-device-default");
    let devices = app
        .session
        .playback
        .output_devices
        .as_deref()
        .unwrap_or(&[]);
    let configured = app.session.config.config.output_device.clone();
    let current = match &configured {
        None => default.clone(),
        // A device that is gone (an unplugged DAC) still shows what is set.
        Some(id) => devices
            .iter()
            .find(|d| &d.id == id)
            .map_or_else(|| id.clone(), |d| d.description.clone()),
    };
    let options = std::iter::once(default)
        .chain(devices.iter().map(|d| d.description.clone()))
        .collect();
    Some(select_row(
        env,
        "set-output-device",
        aulos_core::fl!("settings-output-device-title"),
        aulos_core::fl!("settings-output-device-desc"),
        current,
        options,
        |app, i, _, _| {
            let device = i
                .checked_sub(1)
                .and_then(|n| app.session.playback.output_devices.as_ref()?.get(n))
                .map(|d| d.id.clone());
            app.session.set_output_device(device);
        },
    ))
}

fn party_genres(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    let picked = app.session.config.config.party_genres.clone();
    let mut chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(6.0))
        .mt(dp(10.0));
    for (i, genre) in picked.iter().enumerate() {
        let genre_for_click = genre.clone();
        chips = chips.child(
            div()
                .id(("party-genre", i))
                .control(&pal, Role::Button)
                .aria_label(format!("{}: {genre}", aulos_core::fl!("remove")))
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(6.0))
                .h(dp(26.0))
                .pl(dp(10.0))
                .pr(dp(8.0))
                .rounded(dp(13.0))
                .bg(pal.surface_sel)
                .hover_style(move |s| s.bg(pal.surface_hi))
                .cursor_pointer()
                .text_size(dp(12.5))
                .text_color(pal.text)
                .child(genre.clone())
                .child(icon(Icon::X, 11.0, false, pal.text_3))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.session.toggle_party_genre(genre_for_click.clone());
                    app.session.config.save();
                    cx.notify();
                })),
        );
    }
    let probe = AnchorProbe::new();
    let probe_for_click = probe.clone();
    let add = div()
        .id("party-genre-add")
        .control(&pal, Role::Button)
        .aria_label(aulos_core::fl!("genre-label"))
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(6.0))
        .h(dp(26.0))
        .pl(dp(10.0))
        .pr(dp(10.0))
        .rounded(dp(13.0))
        .border_1()
        .border_color(pal.stroke_strong)
        .hover_style(move |s| s.border_color(pal.text_3))
        .cursor_pointer()
        .text_size(dp(12.5))
        .text_color(pal.text_2)
        .child(probe.element())
        .child(icon(Icon::Plus, 11.0, false, pal.text_2))
        .child(aulos_core::fl!("genre-label"))
        .on_click(cx.listener(move |app, _, window, cx| {
            let picked = &app.session.config.config.party_genres;
            let genres: Vec<String> = app
                .session
                .library
                .genres
                .iter()
                .filter(|g| !picked.contains(g))
                .take(MAX_GENRE_SUGGESTIONS)
                .cloned()
                .collect();
            let mut menu = Menu::new().width(200.0);
            if genres.is_empty() {
                menu = menu.item(
                    MenuItem::new(None, aulos_core::fl!("settings-party-no-more-genres"))
                        .enabled(false),
                );
            }
            for genre in genres {
                menu = menu.item(MenuItem::new(None, genre.clone()).on_select(
                    move |app, _, cx| {
                        app.session.toggle_party_genre(genre);
                        app.session.config.save();
                        cx.notify();
                    },
                ));
            }
            app.open_menu(
                menu,
                MenuAnchor::Below(probe_for_click.bounds()),
                window,
                cx,
            );
        }));
    chips = chips.child(add);
    chips
}

// ----------------------------------------------------------------- equalizer

pub const EQ_FREQS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

/// The range of the bands and of their graph, in dB either way.
const EQ_RANGE_DB: f32 = 12.0;
/// Height of the graph the band sliders sit on, and the space above and below their travel.
const EQ_GRAPH_H: f32 = 200.0;
const EQ_GRAPH_INSET: f32 = 6.0;
const EQ_GRAPH_POINTS: usize = 121;

/// A response as fractions from the top of the graph, evenly spaced along it. The ten columns
/// are an octave wide each, so every band's centre falls on its slider.
fn curve(response: &Response) -> Vec<f32> {
    (0..EQ_GRAPH_POINTS)
        .map(|i| {
            let column = i as f64 / (EQ_GRAPH_POINTS - 1) as f64 * 10.0 - 0.5;
            let db = response.db_at(31.25 * column.exp2()) as f32;
            ((EQ_RANGE_DB - db) / (2.0 * EQ_RANGE_DB)).clamp(0.0, 1.0)
        })
        .collect()
}

/// The graph behind the band sliders: the grid, the equalizer's curve filled from the zero line
/// and the headphone correction's as a line.
fn eq_graph(
    bands: Vec<f32>,
    correction: Option<Vec<f32>>,
    color: Rgba,
    correction_color: Rgba,
    grid: Rgba,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let unit = f32::from(window.rem_size()) / 16.0;
            let inset = px(EQ_GRAPH_INSET * unit);
            let height = bounds.size.height - inset * 2.0;
            let at =
                |x: f32, y: f32| bounds.origin + point(bounds.size.width * x, inset + height * y);
            for y in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let line = size(bounds.size.width, px(1.0));
                window.paint_quad(PaintQuad::new(Bounds::new(at(0.0, y), line)).background(grid));
            }
            let trace = |path: &mut PathBuilder, values: &[f32]| {
                let last = (values.len() - 1) as f32;
                for (i, &y) in values.iter().enumerate() {
                    let to = at(i as f32 / last, y);
                    if i == 0 {
                        path.move_to(to);
                    } else {
                        path.line_to(to);
                    }
                }
            };
            let mut area = PathBuilder::fill();
            trace(&mut area, &bands);
            area.line_to(at(1.0, 0.5));
            area.line_to(at(0.0, 0.5));
            area.close();
            if let Ok(area) = area.build() {
                window.paint_path(area, color.opacity(0.14));
            }
            let lines = correction
                .iter()
                .map(|values| (values, 1.5, correction_color));
            for (values, width, color) in lines.chain([(&bands, 2.0, color)]) {
                let mut line = PathBuilder::stroke(px(width * unit));
                trace(&mut line, values);
                if let Ok(line) = line.build() {
                    window.paint_path(line, color);
                }
            }
        },
    )
    .absolute()
    .size_full()
}

pub fn equalizer(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    let cfg = &app.session.config.config;
    let (enabled, preamp) = (cfg.equalizer_enabled, cfg.equalizer_preamp);
    let bands: Vec<f32> = cfg.equalizer_bands.clone();
    let correction = cfg.headphone_profile.as_ref().map(Response::of_profile);

    let names: Vec<String> = app
        .session
        .equalizer
        .all_presets
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let active = app.session.equalizer.active_preset_name.clone();
    let dirty = app.session.equalizer.dirty;
    let current = match (&active, dirty) {
        (Some(n), false) => n.clone(),
        (Some(n), true) => aulos_core::fl!("settings-eq-modified", name = n.as_str()),
        (None, _) => aulos_core::fl!("settings-eq-custom"),
    };

    env.f
        .preamp
        .update(cx, |s, cx| s.set_value((preamp + 20.0) / 30.0, cx));
    let band_fill = if enabled { env.accent.fill } else { pal.text_3 };
    let mut sliders = div().relative().size_full().flex().flex_row();
    let mut gains = div().w_full().flex().flex_row();
    let mut freqs = div().w_full().flex().flex_row();
    let cell = |text: String, color: Rgba| {
        div()
            .flex_1()
            .min_w_0()
            .h(dp(16.0))
            .text_center()
            .whitespace_nowrap()
            .font_family(font_mono())
            .text_size(dp(10.5))
            .text_color(color)
            .child(text)
    };
    for (i, label) in EQ_FREQS.iter().enumerate() {
        let gain = bands.get(i).copied().unwrap_or(0.0);
        let slider = env.f.bands[i].clone();
        slider.update(cx, |s, cx| {
            s.set_value((EQ_RANGE_DB - gain) / (2.0 * EQ_RANGE_DB), cx);
            s.set_colors(band_fill, pal.text, pal.track, pal.stroke_strong, cx);
        });
        sliders = sliders.child(div().flex_1().min_w_0().h_full().child(slider));
        let reading = if gain == 0.0 {
            "0".to_owned()
        } else if env.compact {
            format!("{gain:+.0}")
        } else {
            format!("{gain:+.1}")
        };
        gains = gains.child(cell(
            reading,
            if gain == 0.0 { pal.text_3 } else { pal.text_1 },
        ));
        freqs = freqs.child(cell((*label).to_owned(), pal.text_3));
    }
    let graph = eq_graph(
        curve(&Response::of_bands(&bands)),
        correction.as_ref().map(curve),
        band_fill,
        pal.text_2,
        pal.line,
    );
    let mut scale = div()
        .flex_none()
        .w(dp(26.0))
        .h(dp(EQ_GRAPH_H))
        .mt(dp(16.0))
        .flex()
        .flex_col()
        .justify_between();
    for db in ["+12", "+6", "0", "-6", "-12"] {
        scale = scale.child(
            div()
                .h(dp(2.0 * EQ_GRAPH_INSET))
                .line_height(dp(2.0 * EQ_GRAPH_INSET))
                .font_family(font_mono())
                .text_size(dp(9.5))
                .text_color(pal.text_3)
                .child(db),
        );
    }
    let plot = div()
        .w_full()
        .flex()
        .flex_row()
        .mt(dp(12.0))
        .child(scale)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(gains)
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(dp(EQ_GRAPH_H))
                        .child(graph)
                        .child(sliders),
                )
                .child(freqs),
        );
    // Which line is which, once there are two.
    let legend = correction.as_ref().map(|_| {
        let key = |color: Rgba, text: String| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(6.0))
                .child(div().w(dp(14.0)).h(dp(2.0)).bg(color))
                .child(note(env, text))
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap_x(dp(16.0))
            .gap_y(dp(2.0))
            .mt(dp(6.0))
            .pl(dp(26.0))
            .child(key(band_fill, aulos_core::fl!("equalizer")))
            .child(key(
                pal.text_2,
                aulos_core::fl!("settings-headphones-title"),
            ))
    });

    let custom_active = active
        .as_deref()
        .is_some_and(|n| !app.session.equalizer.preset_manager.is_builtin_name(n));
    let mut actions = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .mt(dp(12.0))
        .child(
            Pill::new(
                "eq-reset",
                aulos_core::fl!("settings-eq-reset-flat"),
                PillKind::Secondary,
            )
            .icon(Icon::ArrowClockwise)
            .height(28.0)
            .on_click(cx.listener(|app, _, _, cx| {
                app.session.eq_reset();
                app.session.config.save();
                cx.notify();
            })),
        );
    if custom_active {
        actions = actions
            .child(
                Pill::new(
                    "eq-save",
                    aulos_core::fl!("settings-eq-save-preset"),
                    PillKind::Secondary,
                )
                .height(28.0)
                .enabled(dirty)
                .on_click(cx.listener(|app, _, _, cx| {
                    if let Err(error) = app.session.eq_save_preset() {
                        app.toast_error(error, cx);
                    }
                    cx.notify();
                })),
            )
            .child(
                Pill::new(
                    "eq-delete",
                    aulos_core::fl!("settings-eq-delete-preset"),
                    PillKind::Danger,
                )
                .icon(Icon::Trash)
                .height(28.0)
                .on_click(cx.listener(|app, _, window, cx| {
                    let Some(name) = app.session.equalizer.active_preset_name.clone() else {
                        return;
                    };
                    app.confirm(
                        aulos_core::fl!("settings-eq-delete-preset"),
                        aulos_core::fl!("settings-eq-delete-confirm", name = name.as_str()),
                        aulos_core::fl!("settings-eq-delete-preset"),
                        true,
                        |app, _, cx| {
                            match app.session.eq_delete_preset() {
                                Ok(()) => app.session.config.save(),
                                Err(error) => app.toast_error(error, cx),
                            }
                            cx.notify();
                        },
                        window,
                        cx,
                    );
                })),
            );
    }

    let typed = env.f.eq_name.text(cx);
    let name = typed.trim().to_owned();
    let eq_name = env.f.eq_name.clone();
    let save_as = Pill::new(
        "eq-save-as",
        aulos_core::fl!("settings-eq-save-as"),
        PillKind::Secondary,
    )
    .height(28.0)
    .enabled(!name.is_empty())
    .on_click(cx.listener(move |app, _, window, cx| {
        let manager = &app.session.equalizer.preset_manager;
        let exists = !manager.is_builtin_name(&name)
            && app
                .session
                .equalizer
                .all_presets
                .iter()
                .any(|p| p.name == name);
        if !exists {
            save_preset_as(app, &eq_name, name.clone(), cx);
            return;
        }
        let (eq_name, name) = (eq_name.clone(), name.clone());
        app.confirm(
            aulos_core::fl!("settings-eq-save-as"),
            aulos_core::fl!("settings-eq-overwrite-confirm", name = name.as_str()),
            aulos_core::fl!("save"),
            true,
            move |app, _, cx| save_preset_as(app, &eq_name, name, cx),
            window,
            cx,
        );
    }));
    let names_for_pick = names.clone();

    section(
        heading(
            env,
            aulos_core::fl!("equalizer"),
            aulos_core::fl!("settings-eq-note"),
        )
        .mb(dp(6.0)),
    )
    .child(toggle_row(
        env,
        "set-eq-enabled",
        aulos_core::fl!("equalizer"),
        aulos_core::fl!("settings-eq-enabled-desc"),
        false,
        enabled,
        |app, on, _, _| {
            app.session.eq_set_enabled(on);
            app.session.config.save();
        },
    ))
    .child(
        div()
            .flex()
            .flex_col()
            .mt(dp(14.0))
            .px(dp(if env.compact { 12.0 } else { 16.0 }))
            .pt(dp(4.0))
            .pb(dp(14.0))
            .rounded(dp(radius::LG))
            .bg(pal.surface_1)
            .border_1()
            .border_color(pal.stroke)
            .child(select_row(
                env,
                "eq-preset",
                aulos_core::fl!("equalizer-section-preset"),
                aulos_core::fl!("settings-eq-preset-desc"),
                current,
                names,
                move |app, i, _, _| {
                    app.session.eq_select_preset(names_for_pick[i].clone());
                    app.session.config.save();
                },
            ))
            .child(plot)
            .children(legend)
            .child(slider_row(
                env,
                aulos_core::fl!("equalizer-section-preamp"),
                aulos_core::fl!("settings-eq-preamp-desc"),
                &env.f.preamp,
                aulos_core::fl!("equalizer-preamp-value", db = format!("{preamp:+.1}")),
            ))
            .child(actions)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(dp(8.0))
                    .mt(dp(8.0))
                    .child(
                        div().w(dp(280.0)).child(
                            TextField::new(&env.f.eq_name)
                                .placeholder(aulos_core::fl!("settings-eq-name-hint")),
                        ),
                    )
                    .child(save_as),
            ),
    )
    .child(headphone_picker(app, env, cx))
}

/// Saves the current values as the preset `name`; the typed name stays when that fails.
fn save_preset_as(
    app: &mut AulosApp,
    field: &InputField,
    name: String,
    cx: &mut Context<AulosApp>,
) {
    match app.session.eq_save_preset_as(name) {
        Ok(()) => {
            field.clear(cx);
            app.session.config.save();
        }
        Err(error) => app.toast_error(error, cx),
    }
    cx.notify();
}

/// Most headphone profiles listed for a search.
const MAX_HEADPHONE_RESULTS: usize = 12;

/// The OPRA logo in dark or light ink; its licence asks for it wherever the database is browsed.
fn opra_logo(dark_theme: bool) -> Arc<Image> {
    static DARK_INK: LazyLock<Arc<Image>> =
        LazyLock::new(|| png(include_bytes!("../../../assets/opra-dark.png")));
    static LIGHT_INK: LazyLock<Arc<Image>> =
        LazyLock::new(|| png(include_bytes!("../../../assets/opra-light.png")));
    let png = if dark_theme { &LIGHT_INK } else { &DARK_INK };
    Arc::clone(png)
}

fn png(bytes: &[u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
}

/// Who made a profile and for what, as far as known.
fn profile_credit(profile: &HeadphoneProfile) -> String {
    [&profile.author, &profile.details]
        .into_iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn set_headphone_profile(
    app: &mut AulosApp,
    profile: Option<HeadphoneProfile>,
    cx: &mut Context<AulosApp>,
) {
    app.session.eq_set_headphone_profile(profile);
    app.session.config.save();
    cx.notify();
}

/// Loads a profile into the ten bands as a preset of its own.
fn use_as_preset(app: &mut AulosApp, profile: &HeadphoneProfile, cx: &mut Context<AulosApp>) {
    match app.session.eq_use_profile_as_preset(profile) {
        Ok(name) => {
            app.session.config.save();
            app.toast(
                aulos_core::fl!("settings-headphones-preset-loaded", name = name.as_str()),
                cx,
            );
        }
        Err(error) => app.toast_error(error, cx),
    }
    cx.notify();
}

/// Applies the profile read from a file the user picked, or says why it cannot be.
fn imported(
    app: &mut AulosApp,
    result: Result<HeadphoneProfile, String>,
    cx: &mut Context<AulosApp>,
) {
    match result {
        Ok(profile) => set_headphone_profile(app, Some(profile), cx),
        Err(reason) => app.toast_error(
            aulos_core::fl!("settings-headphones-import-failed", reason = reason),
            cx,
        ),
    }
}

/// Lets the user pick a `ParametricEQ.txt` file and applies it.
#[cfg(not(target_arch = "wasm32"))]
fn import_profile(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.pick_file(
        aulos_core::fl!("settings-headphones-title"),
        Some(crate::dialogs::Filter::new("ParametricEQ.txt", ["txt"])),
        cx,
        |app, path, cx| imported(app, headphones::import_file(&path), cx),
    );
}

/// Lets the user pick a `ParametricEQ.txt` file and applies it.
#[cfg(target_arch = "wasm32")]
fn import_profile(_app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    cx.spawn(async move |this, cx| {
        let picked = aulos_core::web_fs::pick_files(".txt", headphones::IMPORT_LIMIT).await;
        let result = match picked {
            Ok(picked) => match picked.files.first() {
                Some((name, bytes)) => headphones::import(name, &String::from_utf8_lossy(bytes)),
                None if picked.too_large > 0 => Err("the file is too large".to_owned()),
                None => return,
            },
            Err(reason) => Err(reason),
        };
        this.update(cx, |app, cx| imported(app, result, cx)).ok();
    })
    .detach();
}

/// Headphone correction: the profile in use, the search in the OPRA database and the file import.
fn headphone_picker(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    let mut sec = div()
        .flex()
        .flex_col()
        .mt(dp(14.0))
        .child(
            div()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("settings-headphones-title")),
        )
        .child(note(env, aulos_core::fl!("settings-headphones-desc")).text_color(pal.text_2))
        .child(note(env, aulos_core::fl!("settings-headphones-uses")).text_color(pal.text_2));

    if let Some(profile) = &app.session.config.config.headphone_profile {
        sec = sec.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(12.0))
                .mt(dp(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(13.0))
                                .text_color(pal.text)
                                .child(profile.name.clone()),
                        )
                        .child(note(env, profile_credit(profile)).truncate()),
                )
                .child(
                    Pill::new(
                        "headphones-to-preset",
                        aulos_core::fl!("settings-headphones-use-preset"),
                        PillKind::Secondary,
                    )
                    .height(28.0)
                    .on_click(cx.listener(|app, _, _, cx| {
                        if let Some(profile) = app.session.config.config.headphone_profile.clone() {
                            use_as_preset(app, &profile, cx);
                        }
                    })),
                )
                .child(
                    Pill::new(
                        "headphones-remove",
                        aulos_core::fl!("remove"),
                        PillKind::Secondary,
                    )
                    .icon(Icon::Trash)
                    .height(28.0)
                    .on_click(cx.listener(|app, _, _, cx| set_headphone_profile(app, None, cx))),
                ),
        );
    }

    let loading = app.session.equalizer.headphone_profiles_loading;
    let profiles = Arc::clone(&app.session.equalizer.headphone_profiles);
    let mut tools = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .mt(dp(8.0));
    if profiles.is_empty() {
        let label = if loading {
            aulos_core::fl!("settings-headphones-loading-list")
        } else {
            aulos_core::fl!("settings-headphones-load-list")
        };
        tools = tools.child(
            Pill::new("headphones-load", label, PillKind::Secondary)
                .icon(Icon::DownloadSimple)
                .height(28.0)
                .enabled(!loading)
                .on_click(cx.listener(|app, _, _, cx| {
                    let effect = app.session.load_headphone_profiles();
                    app.run(effect, cx);
                })),
        );
    } else {
        tools = tools.child(
            div().w(dp(260.0)).child(
                TextField::new(&env.f.eq_search)
                    .placeholder(aulos_core::fl!("settings-headphones-search-hint")),
            ),
        );
    }
    sec = sec.child(
        tools.child(
            Pill::new(
                "headphones-import",
                aulos_core::fl!("settings-data-import"),
                PillKind::Secondary,
            )
            .icon(Icon::FolderOpen)
            .height(28.0)
            .on_click(cx.listener(|app, _, _, cx| import_profile(app, cx))),
        ),
    );

    if let Some(error) = &app.session.equalizer.headphone_profiles_error {
        sec = sec.child(
            note(
                env,
                aulos_core::fl!("settings-headphones-load-failed", reason = error.as_str()),
            )
            .text_color(pal.danger)
            .pt(dp(6.0)),
        );
    }

    let search = env.f.eq_search.text(cx);
    let total = profiles.len();
    let st = &mut app.views.settings;
    if !matches!(&st.eq_results, Some((q, n, _)) if *q == search && *n == total) {
        // One more than is listed, to know whether to ask for a longer query.
        let found = headphones::search(&profiles, &search, MAX_HEADPHONE_RESULTS + 1);
        st.eq_results = Some((search, total, found));
    }
    let results = st.eq_results.as_ref().and_then(|(_, _, r)| r.as_ref());
    if let Some(results) = results.filter(|_| total > 0) {
        let mut list = div().flex().flex_col().mt(dp(6.0));
        if results.is_empty() {
            list = list.child(note(env, aulos_core::fl!("settings-headphones-no-match")));
        }
        for &index in results.iter().take(MAX_HEADPHONE_RESULTS) {
            let profile = &profiles[index];
            let (all, all_too) = (Arc::clone(&profiles), Arc::clone(&profiles));
            let uses = div()
                .flex()
                .flex_row()
                .flex_none()
                .gap(dp(6.0))
                .child(
                    Pill::new(
                        ("headphones-correct", index),
                        aulos_core::fl!("settings-headphones-use-correction"),
                        PillKind::Secondary,
                    )
                    .height(26.0)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        set_headphone_profile(app, Some(all[index].clone()), cx);
                    })),
                )
                .child(
                    Pill::new(
                        ("headphones-preset", index),
                        aulos_core::fl!("settings-headphones-use-preset"),
                        PillKind::Secondary,
                    )
                    .height(26.0)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        use_as_preset(app, &all_too[index], cx);
                    })),
                );
            let text = div()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .text_color(pal.text_1)
                        .child(profile.name.clone()),
                )
                .child(note(env, profile_credit(profile)).truncate());
            let row = div().flex().py(dp(7.0)).border_b_1().border_color(pal.line);
            list = list.child(if env.compact {
                row.flex_col().gap(dp(6.0)).child(text).child(uses)
            } else {
                row.flex_row()
                    .items_center()
                    .gap(dp(12.0))
                    .child(text.flex_1())
                    .child(uses)
            });
        }
        if results.len() > MAX_HEADPHONE_RESULTS {
            list = list.child(note(
                env,
                aulos_core::fl!("settings-headphones-keep-typing"),
            ));
        }
        sec = sec.child(list);
    }

    sec.child(
        div()
            .id("headphones-opra")
            .control(&pal, Role::Link)
            .aria_label(aulos_core::fl!("settings-headphones-opra"))
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(10.0))
            .mt(dp(10.0))
            .cursor_pointer()
            .on_click(cx.listener(|app, _, _, cx| {
                super::misc::open_page(app, headphones::opra::HOME_URL, cx);
            }))
            .child(img(opra_logo(pal.dark)).flex_none().w(dp(46.0)).h(dp(18.0)))
            .child(
                note(env, aulos_core::fl!("settings-headphones-opra"))
                    .flex_1()
                    .min_w_0(),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_fractions_snap_to_the_setting_steps() {
        assert_eq!(crossfade_of(0.0), 0.0);
        assert_eq!(crossfade_of(1.0), 12.0);
        assert_eq!(crossfade_of(0.5 / 12.0 * 0.9), 0.5);
        assert_eq!(preamp_of(0.0), -20.0);
        assert_eq!(preamp_of(1.0), 10.0);
        assert_eq!(preamp_of(2.0 / 3.0), 0.0);
        assert_eq!(band_of(0.0), 12.0);
        assert_eq!(band_of(0.5), 0.0);
        assert_eq!(band_of(1.0), -12.0);
        let max = playcore::fade::MAX_FADE_SECS;
        assert_eq!(fade_of(1.0), (max * 10.0).round() / 10.0);
    }
}
