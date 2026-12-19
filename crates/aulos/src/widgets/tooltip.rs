//! Hover tooltips: `element.tooltip(tip("Back"))`.

use gpui::{
    AnyView, App, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window,
    context::AppContextEntity as _, div,
};

use crate::theme::{ThemeExt, dp, font, radius};

struct Tip {
    text: SharedString,
}

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = cx.pal();
        div()
            .px(dp(8.0))
            .py(dp(4.0))
            .rounded(dp(radius::SM))
            .bg(pal.surface_3)
            .border_1()
            .border_color(pal.stroke_strong)
            .text_color(pal.text)
            .font_family(font())
            .text_size(dp(12.0))
            .child(self.text.clone())
    }
}

/// A tooltip builder for `.tooltip(...)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| {
        let text = text.clone();
        cx.new(|_| Tip { text }).into()
    }
}
