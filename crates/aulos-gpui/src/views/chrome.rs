//! The window layout: sidebar, toolbar, page, now bar, and the side sheet frame.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled,
    Window, div,
};

use crate::app::AulosApp;
use crate::overlay::Sheet;
use crate::theme::{Palette, dp, radius};
use crate::widgets::{Icon, IconButton};

/// Lays out the window below the overlays.
pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let toolbar = super::toolbar::render(app, window, cx);
    let page = super::render_page(app, window, cx);
    let sidebar = (!app.compact()).then(|| super::sidebar::render(app, cx));
    let content = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(pal.bg)
        .child(toolbar)
        .child(div().flex().flex_col().flex_1().min_h_0().child(page));
    let main = div()
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0()
        .children(sidebar)
        .child(content);
    let sheet = sheet(app, window, cx);
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .child(main)
        .child(super::now_bar::render(app, cx))
        .children(sheet)
        .into_any_element()
}

/// The open side sheet: an absolute panel at the right edge between the toolbar and the now bar.
/// The body comes from `queue::render` / `properties::render`.
fn sheet(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let kind = app.sheet?;
    let (width, top, bottom) = super::sheet_extent(app, kind);
    let body = match kind {
        Sheet::Queue => super::queue::render(app, window, cx),
        Sheet::Properties => super::properties::render(app, window, cx),
    };
    Some(
        div()
            .id("sheet")
            .absolute()
            .right(dp(8.0))
            .top(dp(top))
            .bottom(dp(bottom))
            .w(dp(width))
            .flex()
            .flex_col()
            .occlude()
            .overflow_hidden()
            .bg(pal.surface_1)
            .border_1()
            .border_color(pal.track)
            .rounded(dp(radius::LG))
            .shadow_lg()
            .child(body)
            .into_any_element(),
    )
}

/// The header of a side sheet: `title`, an optional dim `meta` line next to it, `actions`, and a
/// close button.
pub fn sheet_header(
    title: String,
    meta: Option<String>,
    actions: Vec<AnyElement>,
    pal: &Palette,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(4.0))
        .h(dp(52.0))
        .pl(dp(16.0))
        .pr(dp(10.0))
        .child(
            div()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .children(meta),
        )
        .children(actions)
        .child(
            IconButton::new("sheet-close", Icon::X, pal.text_2, pal.hover)
                .size(28.0, 14.0)
                .on_click(cx.listener(|app, _, _, cx| app.close_sheet(cx))),
        )
        .into_any_element()
}
