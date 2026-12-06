//! Drag and drop of list rows (queue and playlist reordering).
//!
//! A row is made draggable with [`draggable`]; the list's rows are drop targets through
//! `on_drop::<RowDrag>`. [`DragPreview`] is the floating label under the pointer.

use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::theme::{FONT, ThemeExt, dp, radius};

/// What travels while a row is dragged: where it came from and what to show.
#[derive(Clone, Debug)]
pub struct RowDrag {
    /// Which list the row belongs to (so a queue row dropped on a playlist is not a reorder).
    pub list: &'static str,
    pub from: usize,
    pub label: SharedString,
}

/// The floating chip that follows the pointer during a [`RowDrag`].
pub struct DragPreview {
    label: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = cx.pal();
        div()
            .px(dp(10.0))
            .py(dp(6.0))
            .rounded(dp(radius::MD))
            .bg(pal.surface_3)
            .border_1()
            .border_color(pal.stroke_strong)
            .text_color(pal.text)
            .font_family(FONT)
            .text_size(dp(13.0))
            .child(self.label.clone())
    }
}

/// Makes `row` start a [`RowDrag`] when dragged.
pub fn draggable<E>(row: E, drag: RowDrag) -> AnyElement
where
    E: StatefulInteractiveElement + IntoElement + 'static,
{
    row.on_drag(drag, |drag, _offset, _window, cx: &mut App| {
        let label = drag.label.clone();
        cx.new(|_| DragPreview { label })
    })
    .into_any_element()
}
