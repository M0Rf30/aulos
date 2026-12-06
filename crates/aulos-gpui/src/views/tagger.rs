//! The tagger page (port of `crates/aulos/src/views/tagger.rs`): not ported yet, it shows the
//! placeholder. Replace the body of `render`; keep the `State`/`enter`/`render`/`on_key` shape
//! (see the convention in `views/mod.rs` and `PORTING.md`).

use gpui::{AnyElement, Context, Window};

use super::PageKey;
use crate::app::AulosApp;
use crate::route::Route;

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    /// Files another page asked the tagger to open, with what to do once loaded.
    pub pending: Option<(
        Vec<aulos_core::library::Track>,
        aulos_core::tagger::TagAction,
    )>,
}

/// The route was entered: start whatever loading the page needs.
pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Up / Down / Enter while no text field has focus.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

pub fn render(app: &mut AulosApp, _window: &mut Window, _cx: &mut Context<AulosApp>) -> AnyElement {
    let route = Route::Tagger;
    super::placeholder::render(app, &route)
}

/// The "Edit tags…" family of menu items: opens the Tagger on `tracks` with `action`.
pub fn open_tracks(
    app: &mut AulosApp,
    tracks: &[aulos_core::library::Track],
    action: aulos_core::tagger::TagAction,
    cx: &mut Context<AulosApp>,
) {
    app.views.tagger.pending = Some((tracks.to_vec(), action));
    app.navigate(Route::Tagger, cx);
}

/// Per-frame work driven by session events (extension point; nothing on the stub).
pub fn pump(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}
