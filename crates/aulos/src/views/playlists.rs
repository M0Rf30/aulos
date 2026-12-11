//! The playlists page (port of `crates/aulos/src/views/playlists.rs`): the list of saved and
//! smart playlists on the left, the selected playlist (header, rules editor for smart
//! playlists, tracks) on the right, plus the create / rename / delete dialogs and playlist file
//! import / export.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use web_time::{Duration, Instant};

use aulos_core::format::format_duration;
use aulos_core::library::playlist_io::ExportSource;
use aulos_core::library::smart_playlist::{
    EditorState, MatchMode, OrderField, QualityTier, RuleField, RuleOp, SmartPlaylist,
};
use aulos_core::library::{Playlist, Track};
use aulos_core::session::PlaylistEditing;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, DragMoveEvent, FontWeight, HighlightStyle, InteractiveElement,
    IntoElement, ListAlignment, ListState, MouseButton, ParentElement, StatefulInteractiveElement,
    Styled, StyledText, Subscription, Window, div, list, px,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::{PageKey, home, menus};
use crate::app::AulosApp;
use crate::dialogs::Filter;
use crate::overlay::{CustomDialog, Menu};
use crate::route::Route;
use crate::theme::{Quality, dp, font_mono, radius};
use crate::widgets::gesture;
use crate::widgets::{
    BackRow, ContextMenuExt, Dropdown, EmptyState, Icon, IconButton, InputField, Pill, PillKind,
    RowDrag, Seg, Segmented, TextField, Toggle, TouchReorder, caps_label, cover, draggable, icon,
    placeholder, quality_badge, skeleton, tip,
};

const ROW_H: f32 = 40.0;
const ITEM_H: f32 = 48.0;
const HEADER_H: f32 = 120.0;
const DRAG_LIST: &str = "playlist";
/// Width of one rating star in a track row.
const STAR_STEP: f32 = 13.0;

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
    /// The selected row of the track list.
    row_sel: Option<usize>,
    /// Address of the smart-playlist list last seen: the session replaces the vector on every
    /// reload, so a change means "reloaded".
    smart_sig: usize,
    /// `rule_summary` of every smart playlist (localised, so cached).
    smart_meta: Vec<String>,
    /// Select the playlist of this name once it shows up: `(smart, name, born)`.
    select_new: Option<(bool, String, Instant)>,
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
            row_sel: None,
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
    input.field.focus(window, cx);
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
    let st = &mut app.views.playlists;
    st.sel = Some(sel);
    st.row_sel = None;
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
                            app.views.playlists.detail = false;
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

    if let Some((smart, name, born)) = &app.views.playlists.select_new {
        let playlists = &app.session.playlists;
        let found = if *smart {
            playlists
                .smart_playlists
                .iter()
                .find(|p| p.name == *name)
                .map(|p| Sel::Smart(p.id))
        } else {
            playlists
                .playlists
                .iter()
                .find(|p| p.name == *name)
                .map(|p| Sel::Plain(p.id.clone()))
        };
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
// Left: the list
// ---------------------------------------------------------------------------

fn square_button(
    app: &AulosApp,
    id: &'static str,
    glyph: Icon,
    text: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let pal = app.pal;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(30.0))
        .rounded(dp(8.0))
        .bg(pal.surface_hi)
        .cursor_pointer()
        .hover(move |s| s.bg(pal.stroke_strong))
        .tooltip(tip(text))
        .on_click(on_click)
        .child(icon(glyph, 15.0, false, pal.text))
}

fn left_column(app: &mut AulosApp, new_editor: bool, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0))
        .mb(dp(8.0))
        .child(
            // On a phone the toolbar carries the title.
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .children((!app.compact()).then(|| aulos_core::fl!("playlists"))),
        )
        .child(square_button(
            app,
            "playlists-import",
            Icon::DownloadSimple,
            aulos_core::fl!("playlists-import-tooltip"),
            cx.listener(|app, _, _, cx| import(app, cx)),
        ))
        .child(square_button(
            app,
            "playlists-new",
            Icon::Plus,
            aulos_core::fl!("playlists-new"),
            cx.listener(|app, _, window, cx| begin_create(app, window, cx)),
        ));

    let query = app.session.library.search_query().trim().to_owned();
    let selected = if new_editor {
        None
    } else {
        app.views.playlists.sel.clone()
    };
    let mut column = div()
        .id("playlists-left")
        .flex()
        .flex_col()
        .gap(dp(4.0))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();

    let plain: Vec<(usize, String, String, String)> = {
        let playlists = &app.session.playlists;
        let visible = app.session.library.visible_playlists(&playlists.playlists);
        visible
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let n = p.tracks.len().max(p.track_count as usize);
                let secs = plain_secs(p);
                let meta = if secs > 0 {
                    aulos_core::fl!(
                        "playlists-meta-duration",
                        songs = songs(n),
                        duration = duration_long(secs)
                    )
                } else {
                    songs(n)
                };
                (i, p.id.clone(), p.name.clone(), meta)
            })
            .collect()
    };
    let smart: Vec<(usize, i64, String, String)> = {
        let st = &app.views.playlists;
        app.session
            .playlists
            .smart_playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| name_matches(&p.name, &query))
            .map(|(i, p)| {
                let rules = st.smart_meta.get(i).map_or("", |s| s.trim());
                let meta = if rules.is_empty() {
                    songs(p.track_count)
                } else {
                    aulos_core::fl!(
                        "playlists-meta-rules",
                        rules = rules,
                        songs = songs(p.track_count)
                    )
                };
                (i, p.id, p.name.clone(), meta)
            })
            .collect()
    };
    let no_match = !query.is_empty() && plain.is_empty() && smart.is_empty();
    let column_is_empty = plain.is_empty() && smart.is_empty();

    if !plain.is_empty() {
        column = column.child(section_label(
            aulos_core::fl!("playlists").to_uppercase(),
            app,
        ));
        for (i, id, name, meta) in plain {
            let sel = Sel::Plain(id);
            let on = selected.as_ref() == Some(&sel);
            column = column.child(list_item(
                app,
                ("playlist-item", i),
                name,
                meta,
                Icon::Playlist,
                false,
                on,
                sel,
                true,
                cx,
            ));
        }
    }
    if !smart.is_empty() {
        column = column.child(section_label(
            aulos_core::fl!("playlists-section-smart").to_uppercase(),
            app,
        ));
        for (i, id, name, meta) in smart {
            let sel = Sel::Smart(id);
            let on = selected.as_ref() == Some(&sel);
            column = column.child(list_item(
                app,
                ("smart-item", i),
                name,
                meta,
                Icon::Sparkle,
                true,
                on,
                sel,
                false,
                cx,
            ));
        }
    }
    if app.compact() && !no_match && column_is_empty && query.is_empty() {
        // Desktop shows this in the right pane; a phone has only the list.
        column = column.child(
            div().h(dp(360.0)).child(
                EmptyState::new(
                    Icon::Playlist,
                    aulos_core::fl!("playlists-empty-title"),
                    aulos_core::fl!("playlists-empty-body"),
                )
                .action(
                    Pill::new(
                        "playlists-empty-new",
                        aulos_core::fl!("playlists-new"),
                        PillKind::Primary,
                    )
                    .icon(Icon::Plus)
                    .height(40.0)
                    .on_click(cx.listener(|app, _, window, cx| begin_create(app, window, cx))),
                ),
            ),
        );
    }
    if no_match {
        column = column.child(
            div().h(dp(300.0)).child(
                EmptyState::new(
                    Icon::MagnifyingGlass,
                    aulos_core::fl!("songs-no-search-matches-title"),
                    aulos_core::fl!("songs-no-search-matches-body", query = query.as_str()),
                )
                .action(
                    Pill::new(
                        "playlists-clear-search",
                        aulos_core::fl!("albums-no-match-search-clear"),
                        PillKind::Secondary,
                    )
                    .height(30.0)
                    .on_click(cx.listener(|app, _, window, cx| app.clear_search(window, cx))),
                ),
            ),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .child(column)
        .into_any_element()
}

fn section_label(text: String, app: &AulosApp) -> AnyElement {
    div()
        .px(dp(8.0))
        .pt(dp(8.0))
        .pb(dp(2.0))
        .child(caps_label(text, app.pal.text_3))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn list_item(
    app: &AulosApp,
    id: (&'static str, usize),
    title: String,
    meta: String,
    glyph: Icon,
    filled: bool,
    selected: bool,
    sel: Sel,
    renamable: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let click_sel = sel.clone();
    let mut row = div()
        .id(id)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(10.0))
        .h(dp(if app.compact() { 64.0 } else { ITEM_H }))
        .px(dp(8.0))
        .rounded(dp(8.0))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            select_with(app, click_sel.clone(), cx);
            app.views.playlists.detail = true;
        }))
        .on_context_menu(cx.entity(), move |_, _| item_menu(&sel, renamable));
    row = if selected {
        row.bg(pal.surface_sel)
    } else {
        row.hover(move |s| s.bg(pal.hover))
    };
    row.child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(36.0))
            .rounded(dp(5.0))
            .bg(placeholder(&title))
            .child(icon(glyph, 16.0, filled, gpui::rgba(0xFFFF_FFEB))),
    )
    .child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(dp(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(title),
            )
            .child(
                div()
                    .truncate()
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .child(meta),
            ),
    )
    .into_any_element()
}

/// The right-click menu of a list row.
fn item_menu(sel: &Sel, renamable: bool) -> Menu {
    let (a, b, c, d) = (sel.clone(), sel.clone(), sel.clone(), sel.clone());
    let mut menu = Menu::new()
        .action(Icon::Play, aulos_core::fl!("play"), move |app, _, cx| {
            play(app, &a, false, None, cx);
        })
        .action(
            Icon::Shuffle,
            aulos_core::fl!("shuffle"),
            move |app, _, cx| play(app, &b, true, None, cx),
        );
    if renamable {
        let r = sel.clone();
        menu = menu.action(
            Icon::PencilSimple,
            aulos_core::fl!("playlists-menu-rename"),
            move |app, window, cx| open_rename(app, &r, window, cx),
        );
    }
    menu.action(
        Icon::UploadSimple,
        aulos_core::fl!("playlists-menu-export"),
        move |app, _, cx| export(app, &c, cx),
    )
    .item(
        crate::overlay::MenuItem::new(Some(Icon::Trash), aulos_core::fl!("playlists-menu-delete"))
            .danger()
            .on_select(move |app, window, cx| open_delete(app, &d, window, cx)),
    )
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

fn right_column(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let new_editor = editor_is_new(app);

    if new_editor {
        let card = editor_card(app, cx);
        return div()
            .id("playlists-new-editor")
            .size_full()
            .overflow_y_scroll()
            .pr(dp(pad))
            .pb(dp(24.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(6.0))
                    .mb(dp(10.0))
                    .child(icon(Icon::Sparkle, 12.0, true, pal.text_3))
                    .child(
                        div()
                            .text_size(dp(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_3)
                            .child(aulos_core::fl!("new-smart-playlist").to_uppercase()),
                    ),
            )
            .child(card)
            .into_any_element();
    }

    let Some(shape) = shape(app) else {
        let none = app.session.playlists.playlists.is_empty()
            && app.session.playlists.smart_playlists.is_empty();
        let (title, body) = if none {
            (
                aulos_core::fl!("playlists-empty-title"),
                aulos_core::fl!("playlists-empty-body"),
            )
        } else {
            (
                aulos_core::fl!("playlists-pick-title"),
                aulos_core::fl!("playlists-pick-body"),
            )
        };
        let mut state = EmptyState::new(Icon::Playlist, title, body);
        if none {
            state = state.action(
                Pill::new(
                    "playlists-empty-new",
                    aulos_core::fl!("playlists-new"),
                    PillKind::Primary,
                )
                .icon(Icon::Plus)
                .height(32.0)
                .on_click(cx.listener(|app, _, window, cx| begin_create(app, window, cx))),
            );
        }
        return state.into_any_element();
    };

    // The list is virtualised; a change of its shape (rows added or removed, the editor opened
    // or resized) re-measures it, keeping the scroll position.
    let count = shape.items();
    let mut h = DefaultHasher::new();
    (
        app.views.playlists.sel.clone(),
        count,
        shape.editor,
        std::mem::discriminant(&shape.body),
    )
        .hash(&mut h);
    editor_signature(app).hash(&mut h);
    let sig = h.finish();
    let st = &mut app.views.playlists;
    if st.list_sig != sig || st.list.item_count() != count {
        st.list_sig = sig;
        st.list.splice(0..st.list.item_count(), count);
    }
    let shape = Rc::new(shape);
    let rows = {
        let shape = shape.clone();
        list(
            st.list.clone(),
            cx.processor(move |app, ix: usize, _window, cx| right_item(app, &shape, ix, cx)),
        )
        .size_full()
    };
    let scroller = st.list.clone();
    let reorder = st.reorder.clone();
    reorder.begin_frame();
    reorder.tick(window, |distance| scroller.scroll_by(distance));
    let scroller = st.list.clone();
    div()
        .id("playlists-right")
        .relative()
        .size_full()
        .child(reorder.viewport_probe())
        .pr(dp(pad))
        .pb(dp(24.0))
        .on_drag_move::<RowDrag>(cx.listener(
            move |_app, event: &DragMoveEvent<RowDrag>, window, cx| {
                if event.drag(cx).list != DRAG_LIST {
                    return;
                }
                // Edge auto-scroll while a row is dragged.
                let edge = dp(36.0).to_pixels(window.rem_size());
                let step = dp(12.0).to_pixels(window.rem_size());
                let y = event.event.position.y;
                if y < event.bounds.top() + edge {
                    scroller.scroll_by(-step);
                } else if y > event.bounds.bottom() - edge {
                    scroller.scroll_by(step);
                }
                cx.notify();
            },
        ))
        .child(rows)
        .into_any_element()
}

fn right_item(
    app: &mut AulosApp,
    shape: &Shape,
    ix: usize,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    if ix == 0 {
        return detail_header(app, cx);
    }
    let mut ix = ix - 1;
    if shape.editor {
        if ix == 0 {
            return div()
                .pb(dp(18.0))
                .child(editor_card(app, cx))
                .into_any_element();
        }
        ix -= 1;
    }
    match shape.body {
        Body::Rows(_) => track_row(app, ix, cx),
        Body::Skeleton(_) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(12.0))
            .h(dp(ROW_H))
            .pl(dp(44.0))
            .child(
                div()
                    .w(dp(32.0))
                    .child(skeleton(("pl-sk-cover", ix), None, 32.0, cx)),
            )
            .child(
                div()
                    .w(dp(180.0))
                    .child(skeleton(("pl-sk-title", ix), None, 12.0, cx)),
            )
            .into_any_element(),
        Body::Empty => {
            let smart = matches!(app.views.playlists.sel, Some(Sel::Smart(_)));
            div()
                .text_size(dp(13.5))
                .text_color(app.pal.text_2)
                .child(if smart {
                    aulos_core::fl!("playlists-no-songs-smart")
                } else {
                    aulos_core::fl!("playlists-no-songs")
                })
                .into_any_element()
        }
    }
}

fn detail_header(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(sel) = app.views.playlists.sel.clone() else {
        return div().into_any_element();
    };
    let Some(cur) = resolve(app, &sel) else {
        return div().into_any_element();
    };
    let tracks = tracks_of(app, &cur);
    let (kind, glyph, meta, has, smart_id, name) = match &cur {
        Cur::Plain(p) => {
            let secs = plain_secs(p);
            let n = p.tracks.len().max(p.track_count as usize);
            let meta = if secs > 0 {
                aulos_core::fl!(
                    "playlists-meta-duration",
                    songs = songs(n),
                    duration = duration_long(secs)
                )
            } else {
                songs(n)
            };
            (
                aulos_core::fl!("playlists-kind-playlist").to_uppercase(),
                Icon::Playlist,
                meta,
                !tracks.is_empty(),
                None,
                p.name.clone(),
            )
        }
        Cur::Smart(p) => {
            let secs: u64 = tracks.iter().map(|t| t.duration.as_secs()).sum();
            let n = if tracks.is_empty() {
                p.track_count
            } else {
                tracks.len()
            };
            // A limit that cuts the matches reads "50 of 118 matching songs".
            let total = app.session.playlists.smart_playlist_total;
            let count = if total > n && !tracks.is_empty() {
                aulos_core::fl!("playlists-matching-songs", count = n, total = total)
            } else {
                songs(n)
            };
            let meta = if secs > 0 {
                aulos_core::fl!(
                    "playlists-smart-meta-duration",
                    count = count,
                    duration = duration_long(secs)
                )
            } else {
                aulos_core::fl!("playlists-smart-meta", count = count)
            };
            (
                aulos_core::fl!("playlists-kind-smart").to_uppercase(),
                Icon::Sparkle,
                meta,
                !tracks.is_empty() || p.track_count > 0,
                Some(p.id),
                p.name.clone(),
            )
        }
    };
    let smart = smart_id.is_some();
    let editing = smart_id.is_some_and(|id| {
        app.session
            .playlists
            .smart_playlist_editor
            .as_ref()
            .is_some_and(|e| e.playlist.id == id)
    });
    let keys = app.views.playlists.mosaic.clone();
    let mosaic = mosaic(app, &keys, &name, cx);

    let mut buttons = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_x(dp(8.0))
        .gap_y(dp(6.0));
    let s = sel.clone();
    buttons = buttons.child(
        Pill::new("pl-play", aulos_core::fl!("play"), PillKind::Primary)
            .icon(Icon::Play)
            .height(32.0)
            .enabled(has)
            .on_click(cx.listener(move |app, _, _, cx| play(app, &s, false, None, cx))),
    );
    let s = sel.clone();
    buttons = buttons.child(
        Pill::new(
            "pl-shuffle",
            aulos_core::fl!("shuffle"),
            PillKind::Secondary,
        )
        .icon(Icon::Shuffle)
        .height(32.0)
        .enabled(has)
        .on_click(cx.listener(move |app, _, _, cx| play(app, &s, true, None, cx))),
    );
    if let Some(id) = smart_id {
        buttons = buttons.child(
            Pill::new(
                "pl-edit",
                aulos_core::fl!("playlists-edit-rules"),
                if editing {
                    PillKind::Active
                } else {
                    PillKind::Secondary
                },
            )
            .icon(Icon::SlidersHorizontal)
            .height(32.0)
            .on_click(cx.listener(move |app, _, _, cx| edit_rules(app, id, cx))),
        );
    } else {
        let s = sel.clone();
        buttons = buttons.child(
            Pill::new(
                "pl-rename",
                aulos_core::fl!("rename-playlist"),
                PillKind::Secondary,
            )
            .icon(Icon::PencilSimple)
            .height(32.0)
            .on_click(cx.listener(move |app, _, window, cx| open_rename(app, &s, window, cx))),
        );
    }
    let s = sel.clone();
    buttons = buttons.child(
        Pill::new(
            "pl-export",
            aulos_core::fl!("playlists-export"),
            PillKind::Secondary,
        )
        .icon(Icon::UploadSimple)
        .height(32.0)
        .on_click(cx.listener(move |app, _, _, cx| export(app, &s, cx))),
    );
    let s = sel;
    buttons = buttons.child(
        Pill::new(
            "pl-delete",
            aulos_core::fl!("delete-playlist"),
            PillKind::Danger,
        )
        .icon(Icon::Trash)
        .height(32.0)
        .on_click(cx.listener(move |app, _, window, cx| open_delete(app, &s, window, cx))),
    );

    div()
        .pb(dp(18.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_end()
                .gap(dp(20.0))
                .h(dp(HEADER_H))
                .child(mosaic)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(dp(6.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(dp(6.0))
                                .child(icon(glyph, 12.0, smart, pal.text_3))
                                .child(
                                    div()
                                        .text_size(dp(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_3)
                                        .child(kind),
                                ),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(30.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(pal.text)
                                .child(name),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(13.0))
                                .text_color(pal.text_2)
                                .child(meta),
                        )
                        .child(div().h(dp(2.0)))
                        .child(buttons),
                ),
        )
        .into_any_element()
}

/// The 120 dp header cover: a 2×2 mosaic of the playlist's albums (one cover when it has a
/// single album, a gradient when it has none).
fn mosaic(
    app: &mut AulosApp,
    keys: &[String],
    seed: &str,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let frame = div()
        .flex_none()
        .size(dp(120.0))
        .rounded(dp(10.0))
        .shadow_lg();
    if keys.len() < 2 {
        let key = keys.first().map_or(seed, String::as_str);
        let image = keys
            .first()
            .and_then(|k| app.covers.thumb(k, &app.session.library.covers, cx));
        return frame
            .child(cover(image, 120.0, 10.0, key, pal))
            .into_any_element();
    }
    let mut grid = frame.overflow_hidden().flex().flex_row().flex_wrap();
    for q in 0..4usize {
        let key = &keys[q % keys.len()];
        let image = app.covers.thumb(key, &app.session.library.covers, cx);
        grid = grid.child(cover(image, 60.0, 0.0, key, pal));
    }
    grid.into_any_element()
}

fn track_row(app: &mut AulosApp, i: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let (pal, accent) = (app.pal, app.accent);
    let Some(sel) = app.views.playlists.sel.clone() else {
        return div().into_any_element();
    };
    let Some(track) = shown_tracks(app).and_then(|t| t.get(i)).cloned() else {
        return div().into_any_element();
    };
    let plain_id = match &sel {
        Sel::Plain(id) => Some(id.clone()),
        Sel::Smart(_) => None,
    };
    let editing = if plain_id.is_some() {
        app.session.playlist_editing()
    } else {
        PlaylistEditing {
            remove: false,
            reorder: false,
        }
    };
    let current = app
        .session
        .playback
        .current_track
        .as_ref()
        .is_some_and(|c| c.id == track.id && c.source_uri == track.source_uri);
    let selected = app.views.playlists.row_sel == Some(i);
    let narrow = app.narrow();
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let this = cx.entity();
    let touch = app.compact() || gesture::touch_ui();
    let reorder = app.views.playlists.reorder.clone();
    let lifted = reorder.from() == Some(i);
    let target = reorder.over().filter(|_| !lifted);

    // Number, play glyph on hover, or the playing note.
    let num = div()
        .relative()
        .flex_none()
        .w(dp(24.0))
        .h(dp(ROW_H))
        .flex()
        .items_center()
        .justify_end()
        .child(if current {
            div()
                .pr(dp(4.0))
                .child(icon(Icon::MusicNotesSimple, 13.0, true, accent.fill))
                .into_any_element()
        } else {
            div()
                .group_hover("playlist-row", |s| s.invisible())
                .font_family(font_mono())
                .text_size(dp(12.0))
                .text_color(pal.text_3)
                .child((i + 1).to_string())
                .into_any_element()
        })
        .children((!current).then(|| {
            div()
                .absolute()
                .right(dp(4.0))
                .invisible()
                .group_hover("playlist-row", |s| s.visible())
                .child(icon(Icon::Play, 12.0, true, pal.text))
        }));

    let title_color = if current { accent.text } else { pal.text };
    let mut text = track.title.clone();
    let title_len = text.len();
    if !track.artist.is_empty() {
        text.push_str(" · ");
        text.push_str(&track.artist);
    }
    let title = StyledText::new(text).with_highlights([(
        0..title_len,
        HighlightStyle {
            color: Some(gpui::rgb_to_hsla(title_color)),
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        },
    )]);

    let rating = track.rating.unwrap_or(0);
    let stars = (!narrow).then(|| {
        let mut row = div().flex().flex_row().flex_none();
        for n in 0..5u8 {
            let on = n < rating;
            let t = track.clone();
            row = row.child(
                div()
                    .id(("pl-star", i * 5 + usize::from(n)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(dp(STAR_STEP))
                    .h(dp(ROW_H - 6.0))
                    .cursor_pointer()
                    .opacity(if on { 1.0 } else { 0.8 })
                    .hover(|s| s.opacity(1.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.rate(&t, if rating == n + 1 { 0 } else { n + 1 }, cx);
                    }))
                    .child(icon(
                        Icon::Star,
                        12.0,
                        on,
                        if on { pal.text } else { pal.text_5 },
                    )),
            );
        }
        row
    });

    let remove = (editing.remove && plain_id.is_some()).then(|| {
        let id = plain_id.clone().unwrap_or_default();
        div()
            .id(("pl-remove", i))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(if touch { 36.0 } else { 24.0 }))
            .rounded(dp(radius::SM))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(idx) = playlist_index(app, &id) {
                    let effect = app.session.remove_track_from_playlist(idx, i);
                    app.run(effect, cx);
                }
            }))
            .child(
                div()
                    .when(!touch, |d| {
                        d.invisible().group_hover("playlist-row", |s| s.visible())
                    })
                    .child(icon(Icon::X, 13.0, false, pal.text_3)),
            )
    });
    // Touch has no mouse drag: the grip is the handle of a reorder.
    let grip = editing.reorder.then(|| {
        let (id, this) = (plain_id.clone().unwrap_or_default(), this.clone());
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h_full()
            .w(dp(if touch { 28.0 } else { 14.0 }))
            .child(
                div()
                    .when(!touch, |d| {
                        d.invisible().group_hover("playlist-row", |s| s.visible())
                    })
                    .child(icon(Icon::DotsSixVertical, 14.0, false, pal.text_3)),
            )
            .child(
                reorder.handle("playlist-grip", i, move |from, slot, _, cx| {
                    if let Some(to) = super::drop_target(from, slot) {
                        this.update(cx, |app, cx| {
                            if let Some(idx) = playlist_index(app, &id) {
                                let effect = app.session.move_playlist_track(idx, from, to);
                                app.run(effect, cx);
                            }
                        });
                    }
                }),
            )
    });

    let menu_track = track.clone();
    let click_sel = sel.clone();
    let drop_id = plain_id.clone().unwrap_or_default();
    let mut row = div()
        .id(("playlist-row", i))
        .group("playlist-row")
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .h(dp(ROW_H))
        .pl(dp(8.0))
        .pr(dp(8.0))
        .rounded(dp(6.0))
        .cursor_pointer()
        .on_context_menu(cx.entity(), move |app, _| {
            menus::track_menu(app, &menu_track, None)
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            app.views.playlists.row_sel = Some(i);
            play(app, &click_sel, false, Some(i), cx);
        }))
        .children(grip)
        .child(reorder.row_probe(i))
        .child(num)
        .child(cover(image, 32.0, 4.0, &key, pal))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(13.0))
                .text_color(pal.text_2)
                .child(title),
        )
        .children(stars)
        .child(
            div()
                .flex_none()
                .w(dp(54.0))
                .children(Quality::of(&track).map(|q| quality_badge(q, pal))),
        )
        .child(
            div()
                .flex_none()
                .w(dp(44.0))
                .flex()
                .justify_end()
                .font_family(font_mono())
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(format_duration(track.duration.as_secs())),
        )
        .children(remove);
    row = if current {
        row.bg(accent.row_tint)
    } else if selected {
        row.bg(pal.row_sel)
    } else {
        row.hover(move |s| s.bg(pal.hover))
    };

    if !editing.reorder {
        return row.into_any_element();
    }
    let row = row
        .when(lifted, |d| d.opacity(0.45))
        .when_some(target.filter(|over| *over == i), |d, _| {
            // The finger is over this row: a line on the side the lifted row would land.
            let d = d.border_color(accent.fill);
            if reorder.from().is_some_and(|from| from > i) {
                d.border_t_2()
            } else {
                d.border_b_2()
            }
        })
        .drag_over::<RowDrag>(move |s, drag, _, _| {
            if drag.list != DRAG_LIST || drag.from == i {
                return s;
            }
            // The row lands where this one is: a line on the side it goes to.
            let s = s.border_color(accent.fill);
            if drag.from > i {
                s.border_t_2()
            } else {
                s.border_b_2()
            }
        })
        .on_drop::<RowDrag>(move |drag, _, cx| {
            if drag.list != DRAG_LIST {
                return;
            }
            let slot = if drag.from < i { i + 1 } else { i };
            if let Some(to) = super::drop_target(drag.from, slot) {
                let (from, id) = (drag.from, drop_id.clone());
                this.update(cx, |app, cx| {
                    if let Some(idx) = playlist_index(app, &id) {
                        let effect = app.session.move_playlist_track(idx, from, to);
                        app.run(effect, cx);
                    }
                });
            }
        });
    draggable(
        row,
        RowDrag {
            list: DRAG_LIST,
            from: i,
            label: track.title.clone().into(),
        },
    )
}

// ---------------------------------------------------------------------------
// The smart-playlist rules editor
// ---------------------------------------------------------------------------

/// What a smart playlist's rows are "picked" by: random first, then every other order field
/// ascending and descending.
fn order_choices() -> Vec<(OrderField, bool)> {
    let mut choices = vec![(OrderField::Random, false)];
    for field in OrderField::ALL {
        if field != OrderField::Random {
            choices.push((field, false));
            choices.push((field, true));
        }
    }
    choices
}

/// The text of an [`order_choices`] entry after "picked": "at random", "by title, ascending".
fn order_label((field, desc): (OrderField, bool)) -> String {
    if field == OrderField::Random {
        return aulos_core::fl!("playlists-order-random");
    }
    let field = field.label().to_lowercase();
    if desc {
        aulos_core::fl!("playlists-order-desc", field = field)
    } else {
        aulos_core::fl!("playlists-order-asc", field = field)
    }
}

/// Runs `f` on the open editor.
fn edit(app: &mut AulosApp, cx: &mut Context<AulosApp>, f: impl FnOnce(&mut EditorState)) {
    if let Some(ed) = app.session.playlists.smart_playlist_editor.as_mut() {
        f(ed);
    }
    cx.notify();
}

fn editor_card(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let (Some(ed), Some(fields)) = (
        app.session.playlists.smart_playlist_editor.as_ref(),
        app.views.playlists.fields.as_ref(),
    ) else {
        return div().into_any_element();
    };
    let this = cx.entity();
    let label = |text: String, color| {
        div()
            .flex_none()
            .text_size(dp(13.0))
            .text_color(color)
            .child(text)
    };

    let name_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(label(aulos_core::fl!("playlists-editor-name"), pal.text_2))
        .child(
            div().w(dp(280.0)).child(
                TextField::new(&fields.name.field)
                    .placeholder(aulos_core::fl!("playlists-name-placeholder")),
            ),
        );

    let mode = Dropdown::new(
        "match-mode",
        [
            aulos_core::fl!("playlists-editor-match-all"),
            aulos_core::fl!("playlists-editor-match-any"),
        ],
        usize::from(ed.playlist.match_mode == MatchMode::Any),
        this.clone(),
        |app, n, _, cx| edit(app, cx, |ed| ed.set_match_mode(n)),
    );
    let match_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(label(aulos_core::fl!("playlists-editor-match"), pal.text))
        .child(mode)
        .child(label(
            aulos_core::fl!("playlists-editor-of-rules"),
            pal.text,
        ));

    let mut rules = div().flex().flex_col().gap(dp(10.0));
    for (i, rule) in ed.playlist.rules.iter().enumerate() {
        let (field, op) = (rule.field, rule.op);
        let field_i = RuleField::ALL.iter().position(|f| *f == field).unwrap_or(0);
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(8.0))
            .child(Dropdown::new(
                ("rule-field", i),
                RuleField::ALL.iter().map(|f| f.label()),
                field_i,
                this.clone(),
                move |app, n, _, cx| edit(app, cx, |ed| ed.set_rule_field(i, n)),
            ));
        if field.is_choice() {
            // Only `is` / `is not` apply to a fixed set of choices.
            let ops = [RuleOp::Is, RuleOp::IsNot];
            let op_i = ops.iter().position(|o| *o == op).unwrap_or(0);
            row = row.child(Dropdown::new(
                ("rule-op", i),
                ops.iter().map(|o| o.label()),
                op_i,
                this.clone(),
                move |app, n, _, cx| {
                    if let Some(all) = RuleOp::ALL.iter().position(|o| *o == ops[n]) {
                        edit(app, cx, |ed| ed.set_rule_op(i, all));
                    }
                },
            ));
            let tier = QualityTier::from_code(rule.value.trim());
            let current = tier
                .and_then(|t| QualityTier::ALL.iter().position(|a| *a == t))
                .unwrap_or(0);
            row = row
                .child(Dropdown::new(
                    ("rule-value", i),
                    QualityTier::ALL.iter().map(|t| t.label()),
                    current,
                    this.clone(),
                    move |app, n, _, cx| {
                        edit(app, cx, |ed| {
                            ed.set_rule_value(i, QualityTier::ALL[n].code().to_owned());
                        });
                    },
                ))
                .child(div().flex_1());
        } else {
            let op_i = RuleOp::ALL.iter().position(|o| *o == op).unwrap_or(0);
            row = row.child(Dropdown::new(
                ("rule-op", i),
                RuleOp::ALL.iter().map(|o| o.label()),
                op_i,
                this.clone(),
                move |app, n, _, cx| edit(app, cx, |ed| ed.set_rule_op(i, n)),
            ));
            let value = &fields.rules[i].value.field;
            if op == RuleOp::Between {
                row = row
                    .child(div().flex_1().min_w_0().child(
                        TextField::new(value).placeholder(aulos_core::fl!("playlists-editor-from")),
                    ))
                    .child(label(aulos_core::fl!("playlists-editor-and"), pal.text_2))
                    .child(
                        div().flex_1().min_w_0().child(
                            TextField::new(&fields.rules[i].value2.field)
                                .placeholder(aulos_core::fl!("playlists-editor-to")),
                        ),
                    );
            } else {
                row = row.child(
                    div().flex_1().min_w_0().child(
                        TextField::new(value)
                            .placeholder(aulos_core::fl!("smart-playlist-value-placeholder")),
                    ),
                );
            }
        }
        let remove_this = this.clone();
        row = row.child(
            IconButton::new(("rule-remove", i), Icon::MinusCircle, pal.text_3, pal.hover)
                .size(28.0, 16.0)
                .tip(aulos_core::fl!("remove-rule-tooltip"))
                .on_click(move |_, _, cx| {
                    remove_this.update(cx, |app, cx| {
                        if let Some(f) = app.views.playlists.fields.as_mut()
                            && i < f.rules.len()
                        {
                            f.rules.remove(i);
                        }
                        edit(app, cx, |ed| ed.remove_rule(i));
                    });
                }),
        );
        rules = rules.child(row);
    }

    let add = Pill::new("add-rule", aulos_core::fl!("add-rule"), PillKind::Ghost)
        .icon(Icon::Plus)
        .height(30.0)
        .on_click(cx.listener(|app, _, _, cx| edit(app, cx, EditorState::add_rule)));

    let limit_on = ed.limit_enabled;
    let limit_field = div()
        .relative()
        .flex_none()
        .w(dp(56.0))
        .opacity(if limit_on { 1.0 } else { 0.4 })
        .child(TextField::new(&fields.limit.field).placeholder("50"))
        .children((!limit_on).then(|| div().absolute().size_full().occlude()));
    let orders = order_choices();
    let current = orders
        .iter()
        .position(|(f, desc)| {
            *f == ed.playlist.order_by
                && (*f == OrderField::Random || *desc == ed.playlist.order_desc)
        })
        .unwrap_or(0);
    let picked = {
        let orders = orders.clone();
        let labels: Vec<String> = orders.iter().map(|o| order_label(*o)).collect();
        Dropdown::new(
            "order-pick",
            labels,
            current,
            this.clone(),
            move |app, n, _, cx| {
                let (field, desc) = orders[n];
                edit(app, cx, |ed| {
                    if let Some(i) = OrderField::ALL.iter().position(|f| *f == field) {
                        ed.set_order_by(i);
                    }
                    ed.set_order_desc(desc);
                });
            },
        )
    };
    let limit_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(8.0))
        .child(Toggle::new("limit-toggle", limit_on).on_change({
            let this = this.clone();
            move |on, _, cx| {
                this.update(cx, |app, cx| edit(app, cx, |ed| ed.set_limit_enabled(on)));
            }
        }))
        .child(label(aulos_core::fl!("smart-playlist-limit"), pal.text))
        .child(limit_field)
        .child(label(aulos_core::fl!("playlists-editor-songs"), pal.text))
        .child(label(aulos_core::fl!("playlists-editor-picked"), pal.text))
        .child(picked);

    // "N songs match", or what is wrong with the rules.
    let rule_error = !ed.playlist.rule_errors().is_empty();
    let status = div().flex().flex_row().items_center().gap(dp(4.0));
    let status = match (ed.match_count, ed.errors.first()) {
        (_, Some(err)) if rule_error => status.child(
            div()
                .text_size(dp(12.5))
                .text_color(pal.danger)
                .child(err.clone()),
        ),
        (Some(n), err) => {
            let tail = aulos_core::fl!(
                "playlists-editor-matches-tail",
                count = i64::try_from(n).unwrap_or(i64::MAX)
            );
            status
                .child(
                    div()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(n.to_string()),
                )
                .child(label(tail, pal.text_2))
                .children(err.map(|err| {
                    div()
                        .ml(dp(8.0))
                        .text_size(dp(12.5))
                        .text_color(pal.danger)
                        .child(err.clone())
                }))
        }
        (None, err) => {
            let (text, color) = match err {
                Some(err) => (err.clone(), pal.danger),
                None => (aulos_core::fl!("playlists-editor-counting"), pal.text_3),
            };
            status.child(div().text_size(dp(12.5)).text_color(color).child(text))
        }
    };
    let valid = ed.errors.is_empty();
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .child(div().flex_1().min_w_0().child(status))
        .child(
            Pill::new(
                "editor-cancel",
                aulos_core::fl!("playlists-cancel"),
                PillKind::Ghost,
            )
            .height(30.0)
            .on_click(cx.listener(|app, _, _, cx| {
                app.session.playlists.cancel_smart_editor();
                cx.notify();
            })),
        )
        .child(
            Pill::new(
                "editor-save",
                aulos_core::fl!("playlists-editor-save"),
                PillKind::Primary,
            )
            .height(30.0)
            .enabled(valid)
            .on_click(cx.listener(|app, _, _, cx| save_rules(app, cx))),
        );

    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .p(dp(16.0))
        .rounded(dp(12.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .child(name_row)
        .child(match_row)
        .child(rules)
        .child(div().flex().child(add))
        .child(div().h(dp(1.0)).bg(pal.stroke))
        .child(limit_row)
        .child(footer)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Dialogs
// ---------------------------------------------------------------------------

/// The body of the create dialog: kind, hint, name, Cancel / Create.
fn create_dialog(
    app: &mut AulosApp,
    _window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let Some(form) = app.views.playlists.create.as_ref() else {
        return div().into_any_element();
    };
    let (smart, ready) = (form.smart, !form.input.field.text(cx).trim().is_empty());
    let this = cx.entity();
    let submit_this = this.clone();
    let hint = if smart {
        aulos_core::fl!("playlists-create-hint-smart")
    } else {
        aulos_core::fl!("playlists-create-hint-plain")
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(10.0))
        .child(
            div()
                .text_size(dp(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("playlists-new")),
        )
        .child(
            Segmented::new(
                "playlists-create-kind",
                [
                    Seg::from(aulos_core::fl!("playlists-kind-playlist").as_str()),
                    Seg::from(aulos_core::fl!("playlists-kind-smart-label").as_str()),
                ],
                usize::from(smart),
            )
            .height(28.0)
            .on_change(move |kind, _, cx| {
                this.update(cx, |app, cx| {
                    if let Some(form) = app.views.playlists.create.as_mut() {
                        form.smart = kind == 1;
                    }
                    cx.notify();
                });
            }),
        )
        .child(div().text_size(dp(12.5)).text_color(pal.text_2).child(hint))
        .child(
            TextField::new(&form.input.field)
                .placeholder(aulos_core::fl!("playlists-name-placeholder"))
                .on_submit(move |window, cx| {
                    submit_this.update(cx, |app, cx| submit_create(app, window, cx));
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(dp(8.0))
                .child(
                    Pill::new(
                        "playlists-create-cancel",
                        aulos_core::fl!("playlists-cancel"),
                        PillKind::Ghost,
                    )
                    .height(32.0)
                    .on_click(cx.listener(|app, _, _, cx| app.close_dialog(cx))),
                )
                .child(
                    Pill::new(
                        "playlists-create-submit",
                        aulos_core::fl!("playlists-create"),
                        PillKind::Primary,
                    )
                    .height(32.0)
                    .enabled(ready)
                    .on_click(cx.listener(|app, _, window, cx| submit_create(app, window, cx))),
                ),
        )
        .into_any_element()
}

fn submit_create(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) {
    let Some(form) = app.views.playlists.create.as_ref() else {
        return;
    };
    let name = form.input.field.text(cx).trim().to_owned();
    if name.is_empty() {
        return;
    }
    let smart = form.smart;
    app.close_dialog(cx);
    app.views.playlists.create = None;
    if smart {
        app.session.playlists.new_smart_playlist();
        if let Some(ed) = &mut app.session.playlists.smart_playlist_editor {
            ed.set_name(name);
        }
        cx.notify();
    } else {
        let effect = app.session.create_playlist(name.clone());
        app.run(effect, cx);
        app.views.playlists.select_new = Some((false, name, Instant::now()));
    }
}

fn open_rename(app: &mut AulosApp, sel: &Sel, window: &mut Window, cx: &mut Context<AulosApp>) {
    let Sel::Plain(id) = sel else { return };
    let Some(name) = app
        .session
        .playlists
        .playlists
        .iter()
        .find(|p| p.id == *id)
        .map(|p| p.name.clone())
    else {
        return;
    };
    let id = id.clone();
    app.prompt(
        aulos_core::fl!("playlists-rename-title"),
        aulos_core::fl!("playlists-editor-name"),
        aulos_core::fl!("playlists-name-placeholder"),
        aulos_core::fl!("rename-playlist"),
        move |app, new_name, _, cx| {
            let new_name = new_name.trim().to_owned();
            if let Some(idx) = playlist_index(app, &id)
                && !new_name.is_empty()
            {
                let effect = app.session.rename_playlist(idx, new_name);
                app.run(effect, cx);
            }
        },
        window,
        cx,
    );
    if let Some(crate::overlay::Dialog::Prompt(d)) = app.overlays.dialog.as_ref() {
        d.input.set_text(&name, cx);
    }
}

fn open_delete(app: &mut AulosApp, sel: &Sel, window: &mut Window, cx: &mut Context<AulosApp>) {
    let Some(name) = resolve(app, sel).map(|c| c.name().to_owned()) else {
        return;
    };
    let sel = sel.clone();
    app.confirm(
        aulos_core::fl!("playlists-delete-title", name = name.as_str()),
        aulos_core::fl!("playlists-delete-body"),
        aulos_core::fl!("delete-playlist"),
        true,
        move |app, _, cx| delete(app, &sel, cx),
        window,
        cx,
    );
}

// ---------------------------------------------------------------------------
// What the controls do
// ---------------------------------------------------------------------------

fn playlist_index(app: &AulosApp, id: &str) -> Option<usize> {
    app.session
        .playlists
        .playlists
        .iter()
        .position(|p| p.id == id)
}

fn edit_rules(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    if let Some(idx) = app
        .session
        .playlists
        .smart_playlists
        .iter()
        .position(|p| p.id == id)
    {
        app.session.playlists.edit_smart_playlist(idx);
        cx.notify();
    }
}

fn save_rules(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let info = app
        .session
        .playlists
        .smart_playlist_editor
        .as_ref()
        .map(|e| {
            (
                e.playlist.id == 0,
                e.playlist.name.clone(),
                e.errors.is_empty(),
            )
        });
    let effect = app.session.playlists.save_smart_editor();
    app.run(effect, cx);
    if let Some((true, name, true)) = info {
        app.views.playlists.select_new = Some((true, name, Instant::now()));
    }
}

enum Source {
    Tracks(Vec<Track>),
    /// A smart playlist not currently shown: resolve it by index.
    Resolve(usize),
}

fn play(
    app: &mut AulosApp,
    sel: &Sel,
    shuffle: bool,
    from: Option<usize>,
    cx: &mut Context<AulosApp>,
) {
    let source = match resolve(app, sel) {
        Some(Cur::Plain(p)) => Some(Source::Tracks(p.tracks.clone())),
        Some(Cur::Smart(p)) => {
            let shown = app.views.playlists.sel.as_ref() == Some(sel);
            let loaded = &app.session.playlists.smart_playlist_tracks;
            if shown && !loaded.is_empty() {
                Some(Source::Tracks(loaded.clone()))
            } else {
                app.session
                    .playlists
                    .smart_playlists
                    .iter()
                    .position(|s| s.id == p.id)
                    .map(Source::Resolve)
            }
        }
        None => None,
    };
    match source {
        Some(Source::Tracks(tracks)) => {
            if tracks.is_empty() {
                return;
            }
            if shuffle {
                home::play_shuffled(app, tracks, cx);
            } else {
                let update = app.session.play_tracks(tracks, from.unwrap_or(0));
                app.run(update, cx);
            }
        }
        Some(Source::Resolve(idx)) => {
            if shuffle && !app.session.config.config.shuffle {
                app.toggle_shuffle(cx);
            }
            let effect = app.session.playlists.resolve_smart_playlist(idx);
            app.run(effect, cx);
        }
        None => {}
    }
}

fn delete(app: &mut AulosApp, sel: &Sel, cx: &mut Context<AulosApp>) {
    match sel {
        Sel::Plain(id) => {
            if let Some(idx) = playlist_index(app, id) {
                let effect = app.session.delete_playlist(idx);
                app.run(effect, cx);
            }
        }
        Sel::Smart(id) => {
            let effect = app
                .session
                .playlists
                .smart_playlists
                .iter()
                .position(|p| p.id == *id)
                .and_then(|idx| app.session.playlists.delete_smart_playlist(idx));
            if let Some(effect) = effect {
                app.run(effect, cx);
            }
        }
    }
    let st = &mut app.views.playlists;
    if st.sel.as_ref() == Some(sel) {
        st.sel = None;
        st.row_sel = None;
    }
    cx.notify();
}

// ---------------------------------------------------------------------------
// Playlist files
// ---------------------------------------------------------------------------

/// "Import": picks playlist files and imports them.
fn import(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = Filter::new(
        aulos_core::fl!("playlists-filter-import"),
        aulos_core::library::m3u::PLAYLIST_EXTENSIONS
            .iter()
            .copied(),
    );
    app.pick_files(
        aulos_core::fl!("playlists-import-dialog-title"),
        Some(filter),
        cx,
        |app, paths, cx| {
            let effect = aulos_core::session::import_playlist_files(paths);
            app.run(effect, cx);
        },
    );
}

/// "Export": asks where to save, then writes the playlist as an M3U file.
fn export(app: &mut AulosApp, sel: &Sel, cx: &mut Context<AulosApp>) {
    let found: Option<Option<(String, ExportSource)>> = match sel {
        Sel::Plain(id) => playlist_index(app, id).map(|idx| {
            if app.session.playlists.playlist_tracks(idx).is_none() {
                None
            } else {
                app.session.playlists.export_tracks(idx)
            }
        }),
        Sel::Smart(id) => app
            .session
            .playlists
            .smart_playlists
            .iter()
            .position(|p| p.id == *id)
            .map(|idx| app.session.playlists.export_smart(idx)),
    };
    let Some(found) = found else { return };
    let Some((name, source)) = found else {
        app.toast(aulos_core::fl!("playlists-export-empty"), cx);
        return;
    };
    // A staged file (Android) is written away from where it ends up: entries relative to it
    // would point nowhere.
    let relative =
        app.session.config.config.m3u_relative_paths && !crate::dialogs::SAVES_ARE_STAGED;
    let default_name = format!(
        "{}.m3u8",
        aulos_core::library::playlist_io::sanitize_file_name(&name)
    );
    let filter = Filter::new(aulos_core::fl!("playlists-filter-m3u"), ["m3u8", "m3u"]);
    app.save_file(
        aulos_core::fl!("playlists-export-dialog-title"),
        default_name,
        Some(filter),
        cx,
        move |_, mut path, cx| {
            if path.extension().is_none() {
                path.set_extension("m3u8");
            }
            cx.spawn(async move |this, cx| {
                let result =
                    aulos_core::session::export_playlist(source, path.clone(), relative).await;
                // The file may be a staged copy of the document the user chose.
                let result = match result {
                    Ok(outcome) => crate::dialogs::commit_save(&path).await.map(|()| outcome),
                    Err(reason) => Err(reason),
                };
                this.update(cx, |app, cx| match result {
                    Ok(outcome) => {
                        let file = outcome
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let text = if outcome.skipped > 0 {
                            aulos_core::fl!(
                                "playlists-export-done-skipped",
                                count = outcome.written,
                                file = file.as_str(),
                                skipped = outcome.skipped
                            )
                        } else {
                            aulos_core::fl!(
                                "playlists-export-done",
                                count = outcome.written,
                                file = file.as_str()
                            )
                        };
                        app.toast(text, cx);
                    }
                    Err(reason) => app.toast_error(
                        aulos_core::fl!("playlists-export-failed", reason = reason.as_str()),
                        cx,
                    ),
                })
                .ok();
            })
            .detach();
        },
    );
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

/// Up / Down move the track selection, Enter plays from it (no text field has focus).
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let Some(sel) = app.views.playlists.sel.clone() else {
        return;
    };
    let n = shown_tracks(app).map_or(0, <[Track]>::len);
    if n == 0 {
        return;
    }
    let st = &mut app.views.playlists;
    match key {
        PageKey::Up | PageKey::Down => {
            let next = match (key, st.row_sel) {
                (PageKey::Down, None) => 0,
                (PageKey::Down, Some(i)) => (i + 1).min(n - 1),
                (_, None) => n - 1,
                (_, Some(i)) => i.saturating_sub(1),
            };
            st.row_sel = Some(next);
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
            if let Some(i) = app.views.playlists.row_sel {
                play(app, &sel, false, Some(i), cx);
            }
        }
    }
}
