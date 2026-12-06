//! Empty, error and loading states.

use gpui::ColorExt as _;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, ElementId, FontWeight, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, Window, div, ease_in_out, relative,
};

use super::icon::{Icon, icon};
use crate::theme::{FONT_MONO, ThemeExt, dp, radius};

/// A centred empty/error block: an icon tile, a title, a body, an optional one-line technical
/// `detail` and any number of action buttons (usually [`super::Pill`]s).
#[derive(IntoElement)]
pub struct EmptyState {
    icon: Icon,
    title: SharedString,
    body: SharedString,
    detail: Option<SharedString>,
    error: bool,
    actions: Vec<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: Icon, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        Self {
            icon,
            title: title.into(),
            body: body.into(),
            detail: None,
            error: false,
            actions: Vec::new(),
        }
    }

    /// A danger-tinted tile instead of the reed one.
    pub fn error(mut self) -> Self {
        self.error = true;
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.pal();
        let (bg, fg) = if self.error {
            (p.danger.opacity(0.14), gpui::rgb(0xEE8A7E))
        } else {
            (p.surface_1, p.reed)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(dp(4.0))
            .px(dp(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(dp(56.0))
                    .mb(dp(10.0))
                    .rounded(dp(14.0))
                    .bg(bg)
                    .child(icon(self.icon, 26.0, false, fg)),
            )
            .child(
                div()
                    .text_size(dp(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(self.title),
            )
            .child(
                div()
                    .max_w(dp(360.0))
                    .text_size(dp(14.0))
                    .text_center()
                    .text_color(p.text_2)
                    .child(self.body),
            )
            .children(self.detail.map(|d| {
                div()
                    .max_w(dp(360.0))
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(dp(11.0))
                    .text_color(p.text_3)
                    .child(d)
            }))
            .when_some_actions(self.actions)
    }
}

trait ActionsRow: Sized {
    fn when_some_actions(self, actions: Vec<AnyElement>) -> Self;
}

impl ActionsRow for gpui::Div {
    fn when_some_actions(self, actions: Vec<AnyElement>) -> Self {
        if actions.is_empty() {
            return self;
        }
        self.child(
            div()
                .flex()
                .flex_row()
                .gap(dp(8.0))
                .mt(dp(10.0))
                .children(actions),
        )
    }
}

/// A pulsing placeholder block (`width` is a fraction of the parent, or `None` for full).
pub fn skeleton(id: impl Into<ElementId>, width: Option<f32>, height: f32, cx: &App) -> AnyElement {
    let p = cx.pal();
    div()
        .h(dp(height))
        .w(width.map_or_else(|| relative(1.0), relative))
        .rounded(dp(radius::SM))
        .bg(p.surface_2)
        .with_animation(
            id,
            Animation::new(Duration::from_millis(1400))
                .repeat()
                .with_easing(ease_in_out),
            |el, t| el.opacity(0.45 + 0.55 * (1.0 - (2.0 * t - 1.0).abs())),
        )
        .into_any_element()
}

/// A centred spinner-less "loading" line: icon + text.
pub fn loading_state(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let p = cx.pal();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .gap(dp(8.0))
        .text_size(dp(13.0))
        .text_color(p.text_2)
        .child(icon(Icon::CircleNotch, 16.0, false, p.text_2))
        .child(text.into())
}
