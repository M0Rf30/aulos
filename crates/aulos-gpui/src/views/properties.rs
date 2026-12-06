//! The properties sheet (port of `crates/aulos/src/views/properties.rs`): not ported yet, it shows
//! the empty state under the sheet header. Replace `render`.

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, Window, div};

use crate::app::AulosApp;
use crate::widgets::{EmptyState, Icon};

/// UI-only state of the sheet.
#[derive(Default)]
pub struct State {}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// The whole sheet body, header included.
pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(super::chrome::sheet_header(
            aulos_core::fl!("nowbar-properties"),
            None,
            Vec::new(),
            &pal,
            cx,
        ))
        .child(div().flex_1().min_h_0().child(EmptyState::new(
            Icon::Info,
            aulos_core::fl!("props-empty-title"),
            aulos_core::fl!("props-empty-hint"),
        )))
        .into_any_element()
}
