//! The Sources section: the MPD and Subsonic server cards and their editor.

use gpui::{
    ColorExt as _, Context, Div, FontWeight, IntoElement, ParentElement, Rgba, Styled, Window, div,
    px,
};

use super::controls::{Env, SelectBox, card, field, heading, note, section};
use super::{CardRef, Kind};
use crate::app::AulosApp;
use crate::theme::{dp, font_mono};
use crate::widgets::{Icon, Pill, PillKind, SecretField, TextField, Toggle, icon};

/// The formats a Subsonic server converts streams to: what the `format` parameter is sent as,
/// and the name shown.
const STREAM_FORMATS: [(&str, &str); 3] = [("opus", "Opus"), ("mp3", "MP3"), ("aac", "AAC")];

/// The bitrate limits offered, in kbps.
const STREAM_BITRATES: [u32; 5] = [320, 256, 192, 128, 96];

const CARD_H: f32 = 114.0;
const GAP: f32 = 10.0;

#[derive(Clone)]
struct ServerCard {
    at: CardRef,
    id: String,
    name: String,
    addr: String,
    status: Option<String>,
}

fn server_cards(app: &AulosApp) -> Vec<ServerCard> {
    let p = &app.session.providers;
    let mpd = p
        .mpd_edit_states
        .iter()
        .enumerate()
        .map(|(i, s)| ServerCard {
            at: CardRef {
                kind: Kind::Mpd,
                index: i,
            },
            id: s.id.clone(),
            name: s.name.clone(),
            addr: format!("{}:{}", s.host, s.port),
            status: p.mpd_connection_status.get(i).cloned().flatten(),
        });
    let sub = p
        .subsonic_edit_states
        .iter()
        .enumerate()
        .map(|(i, s)| ServerCard {
            at: CardRef {
                kind: Kind::Subsonic,
                index: i,
            },
            id: s.id.clone(),
            name: s.name.clone(),
            addr: s.url.clone(),
            status: p.subsonic_connection_status.get(i).cloned().flatten(),
        });
    mpd.chain(sub).collect()
}

fn valid(app: &AulosApp, at: CardRef) -> bool {
    let p = &app.session.providers;
    match at.kind {
        Kind::Mpd => at.index < p.mpd_edit_states.len(),
        Kind::Subsonic => at.index < p.subsonic_edit_states.len(),
    }
}

/// Opens the editor of card `at` (loading its fields), or closes it if it is the open one.
pub fn toggle_editor(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    if app.views.settings.edit == Some(at) {
        discard_editor(app, cx);
        cx.notify();
    } else {
        open_editor(app, at, cx);
    }
}

/// Closes the open editor without saving: a saved card goes back to what the config holds, a
/// card never saved is dropped.
pub fn discard_editor(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let st = &mut app.views.settings;
    st.edit_error = None;
    let Some(at) = st.edit.take() else {
        return;
    };
    if !valid(app, at) {
        return;
    }
    if configured(app, at) {
        reset_editor_fields(app, at, cx);
    } else {
        remove_server(app, at, cx);
    }
}

/// Whether card `at` is saved in the config.
fn configured(app: &AulosApp, at: CardRef) -> bool {
    let cfg = &app.session.config.config;
    match at.kind {
        Kind::Mpd => at.index < cfg.mpd_servers.len(),
        Kind::Subsonic => at.index < cfg.subsonic_servers.len(),
    }
}

/// Opens the editor of card `at`, filling the fields from the card.
pub fn open_editor(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    super::ensure_fields(app, cx);
    // The other editor's unsaved card is the last of its kind, so `at` keeps its index.
    if app.views.settings.edit != Some(at) {
        discard_editor(app, cx);
    }
    if !valid(app, at) {
        return;
    }
    let f = app.views.settings.fields.clone().expect("fields exist");
    let p = &app.session.providers;
    let (name, a, b, password) = match at.kind {
        Kind::Mpd => {
            let s = &p.mpd_edit_states[at.index];
            (
                s.name.clone(),
                s.host.clone(),
                s.port.clone(),
                s.password.clone(),
            )
        }
        Kind::Subsonic => {
            let s = &p.subsonic_edit_states[at.index];
            (
                s.name.clone(),
                s.url.clone(),
                s.username.clone(),
                s.password.clone(),
            )
        }
    };
    f.ed_name.set_text(&name, cx);
    f.ed_a.set_text(&a, cx);
    f.ed_b.set_text(&b, cx);
    f.ed_password.set_text(&password, cx);
    let st = &mut app.views.settings;
    st.edit = Some(at);
    st.edit_error = None;
    cx.notify();
}

/// Copies what was typed into the open editor's card (the cards and the tests read it there).
fn sync_editor(app: &mut AulosApp, f: &super::Fields, cx: &mut Context<AulosApp>) {
    let Some(at) = app.views.settings.edit else {
        return;
    };
    if !valid(app, at) {
        app.views.settings.edit = None;
        return;
    }
    let (name, a, b, password) = (
        f.ed_name.text(cx),
        f.ed_a.text(cx),
        f.ed_b.text(cx),
        f.ed_password.text(),
    );
    let p = &mut app.session.providers;
    match at.kind {
        Kind::Mpd => {
            let s = &mut p.mpd_edit_states[at.index];
            assign(&mut s.name, name);
            assign(&mut s.host, a);
            assign(&mut s.port, b);
            assign(&mut s.password, password);
        }
        Kind::Subsonic => {
            let s = &mut p.subsonic_edit_states[at.index];
            assign(&mut s.name, name);
            assign(&mut s.url, a);
            assign(&mut s.username, b);
            assign(&mut s.password, password);
        }
    }
}

fn assign(slot: &mut String, value: String) {
    if *slot != value {
        *slot = value;
    }
}

fn start_test(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    let p = &mut app.session.providers;
    let effect = match at.kind {
        Kind::Mpd => {
            if let Some(s) = p.mpd_connection_status.get_mut(at.index) {
                *s = None;
            }
            p.test_mpd_connection(at.index)
        }
        Kind::Subsonic => {
            if let Some(s) = p.subsonic_connection_status.get_mut(at.index) {
                *s = None;
            }
            p.test_subsonic_connection(at.index)
        }
    };
    if !app.views.settings.testing.contains(&at) {
        app.views.settings.testing.push(at);
    }
    app.run(effect, cx);
}

fn save_server(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    let p = &app.session.providers;
    let problem = match at.kind {
        Kind::Mpd => {
            let s = &p.mpd_edit_states[at.index];
            if s.name.trim().is_empty() || s.host.trim().is_empty() {
                Some(aulos_core::fl!("settings-err-name-host"))
            } else if s.port.trim().parse::<u16>().is_err() {
                Some(aulos_core::fl!("settings-err-port"))
            } else {
                None
            }
        }
        Kind::Subsonic => {
            let s = &p.subsonic_edit_states[at.index];
            if s.name.trim().is_empty() || s.url.trim().is_empty() {
                Some(aulos_core::fl!("settings-err-name-url"))
            } else if !s.url.trim().starts_with("http://") && !s.url.trim().starts_with("https://")
            {
                Some(aulos_core::fl!("settings-err-url-scheme"))
            } else if s.username.trim().is_empty() {
                Some(aulos_core::fl!("settings-err-username"))
            } else {
                None
            }
        }
    };
    if let Some(p) = problem {
        app.views.settings.edit_error = Some(p);
        cx.notify();
        return;
    }
    match at.kind {
        Kind::Mpd => {
            let reload = app.session.save_mpd_server(at.index);
            app.run(reload, cx);
        }
        Kind::Subsonic => {
            let reinit = app.session.save_subsonic_server(at.index);
            app.run(reinit, cx);
        }
    }
    let st = &mut app.views.settings;
    st.edit = None;
    st.edit_error = None;
    st.testing.clear();
    app.toast(aulos_core::fl!("settings-server-saved"), cx);
}

fn remove_server(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    match at.kind {
        Kind::Mpd => {
            let reload = app.session.remove_mpd_server(at.index);
            app.run(reload, cx);
        }
        Kind::Subsonic => {
            let reinit = app.session.remove_subsonic_server(at.index);
            app.run(reinit, cx);
        }
    }
    app.views.settings.testing.clear();
}

/// Drops unsaved edits of a configured card by rebuilding it from the config.
fn reset_editor_fields(app: &mut AulosApp, at: CardRef, cx: &mut Context<AulosApp>) {
    let effect = match at.kind {
        Kind::Mpd => app.session.reset_mpd_card(at.index),
        Kind::Subsonic => app.session.reset_subsonic_card(at.index),
    };
    app.run(effect, cx);
}

/// The editor's Remove button: a saved server is only removed once confirmed.
fn ask_remove(app: &mut AulosApp, at: CardRef, window: &mut Window, cx: &mut Context<AulosApp>) {
    if !configured(app, at) {
        discard_editor(app, cx);
        cx.notify();
        return;
    }
    let p = &app.session.providers;
    let body = match at.kind {
        Kind::Mpd => p
            .mpd_edit_states
            .get(at.index)
            .map(|s| aulos_core::fl!("settings-server-remove-confirm", name = s.name.as_str())),
        Kind::Subsonic => p.subsonic_edit_states.get(at.index).map(|s| {
            aulos_core::fl!(
                "settings-server-remove-cached-confirm",
                name = s.name.as_str()
            )
        }),
    };
    let Some(body) = body else {
        return;
    };
    app.confirm(
        aulos_core::fl!("remove"),
        body,
        aulos_core::fl!("remove"),
        true,
        move |app, _, cx| {
            remove_server(app, at, cx);
            let st = &mut app.views.settings;
            st.edit = None;
            st.edit_error = None;
            cx.notify();
        },
        window,
        cx,
    );
}

pub fn view(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    sync_editor(app, &env.f, cx);
    let mut sec = section(
        heading(
            env,
            aulos_core::fl!("settings-sec-sources"),
            aulos_core::fl!("settings-sources-note"),
        )
        .mb(dp(6.0)),
    );

    let cards = server_cards(app);
    // A finished test (its status arrived) is no longer "testing".
    app.views
        .settings
        .testing
        .retain(|c| cards.iter().any(|k| k.at == *c && k.status.is_none()));
    let active_id = app.session.providers.registry.active_id().to_owned();

    if cards.is_empty() {
        sec = sec.child(
            note(env, aulos_core::fl!("settings-sources-empty"))
                .text_color(pal.text_2)
                .pb(dp(8.0)),
        );
    } else {
        let cols = (((env.width + GAP) / (210.0 + GAP)).floor() as u16).max(1);
        let mut grid = div().w_full().grid().grid_cols(cols).gap(dp(GAP));
        for card in &cards {
            let testing = app.views.settings.testing.contains(&card.at);
            let editing = app.views.settings.edit == Some(card.at);
            let active = card.id == active_id;
            grid = grid.child(server_card(env, card, testing, editing, active, cx));
        }
        sec = sec.child(grid);
    }

    let add = |id: &'static str, label: String, kind: Kind, cx: &mut Context<AulosApp>| {
        Pill::new(id, label, PillKind::Ghost)
            .icon(Icon::Plus)
            .height(28.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                // Before adding: dropping an unsaved card afterwards would shift the new one.
                discard_editor(app, cx);
                let p = &mut app.session.providers;
                let index = match kind {
                    Kind::Mpd => {
                        p.add_mpd_card();
                        p.mpd_edit_states.len() - 1
                    }
                    Kind::Subsonic => {
                        p.add_subsonic_card();
                        p.subsonic_edit_states.len() - 1
                    }
                };
                open_editor(app, CardRef { kind, index }, cx);
            }))
    };
    let mut adds = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(dp(8.0))
        .mt(dp(10.0));
    // A browser cannot open MPD's TCP connection.
    if cfg!(not(target_arch = "wasm32")) {
        adds = adds.child(add(
            "add-mpd",
            aulos_core::fl!("settings-add-mpd"),
            Kind::Mpd,
            cx,
        ));
    }
    sec = sec.child(adds.child(add(
        "add-subsonic",
        aulos_core::fl!("settings-add-subsonic"),
        Kind::Subsonic,
        cx,
    )));

    if let Some(at) = app.views.settings.edit {
        sec = sec.child(editor(app, env, at, cx).mt(dp(8.0)));
    }
    sec
}

fn server_card(
    env: &Env,
    card: &ServerCard,
    testing: bool,
    editing: bool,
    active: bool,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = env.pal;
    let (dot, text, text_color): (Rgba, String, Rgba) = if testing {
        (
            pal.warn,
            aulos_core::fl!("settings-card-testing"),
            pal.text_1,
        )
    } else if let Some(s) = &card.status {
        // A failed test reads `<failure>: <reason>`; a success is the bare word.
        if s.contains(':') {
            (pal.danger, s.clone(), pal.danger)
        } else {
            (pal.ok, s.clone(), pal.text_1)
        }
    } else if active {
        (pal.ok, aulos_core::fl!("settings-card-active"), pal.text_1)
    } else {
        (
            pal.text_4,
            aulos_core::fl!("settings-card-untested"),
            pal.text_3,
        )
    };
    let failed = !testing && card.status.as_deref().is_some_and(|s| s.contains(':'));
    let border = if editing {
        env.accent.fill
    } else if failed {
        pal.danger.opacity(0.35)
    } else {
        pal.stroke
    };
    let glyph = if card.at.kind == Kind::Mpd {
        Icon::HardDrives
    } else {
        Icon::Cloud
    };
    let at = card.at;
    let (label, label_icon) = if testing {
        (aulos_core::fl!("settings-card-testing-btn"), None)
    } else if failed {
        (
            aulos_core::fl!("settings-retry"),
            Some(Icon::ArrowClockwise),
        )
    } else {
        (aulos_core::fl!("settings-test"), Some(Icon::PlugsConnected))
    };
    let mut test = Pill::new(
        ("card-test", card.at.index + card.at.kind as usize * 1000),
        label,
        PillKind::Secondary,
    )
    .height(26.0)
    .enabled(!testing)
    .on_click(cx.listener(move |app, _, _, cx| start_test(app, at, cx)));
    if let Some(i) = label_icon {
        test = test.icon(i);
    }
    let edit = Pill::new(
        ("card-edit", card.at.index + card.at.kind as usize * 1000),
        aulos_core::fl!("settings-edit"),
        PillKind::Ghost,
    )
    .height(26.0)
    .on_click(cx.listener(move |app, _, _, cx| toggle_editor(app, at, cx)));
    let mut buttons = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(6.0))
        .h(dp(26.0))
        .mt(dp(9.0));
    if testing {
        buttons = buttons.child(icon(Icon::CircleNotch, 14.0, false, pal.text_2));
    }
    div()
        .flex()
        .flex_col()
        .h(dp(CARD_H))
        .min_w_0()
        .p(dp(12.0))
        .rounded(dp(10.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(10.0))
                .h(dp(32.0))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(dp(30.0))
                        .rounded(dp(7.0))
                        .bg(pal.surface_sel)
                        .child(icon(glyph, 16.0, false, pal.text)),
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
                                .child(card.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(font_mono())
                                .text_size(dp(11.0))
                                .text_color(pal.text_2)
                                .child(card.addr.clone()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .h(dp(16.0))
                .mt(dp(9.0))
                .child(div().flex_none().size(dp(8.0)).rounded(px(4.0)).bg(dot))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(dp(12.0))
                        .text_color(text_color)
                        .child(text),
                ),
        )
        .child(buttons.child(test).child(edit))
}

fn input(field: &crate::widgets::InputField, hint: &str) -> impl IntoElement {
    div()
        .w_full()
        .max_w(dp(420.0))
        .child(TextField::new(field).placeholder(hint.to_owned()))
}

fn secret_input(secret: &SecretField) -> impl IntoElement {
    div().w_full().max_w(dp(420.0)).child(secret.field())
}

fn editor(app: &mut AulosApp, env: &Env, at: CardRef, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    let f = &env.f;
    let p = &app.session.providers;
    let status = match at.kind {
        Kind::Mpd => p.mpd_connection_status.get(at.index).cloned().flatten(),
        Kind::Subsonic => p
            .subsonic_connection_status
            .get(at.index)
            .cloned()
            .flatten(),
    };
    let testing = app.views.settings.testing.contains(&at);
    let error = app.views.settings.edit_error.clone();

    let title = |text: String| {
        div()
            .pb(dp(10.0))
            .text_size(dp(14.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text)
            .child(text)
    };
    let gap = || div().h(dp(10.0));
    let mut body = card(env).child(match at.kind {
        Kind::Mpd => title(aulos_core::fl!("settings-editor-mpd-title")),
        Kind::Subsonic => title(aulos_core::fl!("settings-editor-subsonic-title")),
    });
    match at.kind {
        Kind::Mpd => {
            body = body
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-name"),
                    input(&f.ed_name, &aulos_core::fl!("settings-field-mpd-name-hint")),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-host"),
                    input(&f.ed_a, "localhost"),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-port"),
                    input(&f.ed_b, "6600"),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-password-optional"),
                    secret_input(&f.ed_password),
                ))
                .child(gap());
        }
        Kind::Subsonic => {
            let s = &p.subsonic_edit_states[at.index];
            let (accept, format, bitrate) = (
                s.accept_invalid_certs,
                s.transcoding_format.clone(),
                s.transcoding_max_bitrate,
            );
            let index = at.index;
            body = body
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-name"),
                    input(&f.ed_name, "Navidrome"),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-server-url"),
                    input(&f.ed_a, "https://music.example.com"),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-username"),
                    input(&f.ed_b, ""),
                ))
                .child(gap())
                .child(field(
                    env,
                    aulos_core::fl!("settings-field-password-or-key"),
                    secret_input(&f.ed_password),
                ))
                .child(gap())
                .child(tls_row(env, accept, index))
                .child(gap())
                .child(stream_quality(env, index, format, bitrate));
        }
    }
    if let Some(e) = error {
        body = body.child(
            div()
                .pb(dp(8.0))
                .text_size(dp(12.0))
                .text_color(pal.danger)
                .child(e),
        );
    }
    if testing {
        body = body.child(
            div()
                .pb(dp(8.0))
                .text_size(dp(12.0))
                .text_color(pal.warn)
                .child(aulos_core::fl!("settings-testing-connection")),
        );
    } else if let Some(s) = status {
        let color = if s.contains(':') { pal.danger } else { pal.ok };
        body = body.child(
            div()
                .pb(dp(8.0))
                .text_size(dp(12.0))
                .text_color(color)
                .child(s),
        );
    }
    let buttons = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(dp(8.0))
        .child(
            Pill::new("editor-save", aulos_core::fl!("save"), PillKind::Primary)
                .height(30.0)
                .on_click(cx.listener(move |app, _, _, cx| save_server(app, at, cx))),
        )
        .child(
            Pill::new(
                "editor-test",
                aulos_core::fl!("settings-test-connection"),
                PillKind::Secondary,
            )
            .icon(Icon::PlugsConnected)
            .height(30.0)
            .enabled(!testing)
            .on_click(cx.listener(move |app, _, _, cx| start_test(app, at, cx))),
        )
        .child(
            Pill::new(
                "editor-cancel",
                aulos_core::fl!("settings-cancel"),
                PillKind::Ghost,
            )
            .height(30.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                discard_editor(app, cx);
                cx.notify();
            })),
        )
        .child(
            Pill::new("editor-remove", aulos_core::fl!("remove"), PillKind::Danger)
                .icon(Icon::Trash)
                .height(30.0)
                .on_click(cx.listener(move |app, _, window, cx| ask_remove(app, at, window, cx))),
        );
    let buttons = if at.kind == Kind::Subsonic {
        buttons.child(
            Pill::new(
                "editor-scan",
                aulos_core::fl!("settings-start-scan"),
                PillKind::Secondary,
            )
            .icon(Icon::ArrowClockwise)
            .height(30.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                let effect = app.session.providers.start_subsonic_scan(at.index);
                app.run(effect, cx);
            })),
        )
    } else {
        buttons
    };
    body.child(buttons)
}

/// The streaming quality of a Subsonic server: the format and the bitrate limit its songs are
/// converted to while streaming. Both default to the original file.
fn stream_quality(env: &Env, index: usize, format: Option<String>, bitrate: Option<u32>) -> Div {
    let pal = env.pal;
    // `raw` is the Subsonic API's word for no conversion: it reads as the original, and stays
    // stored until another format is picked.
    let format = format.filter(|f| !f.eq_ignore_ascii_case("raw"));
    let mut formats: Vec<(Option<String>, String)> =
        vec![(None, aulos_core::fl!("settings-stream-original"))];
    formats.extend(
        STREAM_FORMATS
            .iter()
            .map(|(value, name)| (Some((*value).to_owned()), (*name).to_owned())),
    );
    // A format this list lacks (a hand-edited settings file) is shown as it is and stays
    // selectable, rather than being silently replaced.
    if let Some(unknown) = format
        .as_deref()
        .filter(|f| STREAM_FORMATS.iter().all(|(value, _)| value != f))
    {
        formats.push((Some(unknown.to_owned()), unknown.to_owned()));
    }
    let at = formats
        .iter()
        .position(|(value, _)| *value == format)
        .unwrap_or(0);
    let names: Vec<String> = formats.iter().map(|(_, name)| name.clone()).collect();
    let format_select = SelectBox::new(
        "stream-format",
        names[at].clone(),
        names,
        env.app.clone(),
        move |app, i, _, cx| {
            if let Some(s) = app.session.providers.subsonic_edit_states.get_mut(index) {
                s.transcoding_format = formats[i].0.clone();
            }
            cx.notify();
        },
    );

    // Zero means no limit, the same as none.
    let bitrate = bitrate.filter(|&b| b > 0);
    let mut limits: Vec<Option<u32>> = vec![None];
    limits.extend(STREAM_BITRATES.iter().map(|&b| Some(b)));
    if bitrate.is_some() && !limits.contains(&bitrate) {
        limits.push(bitrate);
    }
    let at = limits.iter().position(|l| *l == bitrate).unwrap_or(0);
    let names: Vec<String> = limits
        .iter()
        .map(|limit| match limit {
            None => aulos_core::fl!("settings-stream-bitrate-unlimited"),
            Some(kbps) => aulos_core::fl!("settings-stream-bitrate-kbps", kbps = kbps.to_string()),
        })
        .collect();
    let bitrate_select = SelectBox::new(
        "stream-bitrate",
        names[at].clone(),
        names,
        env.app.clone(),
        move |app, i, _, cx| {
            if let Some(s) = app.session.providers.subsonic_edit_states.get_mut(index) {
                s.transcoding_max_bitrate = limits[i];
            }
            cx.notify();
        },
    );
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("settings-stream-quality-title")),
        )
        .child(field(
            env,
            aulos_core::fl!("settings-field-stream-format"),
            format_select,
        ))
        .child(field(
            env,
            aulos_core::fl!("settings-field-stream-bitrate"),
            bitrate_select,
        ))
        .child(note(env, aulos_core::fl!("settings-stream-note")).text_color(pal.text_2))
        .pb(dp(10.0))
}

/// The "accept invalid certificates" switch. `fetch` cannot skip certificate checks: in the
/// browser the browser alone decides which certificates it trusts, so there is a note instead.
fn tls_row(env: &Env, accept: bool, index: usize) -> Div {
    let pal = env.pal;
    if cfg!(target_arch = "wasm32") {
        return div()
            .flex()
            .flex_col()
            .gap(dp(6.0))
            .text_size(dp(12.0))
            .child(
                div()
                    .text_color(pal.text_2)
                    .child(aulos_core::fl!("settings-web-tls-note")),
            )
            .child(
                div()
                    .text_color(pal.warn)
                    .child(aulos_core::fl!("settings-web-password-note")),
            );
    }
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .child(
            Toggle::new("accept-invalid-certs", accept)
                .label(aulos_core::fl!("settings-accept-invalid-certs"))
                .on_change(env.act(move |app, on, _, cx| {
                    if let Some(s) = app.session.providers.subsonic_edit_states.get_mut(index) {
                        s.accept_invalid_certs = on;
                    }
                    cx.notify();
                })),
        )
        .child(
            div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("settings-accept-invalid-certs")),
        )
}
