//! The settings page (port of `crates/aulos/src/views/settings.rs`): not ported yet, it shows the
//! placeholder. Replace the body of `render`; keep the `State`/`enter`/`render`/`on_key` shape
//! (see the convention in `views/mod.rs` and `PORTING.md`).

use gpui::{AnyElement, Context, Window};

use super::PageKey;
use crate::app::AulosApp;
use crate::route::Route;

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    /// The open section (the settings tabs), by index.
    pub section: usize,
    /// The Subsonic server being edited, by source index.
    pub subsonic_edit: Option<usize>,
}

/// The route was entered: start whatever loading the page needs.
pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Up / Down / Enter while no text field has focus.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

pub fn render(app: &mut AulosApp, _window: &mut Window, _cx: &mut Context<AulosApp>) -> AnyElement {
    let route = Route::Settings;
    super::placeholder::render(app, &route)
}

/// Shows section `n` of the page (the egui `open_section`).
pub fn open_section(app: &mut AulosApp, n: usize, cx: &mut Context<AulosApp>) {
    app.views.settings.section = n;
    app.navigate(Route::Settings, cx);
}

/// Opens the editor of Subsonic source `index`.
pub fn open_subsonic_editor(app: &mut AulosApp, index: usize, cx: &mut Context<AulosApp>) {
    app.views.settings.subsonic_edit = Some(index);
    open_section(app, 1, cx);
}

/// Per-frame work driven by session events (extension point; nothing on the stub).
pub fn pump(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Folders only wait for a permission grant on Android/macOS sandboxes: a desktop no-op.
pub fn allow_pending_folders(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// See [`allow_pending_folders`]: nothing to warn about on desktop.
pub fn notify_folders_needing_access(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}
