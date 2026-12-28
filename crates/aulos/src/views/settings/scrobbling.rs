//! The Scrobbling section: the three services, history imports and the sync toggles.

use aulos_core::online::scrobble::controller::{enabled_of, is_connected, user_of};
use aulos_core::online::scrobble::{ScrobbleMessage, Service};
use gpui::{Context, Div, FontWeight, ParentElement, Rgba, Styled, div};

use super::controls::{Env, heading, note, row, section, toggle_row};
use super::scrobble_update;
use crate::app::AulosApp;
use crate::theme::{dp, font_mono, oklch};
use crate::widgets::{Icon, Pill, PillKind, TextField, Toggle, icon, mono, progress_bar};

fn service_style(service: Service) -> (&'static str, Rgba) {
    match service {
        Service::ListenBrainz => ("LB", oklch(0.5, 0.12, 300.0)),
        Service::LastFm => ("fm", oklch(0.5, 0.15, 25.0)),
        Service::LibreFm => ("Li", oklch(0.5, 0.10, 150.0)),
    }
}

fn service_id(service: Service) -> usize {
    Service::ALL.iter().position(|s| *s == service).unwrap_or(0)
}

pub fn view(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let mut sec = section(
        heading(
            env,
            aulos_core::fl!("scrobbling"),
            aulos_core::fl!("settings-scrobbling-note"),
        )
        .mb(dp(10.0)),
    );
    for service in Service::ALL {
        sec = sec.child(service_card(app, env, service, cx));
    }
    for service in Service::ALL {
        if let Some(card) = import_progress_card(app, env, service) {
            sec = sec.child(card);
        }
    }

    let cfg = &app.session.config.config;
    let (streams, love, on_connect, lastfm, love_service, sub_server, sub_direct) = (
        cfg.scrobble_streams,
        cfg.scrobble_lastfm_love_sync,
        cfg.scrobble_import_on_connect,
        is_connected(cfg, Service::LastFm),
        Service::ALL
            .iter()
            .any(|s| s.supports_love() && is_connected(cfg, *s)),
        cfg.scrobble_subsonic_server,
        cfg.scrobble_subsonic_direct,
    );
    sec = sec.child(toggle_row(
        env,
        "set-scrobble-streams",
        aulos_core::fl!("settings-scrobble-streams-title"),
        aulos_core::fl!("settings-scrobble-streams-desc"),
        false,
        streams,
        |app, v, _, cx| scrobble_update(app, ScrobbleMessage::SetStreams(v), cx),
    ));
    sec = sec
        .child(toggle_row(
            env,
            "set-subsonic-server",
            aulos_core::fl!("settings-scrobble-subsonic-server-title"),
            aulos_core::fl!("settings-scrobble-subsonic-server-desc"),
            true,
            sub_server,
            |app, v, _, cx| scrobble_update(app, ScrobbleMessage::SetSubsonicServer(v), cx),
        ))
        .child(toggle_row(
            env,
            "set-subsonic-direct",
            aulos_core::fl!("settings-scrobble-subsonic-direct-title"),
            aulos_core::fl!("settings-scrobble-subsonic-direct-desc"),
            true,
            sub_direct,
            |app, v, _, cx| scrobble_update(app, ScrobbleMessage::SetSubsonicDirect(v), cx),
        ));
    if love_service {
        sec = sec.child(toggle_row(
            env,
            "set-love-sync",
            aulos_core::fl!("settings-love-title"),
            aulos_core::fl!("settings-love-desc"),
            true,
            love,
            |app, v, _, cx| scrobble_update(app, ScrobbleMessage::SetLoveSync(v), cx),
        ));
    }
    if lastfm {
        let busy = app.session.playback.scrobble.is_busy(Service::LastFm);
        sec = sec.child(row(
            env,
            aulos_core::fl!("settings-sync-loved-title"),
            aulos_core::fl!("settings-sync-loved-desc"),
            true,
            120.0,
            Pill::new(
                "sync-loved",
                aulos_core::fl!("settings-sync-now"),
                PillKind::Secondary,
            )
            .icon(Icon::ArrowClockwise)
            .height(28.0)
            .enabled(!busy)
            .on_click(
                cx.listener(|app, _, _, cx| scrobble_update(app, ScrobbleMessage::SyncLoved, cx)),
            ),
        ));
    }
    sec.child(toggle_row(
        env,
        "set-import-on-connect",
        aulos_core::fl!("settings-import-on-connect-title"),
        aulos_core::fl!("settings-import-on-connect-desc"),
        true,
        on_connect,
        |app, v, _, cx| scrobble_update(app, ScrobbleMessage::SetImportOnConnect(v), cx),
    ))
}

fn service_card(
    app: &mut AulosApp,
    env: &Env,
    service: Service,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = env.pal;
    let cfg = &app.session.config.config;
    let connected = is_connected(cfg, service);
    let enabled = enabled_of(cfg, service);
    let user = user_of(cfg, service).to_owned();
    let sc = &app.session.playback.scrobble;
    let busy = sc.is_busy(service);
    let pending = sc.is_pending(service);
    let importing = sc.import_progress(service).is_some();
    let any_import = sc.is_importing();
    let queued = sc.queued(service);
    let status = sc.status(service);
    let status_msg = status.map(|(text, _)| text.to_owned());
    let failed = sc.error(service).is_some() || status.is_some_and(|(_, failed)| failed);
    let (status, status_color) = match (&status_msg, connected) {
        (Some(s), _) => (s.clone(), if failed { pal.danger } else { pal.text_2 }),
        (None, true) => {
            let s = if !enabled {
                aulos_core::fl!("settings-svc-connected-paused", user = user.as_str())
            } else if queued > 0 {
                aulos_core::fl!(
                    "settings-svc-connected-queued",
                    user = user.as_str(),
                    count = queued
                )
            } else {
                aulos_core::fl!("settings-svc-connected", user = user.as_str())
            };
            (s, pal.text_2)
        }
        (None, false) => (aulos_core::fl!("settings-svc-not-connected"), pal.text_3),
    };
    let n = service_id(service);
    let (initials, color) = service_style(service);

    let mut controls = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0));
    if connected {
        controls = controls.child(
            Toggle::new(("svc-enabled", n), enabled)
                .label(service.display_name())
                .on_change(env.act(move |app, on, _, cx| {
                    scrobble_update(app, ScrobbleMessage::SetEnabled(service, on), cx)
                })),
        );
        controls = controls.child(if importing {
            Pill::new(
                ("svc-import-cancel", n),
                aulos_core::fl!("scrobble-import-cancel"),
                PillKind::Ghost,
            )
            .height(28.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                scrobble_update(app, ScrobbleMessage::ImportCancel(service), cx)
            }))
        } else {
            Pill::new(
                ("svc-import", n),
                aulos_core::fl!("settings-import-history"),
                PillKind::Ghost,
            )
            .icon(Icon::DownloadSimple)
            .height(28.0)
            .enabled(!any_import)
            .on_click(cx.listener(move |app, _, _, cx| {
                scrobble_update(app, ScrobbleMessage::ImportStart(service), cx)
            }))
        });
        controls = controls.child(
            Pill::new(
                ("svc-disconnect", n),
                aulos_core::fl!("scrobble-disconnect"),
                PillKind::Secondary,
            )
            .height(28.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                scrobble_update(app, ScrobbleMessage::Disconnect(service), cx)
            })),
        );
    } else if service != Service::ListenBrainz {
        controls = controls.child(if pending {
            Pill::new(
                ("svc-complete", n),
                aulos_core::fl!("settings-complete-connection"),
                PillKind::Primary,
            )
            .height(28.0)
            .enabled(!busy)
            .on_click(cx.listener(move |app, _, _, cx| {
                scrobble_update(app, ScrobbleMessage::CompleteAuth(service), cx)
            }))
        } else {
            Pill::new(
                ("svc-connect", n),
                aulos_core::fl!("scrobble-connect"),
                PillKind::Primary,
            )
            .height(28.0)
            .enabled(!busy)
            .on_click(cx.listener(move |app, _, _, cx| {
                scrobble_update(app, ScrobbleMessage::StartAuth(service), cx)
            }))
        });
    }

    let head = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .h(dp(52.0))
        .px(dp(12.0))
        .rounded(dp(10.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(dp(30.0))
                .rounded(dp(7.0))
                .bg(color)
                .font_family(font_mono())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(dp(11.0))
                .text_color(gpui::white())
                .child(initials),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(service.display_name()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(dp(12.0))
                        .text_color(status_color)
                        .child(status),
                ),
        )
        .child(controls);

    let mut card = div().flex().flex_col().mb(dp(10.0)).child(head);
    if connected {
        return card;
    }
    match service {
        Service::ListenBrainz => {
            let token = env.f.lb_token.clone();
            let url = env.f.lb_url.clone();
            let token_set = !token.text().trim().is_empty();
            let connect = Pill::new(
                "lb-connect",
                if busy {
                    aulos_core::fl!("settings-checking")
                } else {
                    aulos_core::fl!("scrobble-connect")
                },
                PillKind::Primary,
            )
            .height(30.0)
            .enabled(token_set && !busy)
            .on_click(cx.listener(move |app, _, _, cx| {
                let sc = &mut app.session.playback.scrobble;
                sc.lb_token_input = token.text();
                sc.lb_url_input = url.text(cx);
                scrobble_update(app, ScrobbleMessage::LbConnect, cx);
            }));
            card = card
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(dp(8.0))
                        .mt(dp(8.0))
                        .child(
                            div().w_full().max_w(dp(320.0)).child(
                                env.f
                                    .lb_token
                                    .field()
                                    .placeholder(aulos_core::fl!("settings-lb-token-hint")),
                            ),
                        )
                        .child(connect),
                )
                .child(
                    div().w_full().max_w(dp(320.0)).mt(dp(6.0)).child(
                        TextField::new(&env.f.lb_url)
                            .placeholder(aulos_core::fl!("settings-lb-server-hint")),
                    ),
                )
                .child(note(env, aulos_core::fl!("settings-lb-token-help")).mt(dp(2.0)));
        }
        Service::LastFm => {
            let (key, secret) = (env.f.lastfm_key.clone(), env.f.lastfm_secret.clone());
            let save = Pill::new(
                "lastfm-save-keys",
                aulos_core::fl!("settings-save-keys"),
                PillKind::Secondary,
            )
            .height(30.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                let sc = &mut app.session.playback.scrobble;
                sc.lastfm_key_input = key.text(cx);
                sc.lastfm_secret_input = secret.text();
                scrobble_update(app, ScrobbleMessage::SaveLastFmKeys, cx);
            }));
            card = card
                .child(note(env, aulos_core::fl!("settings-lastfm-keys-note")).mt(dp(8.0)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(dp(8.0))
                        .mt(dp(6.0))
                        .child(
                            div().w_full().max_w(dp(240.0)).child(
                                TextField::new(&env.f.lastfm_key)
                                    .placeholder(aulos_core::fl!("settings-api-key")),
                            ),
                        )
                        .child(
                            div().w_full().max_w(dp(240.0)).child(
                                env.f
                                    .lastfm_secret
                                    .field()
                                    .placeholder(aulos_core::fl!("settings-shared-secret")),
                            ),
                        )
                        .child(save),
                );
        }
        Service::LibreFm => {}
    }
    card
}

fn import_progress_card(app: &AulosApp, env: &Env, service: Service) -> Option<Div> {
    let pal = env.pal;
    let p = app.session.playback.scrobble.import_progress(service)?;
    let (fetched, total, matched, imported) = (p.fetched, p.total, p.matched, p.imported);
    let counts = match total {
        Some(t) => format!("{fetched} / {t}"),
        None => aulos_core::fl!("settings-import-read", fetched = fetched),
    };
    let frac = total
        .filter(|t| *t > 0)
        .map_or(0.0, |t| (fetched as f32 / t as f32).clamp(0.0, 1.0));
    Some(
        div()
            .flex()
            .flex_col()
            .gap(dp(7.0))
            .mb(dp(10.0))
            .p(dp(12.0))
            .rounded(dp(10.0))
            .border_1()
            .border_dashed()
            .border_color(pal.stroke_strong)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(8.0))
                    .child(icon(Icon::DownloadSimple, 16.0, false, pal.text_2))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(dp(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(aulos_core::fl!(
                                "settings-import-progress-title",
                                service = service.display_name()
                            )),
                    )
                    .child(mono(counts, pal.text_2)),
            )
            .child(progress_bar(frac, 3.0, pal.reed, pal.track))
            .child(
                div()
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .child(aulos_core::fl!(
                        "settings-import-summary",
                        matched = matched,
                        imported = imported
                    )),
            ),
    )
}
