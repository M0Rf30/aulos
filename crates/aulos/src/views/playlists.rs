//! The playlists page (port of `crates/aulos/src/views/playlists.rs`): the list of saved and
//! smart playlists on the left, the selected playlist (header, rules editor for smart
//! playlists, tracks) on the right, plus the create / rename / delete dialogs and playlist file
//! import / export.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use web_time::{Duration, Instant};

use aulos_core::library::playlist_io::ExportSource;
use aulos_core::library::smart_playlist::{
    EditorState, MatchMode, OrderField, QualityTier, RuleField, RuleOp, SmartPlaylist,
};
use aulos_core::library::{Playlist, Track};
use aulos_core::session::PlaylistEditing;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListState,
    MouseButton, ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, Window,
    div, list, px,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::{PageKey, home};
use crate::app::AulosApp;
use crate::dialogs::Filter;
use crate::overlay::{CustomDialog, Menu};
use crate::route::Route;
use crate::theme::{dp, radius};
use crate::widgets::gesture;
use crate::widgets::{
    BackRow, Columns, ContextMenuExt, ControlExt, Dropdown, EmptyState, Icon, IconButton,
    InputField, Pill, PillKind, Seg, Segmented, Subtitle, TextField, Toggle, TouchReorder, TrackAt,
    auto_scroll, caps_label, cover, cover_track_row, drop_target, icon, picked, placeholder,
    reorderable, row_click, selection_bar, skeleton, tip,
};

mod actions;
mod detail;
mod dialogs;
mod editor;
mod sidebar;

use actions::*;
use detail::*;
use dialogs::*;
use editor::*;
use sidebar::*;

const ROW_H: f32 = 40.0;
const ITEM_H: f32 = 48.0;
const HEADER_H: f32 = 120.0;
const DRAG_LIST: &str = "playlist";

/// Header duration in the design's spaced style: `3 h 23 m`, `44 m`, `12 s`.
fn duration_long(total_secs: u64) -> String {
    let (h, m) = (total_secs / 3600, (total_secs % 3600) / 60);
    if h > 0 {
        aulos_core::fl!("playlists-duration-hm", hours = h, minutes = m)
    } else if m > 0 {
        aulos_core::fl!("playlists-duration-m", minutes = m)
    } else {
        aulos_core::fl!("playlists-duration-s", seconds = total_secs)
    }
}

/// A playlist of the sidebar: a plain one by id, or a smart one by id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sel {
    Plain(String),
    Smart(i64),
}

/// A text field whose text is mirrored into the editor model: `last` is the text the model was
/// last given, so a difference means the user typed (model <- field), while a model change
/// the field does not know about (a reset) goes the other way.
struct Synced {
    field: InputField,
    last: String,
    _subscription: Subscription,
}

impl Synced {
    fn new(cx: &mut Context<AulosApp>) -> Self {
        let field = InputField::new(cx);
        let subscription = cx.subscribe(&field.state(), |_, _, _: &TextChanged, cx| cx.notify());
        Self {
            field,
            last: String::new(),
            _subscription: subscription,
        }
    }

    /// Reconciles with `model`; returns the text to store in it when the user typed.
    fn pull(&mut self, model: &str, cx: &mut Context<AulosApp>) -> Option<String> {
        let text = self.field.text(cx);
        if text != self.last {
            self.last.clone_from(&text);
            return Some(text);
        }
        if text != model {
            self.field.set_text(model, cx);
            model.clone_into(&mut self.last);
        }
        None
    }
}

struct RuleFields {
    value: Synced,
    value2: Synced,
}

/// The input fields of the open smart-playlist editor.
struct EditorFields {
    id: i64,
    name: Synced,
    limit: Synced,
    rules: Vec<RuleFields>,
}

/// The create dialog's state.
struct CreateForm {
    smart: bool,
    input: Synced,
}

/// UI-only state of the page.
pub struct State {
    /// The playlist whose tracks the page shows.
    pub sel: Option<Sel>,
    /// Phone layout: the selected playlist's page is showing instead of the list.
    detail: bool,
    /// Address of the smart-playlist list last seen: the session replaces the vector on every
    /// reload, so a change means "reloaded".
    smart_sig: usize,
    /// `rule_summary` of every smart playlist (localised, so cached).
    smart_meta: Vec<String>,
    /// Select a new playlist of this name once it shows up: `(smart, name, known, born)`.
    /// Names are not unique, so `known` holds the ones that already had it.
    select_new: Option<(bool, String, Vec<Sel>, Instant)>,
    /// Cover keys of the header mosaic and what they were computed for.
    mosaic: Vec<String>,
    mosaic_sig: u64,
    /// The right column's virtualised rows and the shape they were laid out for.
    list: ListState,
    list_sig: u64,
    /// Touch reordering through the rows' grips.
    reorder: TouchReorder,
    fields: Option<EditorFields>,
    create: Option<CreateForm>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            sel: None,
            detail: false,
            smart_sig: 0,
            smart_meta: Vec::new(),
            select_new: None,
            mosaic: Vec::new(),
            mosaic_sig: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            list_sig: 0,
            reorder: TouchReorder::default(),
            fields: None,
            create: None,
        }
    }
}

/// The route was entered: start whatever loading the page needs.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.playlists.select_new = None;
    app.views.playlists.detail = false;
    let effect = app.session.load_playlists();
    app.run(effect, cx);
    let effect = app.session.playlists.load_smart_playlists();
    app.run(effect, cx);
}

/// Opens playlist `id` (a smart playlist's id is its number) on the page.
pub fn open(app: &mut AulosApp, smart: bool, id: &str, cx: &mut Context<AulosApp>) {
    let sel = if smart {
        match id.parse::<i64>() {
            Ok(id) => Sel::Smart(id),
            Err(_) => return,
        }
    } else {
        Sel::Plain(id.to_owned())
    };
    select_with(app, sel, cx);
}

/// Whether playlist `id` is the one the page shows.
pub fn is_open(app: &AulosApp, smart: bool, id: &str) -> bool {
    match &app.views.playlists.sel {
        Some(Sel::Plain(open)) => !smart && open == id,
        Some(Sel::Smart(open)) => smart && id.parse() == Ok(*open),
        None => false,
    }
}

/// The sidebar's "+": asks for a kind (plain or smart) and a name, and creates the playlist.
pub fn begin_create(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    app.navigate(Route::Playlists, cx);
    let input = Synced::new(cx);
    let field = input.field.clone();
    app.views.playlists.create = Some(CreateForm {
        smart: false,
        input,
    });
    app.open_dialog(
        CustomDialog {
            width: 380.0,
            body: Rc::new(create_dialog),
        },
        window,
        cx,
    );
    // After the dialog opened: opening it focuses the dialog itself.
    field.focus(window, cx);
}

/// Selects `sel`, discarding an open rules editor and (for a smart playlist) resolving its
/// tracks.
fn select_with(app: &mut AulosApp, sel: Sel, cx: &mut Context<AulosApp>) {
    app.session.playlists.cancel_smart_editor();
    if let Sel::Smart(id) = &sel
        && let Some(idx) = app
            .session
            .playlists
            .smart_playlists
            .iter()
            .position(|p| p.id == *id)
    {
        let effect = app.session.playlists.select_smart_playlist(idx);
        app.run(effect, cx);
    }
    app.views.playlists.sel = Some(sel);
    app.views.selection.clear();
    cx.notify();
}

/// The playlist the right pane shows.
enum Cur<'a> {
    Plain(&'a Playlist),
    Smart(&'a SmartPlaylist),
}

impl Cur<'_> {
    fn name(&self) -> &str {
        match self {
            Cur::Plain(p) => &p.name,
            Cur::Smart(p) => &p.name,
        }
    }
}

/// The smart (or plain) playlists called `name`.
fn named(app: &AulosApp, smart: bool, name: &str) -> Vec<Sel> {
    let lists = &app.session.playlists;
    if smart {
        let named = lists.smart_playlists.iter().filter(|p| p.name == name);
        named.map(|p| Sel::Smart(p.id)).collect()
    } else {
        let named = lists.playlists.iter().filter(|p| p.name == name);
        named.map(|p| Sel::Plain(p.id.clone())).collect()
    }
}

fn resolve<'a>(app: &'a AulosApp, sel: &Sel) -> Option<Cur<'a>> {
    match sel {
        Sel::Plain(id) => app
            .session
            .playlists
            .playlists
            .iter()
            .find(|p| p.id == *id)
            .map(Cur::Plain),
        Sel::Smart(id) => app
            .session
            .playlists
            .smart_playlists
            .iter()
            .find(|p| p.id == *id)
            .map(Cur::Smart),
    }
}

fn tracks_of<'a>(app: &'a AulosApp, cur: &Cur<'a>) -> &'a [Track] {
    match cur {
        Cur::Plain(p) => &p.tracks,
        Cur::Smart(_) => &app.session.playlists.smart_playlist_tracks,
    }
}

/// The selected playlist's tracks, when it exists.
fn shown_tracks(app: &AulosApp) -> Option<&[Track]> {
    let sel = app.views.playlists.sel.as_ref()?;
    let cur = resolve(app, sel)?;
    Some(tracks_of(app, &cur))
}

fn songs(n: usize) -> String {
    aulos_core::fl!(
        "playlists-song-count",
        count = i64::try_from(n).unwrap_or(i64::MAX)
    )
}

fn plain_secs(p: &Playlist) -> u64 {
    if p.total_duration.is_zero() {
        p.tracks.iter().map(|t| t.duration.as_secs()).sum()
    } else {
        p.total_duration.as_secs()
    }
}

/// Whether every whitespace-separated word of `query` occurs in `name`, ignoring case (the
/// plain playlists are filtered by the library with the same rule; smart playlists are not
/// part of its filtered set).
fn name_matches(name: &str, query: &str) -> bool {
    let name = name.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| name.contains(word))
}

fn editor_is_new(app: &AulosApp) -> bool {
    app.session
        .playlists
        .smart_playlist_editor
        .as_ref()
        .is_some_and(|e| e.playlist.id == 0)
}

// ---------------------------------------------------------------------------
// Frame
// ---------------------------------------------------------------------------

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    sync(app, cx);
    refresh_mosaic(app);
    sync_editor(app, cx);
    // The editor's "N songs match": nothing to run unless the rules changed.
    let effect = app.session.playlists.request_match_count();
    if !effect.is_none() {
        app.run(effect, cx);
    }

    let pal = app.pal;
    let pad = app.page_pad();
    let new_editor = editor_is_new(app);
    let editing = app.session.playlists.smart_playlist_editor.is_some();
    let content = if app.compact() {
        // One pane at a time: the list, or the selected playlist under a back row (a new or
        // edited playlist always shows its page).
        let selected = app
            .views
            .playlists
            .sel
            .as_ref()
            .is_some_and(|s| resolve(app, s).is_some());
        if new_editor || editing || (app.views.playlists.detail && selected) {
            div()
                .flex()
                .flex_col()
                .size_full()
                .pl(dp(pad - 8.0))
                .pt(dp(4.0))
                .child(
                    BackRow::new("playlists-back", aulos_core::fl!("playlists")).on_click(
                        cx.listener(|app, _, _, cx| {
                            step_back(app);
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .pl(dp(8.0))
                        .child(right_column(app, window, cx)),
                )
                .into_any_element()
        } else {
            div()
                .size_full()
                .px(dp(pad))
                .pt(dp(4.0))
                .pb(dp(24.0))
                .child(left_column(app, false, cx))
                .into_any_element()
        }
    } else {
        let left_w = if app.narrow() { 220.0 } else { 260.0 };
        div()
            .flex()
            .flex_row()
            .size_full()
            .pl(dp(pad))
            .pt(dp(4.0))
            .child(
                div()
                    .flex_none()
                    .w(dp(left_w))
                    .h_full()
                    .pb(dp(24.0))
                    .child(left_column(app, new_editor, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .ml(dp(24.0))
                    .child(right_column(app, window, cx)),
            )
            .into_any_element()
    };
    div()
        .size_full()
        .bg(pal.bg)
        .child(content)
        .into_any_element()
}

/// Reacts to what changed under the page: reloaded smart playlists, a freshly created
/// playlist, a vanished or missing selection.
fn sync(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let ptr = app.session.playlists.smart_playlists.as_ptr() as usize;
    if ptr != app.views.playlists.smart_sig {
        app.views.playlists.smart_sig = ptr;
        app.views.playlists.smart_meta = app
            .session
            .playlists
            .smart_playlists
            .iter()
            .map(SmartPlaylist::rule_summary)
            .collect();
        if let Some(Sel::Smart(id)) = &app.views.playlists.sel
            && let Some(idx) = app
                .session
                .playlists
                .smart_playlists
                .iter()
                .position(|p| p.id == *id)
        {
            let effect = app.session.playlists.select_smart_playlist(idx);
            app.run(effect, cx);
        }
    }

    if let Some((smart, name, known, born)) = &app.views.playlists.select_new {
        let found = named(app, *smart, name)
            .into_iter()
            .find(|sel| !known.contains(sel));
        let expired = born.elapsed() > Duration::from_secs(10);
        if let Some(sel) = found {
            app.views.playlists.select_new = None;
            select_with(app, sel, cx);
        } else if expired {
            app.views.playlists.select_new = None;
        }
    }

    // Nothing (valid) selected and no editor open: show the first playlist.
    let valid = app
        .views
        .playlists
        .sel
        .as_ref()
        .is_some_and(|s| resolve(app, s).is_some());
    if !valid && app.session.playlists.smart_playlist_editor.is_none() {
        let playlists = &app.session.playlists;
        let first = playlists
            .playlists
            .first()
            .map(|p| Sel::Plain(p.id.clone()))
            .or_else(|| playlists.smart_playlists.first().map(|p| Sel::Smart(p.id)));
        match first {
            Some(sel) => select_with(app, sel, cx),
            None => app.views.playlists.sel = None,
        }
    }
}

/// Recomputes the header mosaic's cover keys when the shown tracks changed.
fn refresh_mosaic(app: &mut AulosApp) {
    let Some(sel) = app.views.playlists.sel.clone() else {
        app.views.playlists.mosaic.clear();
        app.views.playlists.mosaic_sig = 0;
        return;
    };
    let Some(cur) = resolve(app, &sel) else {
        app.views.playlists.mosaic.clear();
        app.views.playlists.mosaic_sig = 0;
        return;
    };
    let tracks = tracks_of(app, &cur);
    let mut h = DefaultHasher::new();
    sel.hash(&mut h);
    tracks.len().hash(&mut h);
    (tracks.as_ptr() as usize).hash(&mut h);
    let sig = h.finish();
    if sig == app.views.playlists.mosaic_sig {
        return;
    }
    let mut keys: Vec<String> = Vec::with_capacity(4);
    for t in tracks {
        let key = t.cover_key();
        if !keys.contains(&key) {
            keys.push(key);
            if keys.len() == 4 {
                break;
            }
        }
    }
    let st = &mut app.views.playlists;
    st.mosaic_sig = sig;
    st.mosaic = keys;
}

/// Keeps the editor's input fields in step with the editor: typed text goes into the model,
/// a model change (a reset field, a changed rule kind) into the fields.
fn sync_editor(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(ed) = app.session.playlists.smart_playlist_editor.as_mut() else {
        app.views.playlists.fields = None;
        return;
    };
    let st = &mut app.views.playlists;
    if st.fields.as_ref().is_some_and(|f| f.id != ed.playlist.id) {
        st.fields = None;
    }
    let fields = st.fields.get_or_insert_with(|| EditorFields {
        id: ed.playlist.id,
        name: Synced::new(cx),
        limit: Synced::new(cx),
        rules: Vec::new(),
    });
    let n = ed.playlist.rules.len();
    while fields.rules.len() < n {
        fields.rules.push(RuleFields {
            value: Synced::new(cx),
            value2: Synced::new(cx),
        });
    }
    fields.rules.truncate(n);
    if let Some(text) = fields.name.pull(&ed.playlist.name, cx) {
        ed.set_name(text);
    }
    if let Some(text) = fields.limit.pull(&ed.limit_input, cx) {
        ed.set_limit_input(text);
    }
    for i in 0..n {
        let (value, value2) = {
            let r = &ed.playlist.rules[i];
            (r.value.clone(), r.value2.clone())
        };
        if let Some(text) = fields.rules[i].value.pull(&value, cx) {
            ed.set_rule_value(i, text);
        }
        if let Some(text) = fields.rules[i].value2.pull(&value2, cx) {
            ed.set_rule_value2(i, text);
        }
    }
}

// ---------------------------------------------------------------------------
// Right: the selected playlist
// ---------------------------------------------------------------------------

/// What the right column's list holds below the header (and the editor, when it is open).
enum Body {
    Rows(usize),
    /// Placeholder rows while a smart playlist's tracks load.
    Skeleton(usize),
    /// "No songs".
    Empty,
}

impl Body {
    fn items(&self) -> usize {
        match self {
            Body::Rows(n) | Body::Skeleton(n) => *n,
            Body::Empty => 1,
        }
    }
}

/// The shape of the right column's list.
struct Shape {
    editor: bool,
    body: Body,
}

impl Shape {
    fn items(&self) -> usize {
        1 + usize::from(self.editor) + self.body.items()
    }
}

fn shape(app: &AulosApp) -> Option<Shape> {
    let sel = app.views.playlists.sel.as_ref()?;
    let cur = resolve(app, sel)?;
    let tracks = tracks_of(app, &cur);
    let editor = matches!(&cur, Cur::Smart(p) if app
        .session
        .playlists
        .smart_playlist_editor
        .as_ref()
        .is_some_and(|e| e.playlist.id == p.id));
    let body = match &cur {
        Cur::Smart(p) if tracks.is_empty() && p.track_count > 0 => {
            Body::Skeleton(p.track_count.min(8))
        }
        _ if tracks.is_empty() => Body::Empty,
        _ => Body::Rows(tracks.len()),
    };
    Some(Shape { editor, body })
}

/// Hash of everything that changes the height of the rows above the tracks (the editor).
fn editor_signature(app: &AulosApp) -> u64 {
    let mut h = DefaultHasher::new();
    if let Some(ed) = &app.session.playlists.smart_playlist_editor {
        ed.playlist.rules.len().hash(&mut h);
        for r in &ed.playlist.rules {
            (r.field.is_choice(), r.op == RuleOp::Between).hash(&mut h);
        }
        ed.errors.len().hash(&mut h);
        ed.match_count.is_some().hash(&mut h);
    }
    h.finish()
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

/// Up / Down move the track selection, Enter plays from it (no text field has focus).
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let Some(sel) = app.views.playlists.sel.clone() else {
        return;
    };
    let Some(tracks) = shown_tracks(app).filter(|t| !t.is_empty()) else {
        return;
    };
    let n = tracks.len();
    let at = app.views.selection.cursor_in(tracks, |t, k| t.has_key(k));
    match key {
        PageKey::Up | PageKey::Down => {
            let next = match (key, at) {
                (PageKey::Down, None) => 0,
                (PageKey::Down, Some(i)) => (i + 1).min(n - 1),
                (_, None) => n - 1,
                (_, Some(i)) => i.saturating_sub(1),
            };
            let track = Arc::new(tracks[next].clone());
            app.views.selection.move_to(next, track);
            let editor = usize::from(matches!(
                (&sel, &app.session.playlists.smart_playlist_editor),
                (Sel::Smart(id), Some(e)) if e.playlist.id == *id
            ));
            app.views
                .playlists
                .list
                .scroll_to_reveal_item(1 + editor + next);
            cx.notify();
        }
        PageKey::Confirm => {
            if let Some(i) = at {
                play(app, &sel, false, Some(i), cx);
            }
        }
    }
}

/// The shown playlist's tracks as list rows (`Ctrl+A`).
pub(super) fn shown_rows(app: &AulosApp) -> Vec<Arc<Track>> {
    shown_tracks(app)
        .unwrap_or_default()
        .iter()
        .cloned()
        .map(Arc::new)
        .collect()
}

/// Whether the phone layout shows a playlist's page (or the rules editor) over the list.
pub(super) fn can_step_back(app: &AulosApp) -> bool {
    let st = &app.views.playlists;
    app.compact()
        && (app.session.playlists.smart_playlist_editor.is_some()
            || (st.detail && st.sel.as_ref().is_some_and(|s| resolve(app, s).is_some())))
}

/// Leaves what [`can_step_back`] found: the rules editor first, then the playlist's page.
pub(super) fn step_back(app: &mut AulosApp) -> bool {
    if !can_step_back(app) {
        return false;
    }
    if app.session.playlists.smart_playlist_editor.is_some() {
        app.session.playlists.cancel_smart_editor();
    } else {
        app.views.playlists.detail = false;
        app.views.selection.clear();
    }
    true
}
