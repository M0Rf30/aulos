//! The converter page (port of `crates/aulos/src/views/converter.rs`): not ported yet, it shows the
//! placeholder. Replace the body of `render`; keep the `State`/`enter`/`render`/`on_key` shape
//! (see the convention in `views/mod.rs` and `PORTING.md`).

use gpui::{AnyElement, Context, Window};

use super::PageKey;
use crate::app::AulosApp;
use crate::route::Route;

/// UI-only state of the page.
#[derive(Default)]
pub struct State {}

/// The route was entered: start whatever loading the page needs.
pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Up / Down / Enter while no text field has focus.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

pub fn render(app: &mut AulosApp, _window: &mut Window, _cx: &mut Context<AulosApp>) -> AnyElement {
    let route = Route::Converter;
    super::placeholder::render(app, &route)
}
