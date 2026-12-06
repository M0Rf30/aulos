//! Modal dialogs drawn over everything: confirm, text prompt, and page-drawn custom bodies (see
//! `AulosApp::confirm/prompt/open_dialog`).

use gpui::ColorExt as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Rgba, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::{CustomDialog, Dialog};
use crate::theme::{Palette, dp, radius};
use crate::widgets::{Icon, InputField, Pill, PillKind, TextField, icon};

/// UI-only state of the overlays: nothing yet (the open dialog lives in `AulosApp::overlays`).
#[derive(Default)]
pub struct State {}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Whether a dialog is open.
pub fn active(app: &AulosApp) -> bool {
    app.dialog_open()
}

/// A scrim over the window with `card` centred on it. A click on the scrim dismisses the dialog.
fn modal(card: gpui::Div, pal: &Palette, cx: &mut Context<AulosApp>) -> AnyElement {
    div()
        .id("dialog-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(pal.scrim())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| app.close_dialog(cx)),
        )
        .child(
            card.occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        )
        .into_any_element()
}

fn card(width: f32, pal: &Palette) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w(dp(width))
        .max_w_full()
        .p(dp(20.0))
        .gap(dp(12.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke_strong)
        .rounded(dp(radius::LG))
        .shadow_lg()
        .text_color(pal.text)
}

/// A 40 dp tinted disc with a centred glyph: the dialog's header mark.
fn mark(glyph: Icon, color: Rgba) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(40.0))
        .rounded(dp(20.0))
        .bg(color.opacity(0.14))
        .child(icon(glyph, 20.0, false, color))
}

fn title(text: String) -> gpui::Div {
    div()
        .text_size(dp(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn body_text(text: String, pal: &Palette) -> gpui::Div {
    div().text_size(dp(12.5)).text_color(pal.text_2).child(text)
}

fn footer() -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(dp(8.0))
        .pt(dp(4.0))
}

fn cancel_button(cx: &mut Context<AulosApp>) -> Pill {
    Pill::new(
        "dialog-cancel",
        aulos_core::fl!("overlays-cancel"),
        PillKind::Secondary,
    )
    .height(30.0)
    .on_click(cx.listener(|app, _, _, cx| app.close_dialog(cx)))
}

/// The dialog layer: `None` when no dialog is open.
pub fn render(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    enum Kind {
        Confirm {
            title: String,
            body: String,
            confirm: String,
            danger: bool,
        },
        Prompt {
            title: String,
            label: String,
            hint: String,
            submit: String,
            input: InputField,
        },
        Custom(CustomDialog),
    }
    let kind = match app.overlays.dialog.as_ref()? {
        Dialog::Confirm(d) => Kind::Confirm {
            title: d.title.clone(),
            body: d.body.clone(),
            confirm: d.confirm.clone(),
            danger: d.danger,
        },
        Dialog::Prompt(d) => Kind::Prompt {
            title: d.title.clone(),
            label: d.label.clone(),
            hint: d.hint.clone(),
            submit: d.submit.clone(),
            input: d.input.clone(),
        },
        Dialog::Custom(d) => Kind::Custom(d.clone()),
    };
    let body = match kind {
        Kind::Confirm {
            title: heading,
            body,
            confirm,
            danger,
        } => {
            let tone = if danger { pal.danger } else { pal.warn };
            let glyph = if danger {
                Icon::Warning
            } else {
                Icon::ArrowsLeftRight
            };
            let accept = Pill::new(
                "dialog-accept",
                confirm,
                if danger {
                    PillKind::Danger
                } else {
                    PillKind::Primary
                },
            )
            .height(30.0)
            .on_click(cx.listener(|app, _, window, cx| app.accept_dialog(window, cx)));
            card(420.0, &pal)
                .child(
                    div().flex().gap(dp(14.0)).child(mark(glyph, tone)).child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(dp(6.0))
                            .child(title(heading))
                            .child(body_text(body, &pal)),
                    ),
                )
                .child(footer().child(cancel_button(cx)).child(accept))
        }
        Kind::Prompt {
            title: heading,
            label,
            hint,
            submit,
            input,
        } => {
            let ready = !input.is_empty(cx);
            let app_entity = cx.entity();
            let field = TextField::new(&input)
                .placeholder(hint)
                .on_submit(move |window, cx| {
                    app_entity.update(cx, |app, cx| app.accept_dialog(window, cx));
                });
            let accept = Pill::new("dialog-accept", submit, PillKind::Primary)
                .height(30.0)
                .enabled(ready)
                .on_click(cx.listener(|app, _, window, cx| app.accept_dialog(window, cx)));
            card(420.0, &pal)
                .child(title(heading))
                .child(body_text(label, &pal))
                .child(field)
                .child(footer().child(cancel_button(cx)).child(accept))
        }
        Kind::Custom(custom) => {
            let content = (custom.body)(app, window, cx);
            card(custom.width, &pal).child(content)
        }
    };
    Some(modal(body, &pal, cx))
}

/// A provider connection failed (`ProviderConnectFailed`): an error toast naming the provider and
/// the reason. The egui app opens a retry / "edit server" dialog (and, for a Subsonic server that
/// rejected the credentials, a sign-in dialog); the Settings page owner can build those on
/// `AulosApp::open_dialog` and call them from here.
pub fn on_connect_failed(
    app: &mut AulosApp,
    provider: &str,
    reason: &str,
    unauthorized: bool,
    cx: &mut Context<AulosApp>,
) {
    log::warn!("source {provider} unreachable: {reason}");
    let heading = if unauthorized {
        aulos_core::fl!("overlays-auth-title", name = provider.to_owned())
    } else {
        aulos_core::fl!("overlays-connect-title", provider = provider.to_owned())
    };
    app.toast_error(format!("{heading}: {reason}"), cx);
}

/// Asks before switching to source `index` stops the playback.
pub fn confirm_switch(
    app: &mut AulosApp,
    index: usize,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    let Some((_, name)) = app.session.providers.provider_list.get(index).cloned() else {
        return;
    };
    app.confirm(
        aulos_core::fl!("overlays-switch-title", name = name),
        aulos_core::fl!("overlays-switch-body"),
        aulos_core::fl!("overlays-switch"),
        false,
        move |app, _, cx| {
            let update = app.session.switch_provider(index);
            app.run(update, cx);
        },
        window,
        cx,
    );
}
