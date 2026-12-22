//! The dialogs a failing source opens: the connect failure (retry, edit the server, go back to
//! the local library) and, for a Subsonic server that rejected the credentials, the sign-in.

use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::overlays::{body_text, button_height, footer, mark, title};
use crate::app::AulosApp;
use crate::overlay::{CustomDialog, Dialog, DialogBody};
use crate::theme::dp;
use crate::widgets::{Icon, InputField, Pill, PillKind, SecretField, TextField, caps_label, mono};

/// A source that could not be reached, as the connect dialog shows it.
pub struct ConnectFailure {
    provider: String,
    reason: String,
    /// Consecutive failures of this provider while the dialog stayed open.
    attempts: u32,
    mpd: Option<usize>,
    subsonic: Option<usize>,
}

/// The sign-in form of a rejected Subsonic server.
pub struct AuthDraft {
    provider: String,
    reason: String,
    index: usize,
    username: InputField,
    password: SecretField,
}

#[derive(Default)]
pub struct State {
    connect: Option<ConnectFailure>,
    auth: Option<AuthDraft>,
    /// The body of the dialog this module opened, to tell its dialog from any other one.
    body: Option<DialogBody>,
}

/// Whether the dialog on screen is the one this module opened.
fn ours(app: &AulosApp) -> bool {
    match (&app.overlays.dialog, &app.views.overlays.sources.body) {
        (Some(Dialog::Custom(d)), Some(body)) => Rc::ptr_eq(&d.body, body),
        _ => false,
    }
}

/// Runs `f` on the app with the main window, once the current update is over (a connect failure
/// arrives from a session event, which has no window).
fn with_window(
    cx: &mut Context<AulosApp>,
    f: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) + 'static,
) {
    let app = cx.entity();
    cx.defer(move |cx| {
        let Some(handle) = cx.windows().into_iter().next() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            app.update(cx, |app, cx| f(app, window, cx));
        });
    });
}

fn open(app: &mut AulosApp, width: f32, window: &mut Window, cx: &mut Context<AulosApp>) {
    let body: DialogBody = Rc::new(|app, _, cx| body(app, cx));
    app.views.overlays.sources.body = Some(body.clone());
    app.open_dialog(CustomDialog { width, body }, window, cx);
}

fn clear(app: &mut AulosApp) {
    let state = &mut app.views.overlays.sources;
    state.connect = None;
    state.auth = None;
    state.body = None;
}

fn close(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    clear(app);
    app.close_dialog(cx);
}

/// A provider connection failed: opens (or updates) the dialog for it.
pub fn on_connect_failed(
    app: &mut AulosApp,
    provider: &str,
    reason: &str,
    unauthorized: bool,
    cx: &mut Context<AulosApp>,
) {
    log::warn!("source {provider} unreachable: {reason}");
    let providers = &app.session.providers;
    let id = providers
        .provider_list
        .iter()
        .find(|(id, name)| id == provider || name == provider)
        .map(|(id, _)| id.clone())
        .unwrap_or_else(|| provider.to_owned());
    let mpd = providers.mpd_edit_states.iter().position(|s| s.id == id);
    let subsonic = providers
        .subsonic_edit_states
        .iter()
        .position(|s| s.id == id);
    let username = subsonic.map(|i| providers.subsonic_edit_states[i].username.clone());
    let mine = ours(app);
    let blocked = app.dialog_open() && !mine;
    if !mine {
        clear(app);
    }
    let state = &mut app.views.overlays.sources;

    if let Some(index) = subsonic.filter(|_| unauthorized) {
        // A dialog already open for this server stays as the user left it (typed text
        // included): reloads failing the same way must not reset or stack it.
        if state.auth.as_ref().is_some_and(|a| a.provider == provider) {
            return;
        }
        let username = username.unwrap_or_default();
        let (user, password) = (InputField::new(cx), SecretField::new(cx));
        user.set_text(&username, cx);
        state.connect = None;
        state.auth = Some(AuthDraft {
            provider: provider.to_owned(),
            reason: reason.to_owned(),
            index,
            username: user,
            password,
        });
        with_window(cx, |app, window, cx| {
            if let Some(draft) = &app.views.overlays.sources.auth {
                let field = draft.username.clone();
                open(app, 400.0, window, cx);
                field.focus(window, cx);
            }
        });
        return;
    }

    match state.connect.as_mut() {
        Some(c) if mine && c.provider == provider => {
            c.attempts += 1;
            c.reason = reason.to_owned();
            cx.notify();
        }
        _ => {
            if blocked {
                // Another dialog is waiting for an answer: do not replace it.
                let heading =
                    aulos_core::fl!("overlays-connect-title", provider = provider.to_owned());
                app.toast_error(format!("{heading}: {reason}"), cx);
                return;
            }
            state.auth = None;
            state.connect = Some(ConnectFailure {
                provider: provider.to_owned(),
                reason: reason.to_owned(),
                attempts: 1,
                mpd,
                subsonic,
            });
            with_window(cx, |app, window, cx| {
                if app.views.overlays.sources.connect.is_some() {
                    open(app, 460.0, window, cx);
                }
            });
        }
    }
}

fn body(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    if app.views.overlays.sources.auth.is_some() {
        auth_body(app, cx)
    } else if app.views.overlays.sources.connect.is_some() {
        connect_body(app, cx)
    } else {
        div().into_any_element()
    }
}

fn connect_body(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(failure) = &app.views.overlays.sources.connect else {
        return div().into_any_element();
    };
    let has_local = app
        .session
        .providers
        .provider_list
        .iter()
        .any(|(id, _)| id == "local");
    let heading = aulos_core::fl!(
        "overlays-connect-title",
        provider = failure.provider.clone()
    );
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(dp(6.0))
        .child(title(heading))
        .child(body_text(failure.reason.clone(), &pal));
    if failure.attempts > 1 {
        text = text.child(mono(
            aulos_core::fl!("overlays-connect-attempts", count = failure.attempts),
            pal.text_3,
        ));
    }
    let retry = Pill::new(
        "connect-retry",
        aulos_core::fl!("overlays-retry"),
        PillKind::Primary,
    )
    .icon(Icon::ArrowClockwise)
    .height(button_height())
    .on_click(cx.listener(|app, _, _, cx| {
        let Some(failure) = app.views.overlays.sources.connect.take() else {
            return;
        };
        close(app, cx);
        let providers = &app.session.providers;
        let effect = match (failure.mpd, failure.subsonic) {
            (Some(i), _) => providers.test_mpd_connection(i),
            (None, Some(i)) => providers.test_subsonic_connection(i),
            (None, None) => return,
        };
        app.run(effect, cx);
    }));
    let edit = Pill::new(
        "connect-edit",
        aulos_core::fl!("overlays-edit-server"),
        PillKind::Ghost,
    )
    .height(button_height())
    .on_click(cx.listener(|app, _, _, cx| {
        let failure = app.views.overlays.sources.connect.take();
        close(app, cx);
        match failure.and_then(|f| f.subsonic) {
            Some(i) => super::settings::open_subsonic_editor(app, i, cx),
            None => super::settings::open_section(app, 1, cx),
        }
    }));
    let mut buttons = footer();
    if has_local {
        buttons = buttons.child(
            Pill::new(
                "connect-local",
                aulos_core::fl!("overlays-local-only"),
                PillKind::Ghost,
            )
            .height(button_height())
            .on_click(cx.listener(|app, _, window, cx| {
                close(app, cx);
                let local = app
                    .session
                    .providers
                    .provider_list
                    .iter()
                    .position(|(id, _)| id == "local");
                if let Some(i) = local {
                    app.switch_source(i, window, cx);
                }
            })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(dp(12.0))
        .child(
            div()
                .flex()
                .gap(dp(14.0))
                .child(mark(Icon::WifiSlash, pal.danger))
                .child(text),
        )
        .child(buttons.child(edit).child(retry))
        .into_any_element()
}

fn auth_body(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(draft) = &app.views.overlays.sources.auth else {
        return div().into_any_element();
    };
    let name = app
        .session
        .providers
        .subsonic_edit_states
        .get(draft.index)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| draft.provider.clone());
    let heading = aulos_core::fl!("overlays-auth-title", name = name);
    let ready = !draft.username.is_empty(cx);
    let entity = cx.entity();
    let submit = move |window: &mut Window, cx: &mut gpui::App| {
        entity.update(cx, |app, cx| sign_in(app, window, cx));
    };
    let submit_user = submit.clone();
    let user_field = TextField::new(&draft.username)
        .placeholder(aulos_core::fl!("overlays-username"))
        .on_submit(move |window, cx| submit_user(window, cx));
    let pass_field = draft
        .password
        .field()
        .placeholder(aulos_core::fl!("overlays-password"))
        .on_submit(move |window, cx| submit(window, cx));
    let labelled = |label: String, field: TextField| {
        div()
            .flex()
            .flex_col()
            .gap(dp(4.0))
            .child(caps_label(label, pal.text_3))
            .child(field)
    };
    let head = div()
        .flex()
        .gap(dp(14.0))
        .child(mark(Icon::LockKey, pal.warn))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(dp(6.0))
                .child(title(heading))
                .child(body_text(aulos_core::fl!("overlays-auth-rejected"), &pal))
                .child(mono(draft.reason.clone(), pal.text_3)),
        );
    let sign_in_button = Pill::new(
        "auth-sign-in",
        aulos_core::fl!("overlays-sign-in"),
        PillKind::Primary,
    )
    .height(button_height())
    .enabled(ready)
    .on_click(cx.listener(|app, _, window, cx| sign_in(app, window, cx)));
    let cancel = Pill::new(
        "auth-cancel",
        aulos_core::fl!("overlays-cancel"),
        PillKind::Secondary,
    )
    .height(button_height())
    .on_click(cx.listener(|app, _, _, cx| close(app, cx)));
    div()
        .flex()
        .flex_col()
        .gap(dp(12.0))
        .child(head)
        .child(labelled(aulos_core::fl!("overlays-username"), user_field))
        .child(labelled(aulos_core::fl!("overlays-password"), pass_field))
        .child(footer().child(cancel).child(sign_in_button))
        .into_any_element()
}

/// Saves the typed credentials into the server and reconnects with them.
fn sign_in(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) {
    let Some(draft) = app.views.overlays.sources.auth.take() else {
        return;
    };
    let username = draft.username.text(cx);
    if username.is_empty() {
        app.views.overlays.sources.auth = Some(draft);
        return;
    }
    let password = draft.password.text();
    close(app, cx);
    if let Some(edit) = app
        .session
        .providers
        .subsonic_edit_states
        .get_mut(draft.index)
    {
        edit.username = username;
        edit.password = password;
        let reinit = app.session.save_subsonic_server(draft.index);
        app.run(reinit, cx);
    }
}
