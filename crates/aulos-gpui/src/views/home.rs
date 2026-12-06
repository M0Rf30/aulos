//! The home page (port of `crates/aulos/src/views/home.rs`): not ported yet, it shows the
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
    let route = Route::Home;
    super::placeholder::render(app, &route)
}

/// Plays `tracks` in random order: shuffle is switched on (as the egui "Shuffle" buttons do) and
/// playback starts at a random track.
pub fn play_shuffled(
    app: &mut AulosApp,
    tracks: Vec<aulos_core::library::Track>,
    cx: &mut Context<AulosApp>,
) {
    if tracks.is_empty() {
        return;
    }
    if !app.session.config.config.shuffle {
        app.toggle_shuffle(cx);
    }
    let start = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize)
        % tracks.len();
    let update = app.session.play_tracks(tracks, start);
    app.run(update, cx);
}
