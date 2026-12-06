//! The queue sheet (port of `crates/aulos/src/views/queue.rs`): not ported yet, it shows the
//! empty state under the sheet header. Replace `render`; `chrome::sheet_header` draws the header.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use super::PageKey;
use crate::app::AulosApp;
use crate::widgets::{EmptyState, Icon};

/// UI-only state of the sheet.
#[derive(Default)]
pub struct State {}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

/// The whole sheet body, header included.
pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(super::chrome::sheet_header(
            aulos_core::fl!("queue-title"),
            Some(aulos_core::fl!("queue-empty-meta")),
            Vec::new(),
            &pal,
            cx,
        ))
        .child(div().flex_1().min_h_0().child(EmptyState::new(
            Icon::Queue,
            aulos_core::fl!("queue-empty-title"),
            aulos_core::fl!("queue-empty-hint"),
        )))
        .into_any_element()
}
