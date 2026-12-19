//! The smaller sections: Online, Tagger, Appearance, Startup, Desktop, Experimental, About.

use aulos_core::config::ThemeMode;
use aulos_core::online::scrobble::ScrobbleMessage;
use aulos_core::session::SessionUpdate;
use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, FontWeight, ParentElement, Styled, div};

use super::controls::{Env, heading, note, row, section, seg_row, select_row, toggle_row};
use super::scrobble_update;
use crate::app::AulosApp;
use crate::art::UI_SCALE_STEPS;
use crate::theme::dp;
use crate::widgets::{Icon, Pill, PillKind, TextField};

pub fn online(app: &mut AulosApp, env: &Env, _cx: &mut Context<AulosApp>) -> Div {
    let cfg = &app.session.config.config;
    let (bio, photos, radio_icons, suggestions) = (
        cfg.fetch_artist_bio,
        cfg.fetch_artist_photos,
        cfg.fetch_radio_icons,
        cfg.home_online_suggestions,
    );
    section(
        heading(
            env,
            aulos_core::fl!("settings-sec-online"),
            aulos_core::fl!("settings-online-note"),
        )
        .mb(dp(4.0)),
    )
    .child(toggle_row(
        env,
        "set-bio",
        aulos_core::fl!("settings-bio-title"),
        aulos_core::fl!("settings-bio-desc"),
        true,
        bio,
        move |app, on, _, cx| {
            let update = app.session.set_artist_info_fetching(on, photos);
            app.run(update, cx);
        },
    ))
    .child(toggle_row(
        env,
        "set-photos",
        aulos_core::fl!("settings-photos-title"),
        aulos_core::fl!("settings-photos-desc"),
        true,
        photos,
        move |app, on, _, cx| {
            let update = app.session.set_artist_info_fetching(bio, on);
            app.run(update, cx);
        },
    ))
    .child(toggle_row(
        env,
        "set-radio-icons",
        aulos_core::fl!("settings-radio-icons-title"),
        aulos_core::fl!("settings-radio-icons-desc"),
        true,
        radio_icons,
        |app, on, _, cx| {
            let effect = app.session.set_fetch_radio_icons(on);
            app.run(SessionUpdate::from(effect), cx);
        },
    ))
    .child(toggle_row(
        env,
        "set-because",
        aulos_core::fl!("settings-because-title"),
        aulos_core::fl!("settings-because-desc"),
        true,
        suggestions,
        |app, on, _, cx| scrobble_update(app, ScrobbleMessage::SetOnlineSuggestions(on), cx),
    ))
}

pub fn tagger(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let stored = app.session.config.acoustid_key_stored;
    let desc = match stored {
        Some(true) => aulos_core::fl!("settings-acoustid-user-desc-stored"),
        Some(false) => aulos_core::fl!("settings-acoustid-user-desc-optional"),
        None => aulos_core::fl!("settings-acoustid-user-desc-checking"),
    };
    let user_hint = if stored == Some(true) {
        "\u{2022}".repeat(8)
    } else {
        aulos_core::fl!("settings-acoustid-user-hint")
    };
    let user_key = env.f.acoustid_user.clone();
    let save = Pill::new(
        "acoustid-save",
        aulos_core::fl!("save"),
        PillKind::Secondary,
    )
    .height(28.0)
    .on_click(cx.listener(move |app, _, _, cx| {
        let key = user_key.text().trim().to_owned();
        user_key.clear(cx);
        let effect = app.session.config.save_acoustid_user_key(key);
        app.run(effect, cx);
    }));
    let caa = app.session.config.config.tagger_use_caa_cover;
    section(heading(env, aulos_core::fl!("settings-sec-tagger"), "").mb(dp(4.0)))
        .child(row(
            env,
            aulos_core::fl!("settings-acoustid-app-title"),
            aulos_core::fl!("settings-acoustid-app-desc"),
            true,
            260.0,
            div().w(dp(240.0)).child(
                TextField::new(&env.f.acoustid_app)
                    .placeholder(aulos_core::fl!("settings-acoustid-app-hint")),
            ),
        ))
        .child(row(
            env,
            aulos_core::fl!("settings-acoustid-user-title"),
            desc,
            true,
            330.0,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(10.0))
                .child(
                    div()
                        .w(dp(240.0))
                        .child(env.f.acoustid_user.field().placeholder(user_hint)),
                )
                .child(save),
        ))
        .child(toggle_row(
            env,
            "set-caa",
            aulos_core::fl!("settings-caa-title"),
            aulos_core::fl!("settings-caa-desc"),
            true,
            caa,
            |app, on, _, _| {
                app.session.config.config.tagger_use_caa_cover = on;
                app.session.config.save();
            },
        ))
}

pub fn appearance(app: &mut AulosApp, env: &Env, _cx: &mut Context<AulosApp>) -> Div {
    let tags = aulos_core::i18n::available_languages();
    let mut names = vec![aulos_core::fl!("language-system")];
    names.extend(tags.iter().map(|t| aulos_core::i18n::native_name(t)));
    let cfg = &app.session.config.config;
    let at = tags
        .iter()
        .position(|t| *t == cfg.language)
        .map_or(0, |i| i + 1);
    let current = names[at].clone();
    let theme_at = ThemeMode::ALL
        .iter()
        .position(|m| *m == cfg.theme_mode)
        .unwrap_or(0);
    let (tint, reduce, zoom) = (cfg.tint_ui_with_cover, cfg.reduce_motion, cfg.ui_scale);
    let follow = cfg.follow_system_colors;
    let wheel_rows = cfg.wheel_scrolls_home_rows;
    let scale_at = UI_SCALE_STEPS
        .iter()
        .position(|s| (s - zoom).abs() < 0.01)
        .unwrap_or(2);
    section(heading(env, aulos_core::fl!("settings-appearance"), "").mb(dp(4.0)))
        .child(select_row(
            env,
            "set-language",
            aulos_core::fl!("language"),
            aulos_core::fl!("language-desc"),
            current,
            names,
            move |app, i, _, cx| {
                let tag = if i == 0 { "" } else { tags[i - 1].as_str() };
                app.set_language(tag, cx);
            },
        ))
        .child(seg_row(
            env,
            "theme",
            aulos_core::fl!("settings-theme-title"),
            aulos_core::fl!("settings-theme-desc"),
            vec![
                aulos_core::fl!("settings-theme-system"),
                aulos_core::fl!("settings-theme-dark"),
                aulos_core::fl!("settings-theme-light"),
            ],
            theme_at,
            |app, i, window, cx| app.set_theme_mode(ThemeMode::ALL[i], window, cx),
        ))
        .child(toggle_row(
            env,
            "set-tint",
            aulos_core::fl!("settings-tint-title"),
            aulos_core::fl!("settings-tint-desc"),
            false,
            tint,
            |app, on, _, cx| app.set_tint_ui_with_cover(on, cx),
        ))
        // The desktop's palette comes from the Settings portal (Linux).
        .when(cfg!(target_os = "linux"), |section| {
            section.child(toggle_row(
                env,
                "set-follow-system-colors",
                aulos_core::fl!("settings-follow-system-colors-title"),
                aulos_core::fl!("settings-follow-system-colors-desc"),
                false,
                follow,
                |app, on, window, cx| app.set_follow_system_colors(on, window, cx),
            ))
        })
        .child(toggle_row(
            env,
            "set-reduce-motion",
            aulos_core::fl!("settings-reduce-motion-title"),
            aulos_core::fl!("settings-reduce-motion-desc"),
            false,
            reduce,
            |app, on, _, cx| {
                app.session.config.config.reduce_motion = on;
                cx.set_global(crate::theme::ReduceMotion(on));
                app.session.config.save();
            },
        ))
        .child(toggle_row(
            env,
            "set-home-rows-wheel",
            aulos_core::fl!("settings-home-rows-wheel-title"),
            aulos_core::fl!("settings-home-rows-wheel-desc"),
            false,
            wheel_rows,
            |app, on, _, cx| {
                app.session.config.config.wheel_scrolls_home_rows = on;
                app.session.config.save();
                cx.notify();
            },
        ))
        .child(seg_row(
            env,
            "ui-scale",
            aulos_core::fl!("settings-ui-scale-title"),
            aulos_core::fl!("settings-ui-scale-desc"),
            UI_SCALE_STEPS
                .iter()
                .map(|s| format!("{:.0}%", s * 100.0))
                .collect(),
            scale_at,
            |app, i, _, cx| app.set_ui_scale(UI_SCALE_STEPS[i], cx),
        ))
}

/// The values `startup_page` is stored as, in the order the dropdown lists them.
const STARTUP_PAGES: [&str; 10] = [
    "home",
    "last",
    "albums",
    "artists",
    "songs",
    "genres",
    "folders",
    "playlists",
    "podcasts",
    "radio",
];

fn startup_page_label(key: &str) -> String {
    match key {
        "last" => aulos_core::fl!("settings-startup-last-visited"),
        "albums" => aulos_core::fl!("albums"),
        "artists" => aulos_core::fl!("artists"),
        "songs" => aulos_core::fl!("songs"),
        "genres" => aulos_core::fl!("genres"),
        "folders" => aulos_core::fl!("folders"),
        "playlists" => aulos_core::fl!("playlists"),
        "podcasts" => aulos_core::fl!("podcasts"),
        "radio" => aulos_core::fl!("radio"),
        _ => aulos_core::fl!("home"),
    }
}

pub fn startup(app: &mut AulosApp, env: &Env, _cx: &mut Context<AulosApp>) -> Div {
    let cfg = &app.session.config.config;
    let page_label = startup_page_label(cfg.startup_page.trim());
    let options: Vec<String> = STARTUP_PAGES
        .iter()
        .map(|k| startup_page_label(k))
        .collect();
    let provider = cfg.startup_provider.trim().to_owned();
    let auto_play = cfg.auto_play_on_launch;
    let remember_queue = cfg.remember_queue;
    let last_source = aulos_core::fl!("settings-startup-last-source");
    let mut ids: Vec<(String, String)> = vec![("last".to_owned(), last_source.clone())];
    ids.extend(app.session.providers.provider_list.iter().cloned());
    let label = ids
        .iter()
        .find(|(id, _)| *id == provider || (provider.is_empty() && id == "last"))
        .map_or_else(|| last_source.clone(), |(_, n)| n.clone());
    let names: Vec<String> = ids.iter().map(|(_, n)| n.clone()).collect();
    section(heading(env, aulos_core::fl!("settings-sec-startup"), "").mb(dp(4.0)))
        .child(row(
            env,
            aulos_core::fl!("settings-display-name-title"),
            aulos_core::fl!("settings-display-name-desc"),
            false,
            250.0,
            div().w(dp(220.0)).child(
                TextField::new(&env.f.display_name)
                    .placeholder(aulos_core::fl!("settings-display-name-hint")),
            ),
        ))
        .child(select_row(
            env,
            "set-startup-page",
            aulos_core::fl!("settings-startup-page-title"),
            aulos_core::fl!("settings-startup-page-desc"),
            page_label,
            options,
            |app, i, _, _| {
                app.session.config.config.startup_page = STARTUP_PAGES[i].to_owned();
                app.session.config.save();
            },
        ))
        .child(select_row(
            env,
            "set-startup-source",
            aulos_core::fl!("settings-startup-source-title"),
            aulos_core::fl!("settings-startup-source-desc"),
            label,
            names,
            move |app, i, _, _| {
                app.session.config.config.startup_provider = ids[i].0.clone();
                app.session.config.save();
            },
        ))
        .child(toggle_row(
            env,
            "set-autoplay-launch",
            aulos_core::fl!("settings-autoplay-launch-title"),
            aulos_core::fl!("settings-autoplay-launch-desc"),
            false,
            auto_play,
            |app, on, _, _| {
                app.session.config.config.auto_play_on_launch = on;
                app.session.config.save();
            },
        ))
        .child(toggle_row(
            env,
            "set-remember-queue",
            aulos_core::fl!("settings-remember-queue-title"),
            aulos_core::fl!("settings-remember-queue-desc"),
            false,
            remember_queue,
            |app, on, _, _| app.session.set_remember_queue(on),
        ))
}

pub fn desktop(app: &mut AulosApp, env: &Env, _cx: &mut Context<AulosApp>) -> Div {
    let cfg = &app.session.config.config;
    let (background, notify, inhibit, close, minimize) = (
        cfg.background_playback,
        cfg.notify_track_change,
        cfg.inhibit_while_playing,
        cfg.close_to_tray,
        cfg.minimize_to_tray,
    );
    let mut sec = section(
        heading(
            env,
            aulos_core::fl!("settings-sec-desktop"),
            aulos_core::fl!("settings-desktop-note"),
        )
        .mb(dp(4.0)),
    )
    .child(toggle_row(
        env,
        "set-background",
        aulos_core::fl!("settings-background-title"),
        aulos_core::fl!("settings-background-desc"),
        false,
        background,
        |app, on, _, _| {
            app.session.config.config.background_playback = on;
            app.session.config.save();
        },
    ))
    .child(toggle_row(
        env,
        "set-notify",
        aulos_core::fl!("settings-notify-title"),
        aulos_core::fl!("settings-notify-desc"),
        false,
        notify,
        |app, on, _, _| {
            app.session.config.config.notify_track_change = on;
            app.session.config.save();
        },
    ))
    .child(toggle_row(
        env,
        "set-inhibit",
        aulos_core::fl!("settings-inhibit-title"),
        aulos_core::fl!("settings-inhibit-desc"),
        false,
        inhibit,
        |app, on, _, cx| {
            let effect = app.session.set_inhibit_while_playing(on);
            app.run(effect, cx);
            app.session.config.save();
        },
    ));
    // The tray follows the desktop builds (gated on `tray::SUPPORTED`).
    if cfg!(not(any(target_os = "android", target_arch = "wasm32"))) {
        sec = sec
            .child(toggle_row(
                env,
                "set-close-tray",
                aulos_core::fl!("settings-close-tray-title"),
                aulos_core::fl!("settings-close-tray-desc"),
                false,
                close,
                |app, on, _, _| app.session.set_close_to_tray(on),
            ))
            .child(toggle_row(
                env,
                "set-minimize-tray",
                aulos_core::fl!("settings-minimize-tray-title"),
                aulos_core::fl!("settings-minimize-tray-desc"),
                false,
                minimize,
                |app, on, _, _| app.session.set_minimize_to_tray(on),
            ));
    }
    sec
}

pub fn experimental(app: &mut AulosApp, env: &Env, _cx: &mut Context<AulosApp>) -> Div {
    let on = app.session.config.config.experimental_converter;
    section(
        heading(
            env,
            aulos_core::fl!("settings-experimental"),
            aulos_core::fl!("settings-experimental-note"),
        )
        .mb(dp(4.0)),
    )
    .child(toggle_row(
        env,
        "set-converter",
        aulos_core::fl!("settings-converter-title"),
        aulos_core::fl!("settings-converter-desc"),
        false,
        on,
        |app, v, _, _| {
            app.session.config.config.experimental_converter = v;
            app.session.config.save();
        },
    ))
}

/// Opens a web page in the system browser.
fn open_page(app: &mut AulosApp, url: &str, cx: &mut Context<AulosApp>) {
    if let Err(error) = aulos_core::desktop::browser::open_in_browser(url) {
        app.toast_error(error, cx);
    }
}

pub fn about(_app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    let mut sec = section(heading(env, aulos_core::fl!("settings-about"), "").mb(dp(8.0)))
        .child(
            div()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child("Aulos"),
        )
        .child(
            note(
                env,
                aulos_core::fl!("settings-version", version = env!("CARGO_PKG_VERSION")),
            )
            .text_color(pal.text_2),
        )
        .child(note(env, aulos_core::fl!("settings-about-blurb")).text_color(pal.text_2));
    let repository = env!("CARGO_PKG_REPOSITORY");
    if !repository.is_empty() {
        sec = sec.child(
            div().flex().flex_row().mt(dp(10.0)).child(
                Pill::new(
                    "about-project",
                    aulos_core::fl!("settings-project-page"),
                    PillKind::Secondary,
                )
                .icon(Icon::Link)
                .height(28.0)
                .on_click(cx.listener(move |app, _, _, cx| open_page(app, repository, cx))),
            ),
        );
    }
    sec.child(
        note(env, aulos_core::fl!("settings-author"))
            .text_color(pal.text_2)
            .mt(dp(10.0)),
    )
    .child(
        div().flex().flex_row().mt(dp(6.0)).child(
            Pill::new(
                "about-author",
                aulos_core::fl!("settings-author-page"),
                PillKind::Secondary,
            )
            .icon(Icon::User)
            .height(28.0)
            .on_click(cx.listener(|app, _, _, cx| open_page(app, "https://github.com/M0Rf30", cx))),
        ),
    )
}
