//! Modal dialogs drawn over everything: confirm, text prompt, and page-drawn custom bodies (see
//! `AulosApp::confirm/prompt/open_dialog`).

use gpui::ColorExt as _;
use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Rgba, Role, StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::{CustomDialog, Dialog};
use crate::theme::{Palette, dp, radius, size};
use crate::widgets::{Icon, InputCancel, InputField, Pill, PillKind, TextField, icon};

/// UI-only state of the overlays (the open dialog lives in `AulosApp::overlays`): the source
/// connect and sign-in dialogs' contents.
#[derive(Default)]
pub struct State {
    pub sources: super::source_dialogs::State,
}

/// A scrim over the window with `card` centred on it. A click on the scrim dismisses the dialog.
fn modal(
    card: gpui::Div,
    label: String,
    focus: &FocusHandle,
    pal: &Palette,
    window: &Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    // The card stays above the soft keyboard and out from under the system bars.
    let insets = window.insets().effective();
    div()
        .id("dialog-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .pt(insets.top.max(gpui::px(0.0)))
        .pb(insets.bottom.max(gpui::px(0.0)))
        .flex()
        .items_center()
        .justify_center()
        .bg(pal.scrim())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| app.close_dialog(cx)),
        )
        .child(
            // Focus lives inside the card while it is open (Tab cycles in it, see
            // `AulosApp::move_focus`), and screen readers treat it as a modal dialog.
            card.id("dialog")
                .track_focus(focus)
                .tab_group()
                .role(Role::Dialog)
                .aria_modal(true)
                .aria_label(label)
                .occlude()
                .max_h_full()
                .overflow_y_scroll()
                .on_action(cx.listener(|app, _: &InputCancel, _, cx| app.close_dialog(cx)))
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
pub(super) fn mark(glyph: Icon, color: Rgba) -> gpui::Div {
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

pub(super) fn title(text: String) -> gpui::Div {
    div()
        .text_size(dp(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub(super) fn body_text(text: String, pal: &Palette) -> gpui::Div {
    div().text_size(dp(12.5)).text_color(pal.text_2).child(text)
}

pub(super) fn footer() -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(dp(8.0))
        .pt(dp(4.0))
}

/// The height of a dialog's buttons: finger-sized on touch screens.
pub(super) fn button_height() -> f32 {
    if cfg!(target_os = "android") || crate::widgets::gesture::touch_ui() {
        size::TOUCH
    } else {
        30.0
    }
}

pub(super) fn cancel_button(cx: &mut Context<AulosApp>) -> Pill {
    Pill::new(
        "dialog-cancel",
        aulos_core::fl!("overlays-cancel"),
        PillKind::Secondary,
    )
    .height(button_height())
    .on_click(cx.listener(|app, _, _, cx| app.close_dialog(cx)))
}

/// The dialog layer: `None` when no dialog is open.
pub fn render(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let focus = app.dialog_focus_handle(cx);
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
    if let Some(viewer) = super::zoom::render(app, &focus, window, cx) {
        return Some(viewer);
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
        Dialog::Image(_) => return None,
    };
    let mut name = String::new();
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
            name = heading.clone();
            let accept = Pill::new(
                "dialog-accept",
                confirm,
                if danger {
                    PillKind::Danger
                } else {
                    PillKind::Primary
                },
            )
            .height(button_height())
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
            name = heading.clone();
            let ready = !input.is_empty(cx);
            let app_entity = cx.entity();
            let field = TextField::new(&input)
                .placeholder(hint)
                .on_submit(move |window, cx| {
                    app_entity.update(cx, |app, cx| app.accept_dialog(window, cx));
                });
            let accept = Pill::new("dialog-accept", submit, PillKind::Primary)
                .height(button_height())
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
    Some(modal(body, name, &focus, &pal, window, cx))
}

/// A provider connection failed (`ProviderConnectFailed`): the retry / "edit server" dialog, or
/// the sign-in dialog for a Subsonic server that rejected the credentials.
pub fn on_connect_failed(
    app: &mut AulosApp,
    provider: &str,
    reason: &str,
    unauthorized: bool,
    cx: &mut Context<AulosApp>,
) {
    super::source_dialogs::on_connect_failed(app, provider, reason, unauthorized, cx);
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
