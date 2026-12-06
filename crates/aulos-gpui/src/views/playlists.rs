//! The playlists page (port of `crates/aulos/src/views/playlists.rs`): not ported yet, it shows the
//! placeholder. Replace the body of `render`; keep the `State`/`enter`/`render`/`on_key` shape
//! (see the convention in `views/mod.rs` and `PORTING.md`).

use gpui::{AnyElement, Context, Window};

use super::PageKey;
use crate::app::AulosApp;
use crate::route::Route;

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    /// The playlist whose tracks the page shows.
    pub sel: Option<Sel>,
}

/// A playlist of the sidebar: a plain one by id, or a smart one by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    Plain(String),
    Smart(i64),
}

/// The route was entered: start whatever loading the page needs.
pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// Up / Down / Enter while no text field has focus.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

pub fn render(app: &mut AulosApp, _window: &mut Window, _cx: &mut Context<AulosApp>) -> AnyElement {
    let route = Route::Playlists;
    super::placeholder::render(app, &route)
}

/// Opens playlist `id` (a smart playlist's id is its number) on the page.
pub fn open(app: &mut AulosApp, smart: bool, id: &str, cx: &mut Context<AulosApp>) {
    app.views.playlists.sel = if smart {
        id.parse().ok().map(Sel::Smart)
    } else {
        Some(Sel::Plain(id.to_owned()))
    };
    cx.notify();
}

/// Whether playlist `id` is the one the page shows.
pub fn is_open(app: &AulosApp, smart: bool, id: &str) -> bool {
    match &app.views.playlists.sel {
        Some(Sel::Plain(open)) => !smart && open == id,
        Some(Sel::Smart(open)) => smart && id.parse() == Ok(*open),
        None => false,
    }
}

/// The sidebar's "+": asks for a name and creates the playlist.
pub fn begin_create(app: &mut AulosApp, window: &mut gpui::Window, cx: &mut Context<AulosApp>) {
    app.navigate(Route::Playlists, cx);
    app.prompt(
        aulos_core::fl!("playlists-new"),
        aulos_core::fl!("playlists-editor-name"),
        aulos_core::fl!("playlists-name-placeholder"),
        aulos_core::fl!("playlists-create"),
        |app, name, _, cx| {
            let effect = app.session.create_playlist(name);
            app.run(effect, cx);
        },
        window,
        cx,
    );
}
