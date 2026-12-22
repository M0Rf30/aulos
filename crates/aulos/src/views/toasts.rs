//! The toast stack: pills centred above the now bar, newest at the bottom. Raise toasts with
//! `AulosApp::toast / toast_error / toast_rich`; the model lives in `crate::toast`.

use gpui::ColorExt as _;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::theme::{dp, ink_on, size};
use crate::toast::{Toast, ToastAction, ToastKind};
use crate::views::chrome::window_height;
use crate::widgets::{ControlExt, Icon, icon};

/// Runs the action chip of toast `id` and dismisses the toast.
pub fn run_action(app: &mut AulosApp, id: u64, cx: &mut Context<AulosApp>) {
    let Some(at) = app.overlays.toasts.iter().position(|t| t.id == id) else {
        return;
    };
    let toast = app.overlays.toasts.remove(at);
    match toast.action {
        Some(ToastAction::RestoreStation(station)) => {
            let effect = app.session.radio.restore(station);
            app.run(effect, cx);
        }
        Some(ToastAction::AllowMusicFolders) => super::settings::allow_pending_folders(app, cx),
        Some(ToastAction::UndoQueue) => {
            let update = app.session.queue_undo();
            app.run(update, cx);
        }
        None => {}
    }
    cx.notify();
}

/// How long a toast takes to fade out at the end of its life.
pub const FADE_OUT: Duration = Duration::from_millis(250);

/// The opacity a toast has `age` into its `life`: it fades out over the last [`FADE_OUT`].
pub fn fade_out(age: Duration, life: Duration) -> f32 {
    (life.saturating_sub(age).as_secs_f32() / FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
}

/// What a screen reader says for `toast`.
fn toast_text(toast: &Toast) -> String {
    match &toast.subject {
        Some(subject) => format!("{} {}{}", toast.text, subject, toast.suffix),
        None => toast.text.to_string(),
    }
}

fn pill(toast: &Toast, app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let fade_out = if app.session.config.config.reduce_motion {
        1.0
    } else {
        fade_out(toast.born.elapsed(), toast.life)
    };
    let (bg, fg) = match toast.kind {
        ToastKind::Info => (pal.text, pal.bg),
        ToastKind::Error => (pal.danger, ink_on(pal.danger)),
    };
    let fg: gpui::Rgba = fg;
    let id = toast.id;
    let glyph = toast.icon.unwrap_or(match toast.kind {
        ToastKind::Info => Icon::Info,
        ToastKind::Error => Icon::WarningCircle,
    });
    let max_w = (app.width - 24.0).min(560.0);
    let touch = cfg!(target_os = "android") || crate::widgets::gesture::touch_ui();
    let (close_w, chip_h) = if touch {
        (size::TOUCH, size::TOUCH)
    } else {
        (26.0, 30.0)
    };
    let mut row = div()
        .id(("toast", id))
        // Announced when it appears: errors interrupt, the rest wait for a pause.
        .role(match toast.kind {
            ToastKind::Info => gpui::Role::Status,
            ToastKind::Error => gpui::Role::Alert,
        })
        .aria_live(match toast.kind {
            ToastKind::Info => gpui::accesskit::Live::Polite,
            ToastKind::Error => gpui::accesskit::Live::Assertive,
        })
        .aria_label(toast_text(toast))
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .min_h(dp(if touch { size::TOUCH } else { 42.0 }))
        .py(dp(6.0))
        // A click on the pill must not reach the row or button behind it.
        .occlude()
        .max_w(dp(max_w))
        .pl(dp(14.0))
        .pr(dp(6.0))
        .rounded(dp(10.0))
        .bg(bg)
        .border_1()
        .border_color(bg.opacity(0.2))
        .shadow_lg()
        .text_size(dp(13.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(icon(glyph, 15.0, false, fg))
        .child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                // Wraps rather than cutting off a reason or a name.
                .child(div().min_w_0().line_clamp(3).child(toast.text.clone()))
                .children(toast.subject.clone().map(|subject| {
                    div()
                        .flex()
                        .flex_none()
                        .child(div().font_weight(FontWeight::BOLD).child(subject))
                        .child(toast.suffix.clone())
                })),
        );
    if let Some(action) = &toast.action {
        row = row.child(
            div()
                .id(("toast-action", id))
                .control(&pal, gpui::Role::Button)
                .aria_label(action.label())
                .flex()
                .flex_none()
                .items_center()
                .h(dp(chip_h))
                .px(dp(12.0))
                .rounded(dp(7.0))
                .bg(fg.opacity(0.10))
                .hover_style(move |s| s.bg(fg.opacity(0.16)))
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .child(action.label())
                .on_click(cx.listener(move |app, _, _, cx| run_action(app, id, cx))),
        );
    }
    row.child(
        div()
            .id(("toast-close", id))
            .control(&pal, gpui::Role::Button)
            .aria_label(aulos_core::fl!("toast-dismiss"))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(dp(close_w))
            .h(dp(chip_h))
            .cursor_pointer()
            .opacity(0.6)
            .hover_style(|s| s.opacity(1.0))
            .child(icon(Icon::X, 13.0, false, fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| app.dismiss_toast(id, cx))),
    )
    .with_animation(
        ("toast-in", id),
        Animation::new(Duration::from_millis(120)),
        move |el, t| el.opacity(t.min(fade_out)),
    )
    .into_any_element()
}

pub fn render(app: &AulosApp, window: &Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let toasts = &app.overlays.toasts;
    // What the stack must stay clear of: the phone's transport, its bars, or the now bar.
    let phone_player =
        app.views.expanded.open && super::expanded::phone_layout(app.width, window_height(window));
    let keyboard = window.insets().ime.bottom > gpui::px(0.0);
    let lift = if phone_player {
        super::expanded::TOAST_CLEARANCE
    } else if app.views.mini.on || (app.compact() && keyboard) {
        8.0
    } else if app.compact() {
        size::MINI_BAR + size::TAB_BAR + 8.0
    } else {
        size::NOW_BAR + 16.0
    };
    // Above the system navigation.
    let bottom = window.insets().effective().bottom.max(gpui::px(0.0));
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(dp(lift).to_pixels(window.rem_size()) + bottom)
        .flex()
        .flex_col()
        .items_center()
        .gap(dp(8.0))
        .children(toasts.iter().map(|toast| pill(toast, app, cx)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_fades_out_over_the_end_of_its_life() {
        let life = Duration::from_secs(5);
        assert_eq!(fade_out(Duration::from_secs(1), life), 1.0);
        assert_eq!(fade_out(Duration::from_millis(4750), life), 1.0);
        assert!((fade_out(Duration::from_millis(4875), life) - 0.5).abs() < 1e-3);
        assert_eq!(fade_out(Duration::from_secs(6), life), 0.0);
    }
}
