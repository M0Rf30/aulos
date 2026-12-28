//! The tag editor page (port of `crates/aulos/src/views/tagger.rs`): loaded files grouped by
//! album on the left, the field table of the selection in the middle, cover art / MusicBrainz /
//! AcoustID cards on the right.
//!
//! `aulos_core::tagger::TaggerState` (on the session) decides what happens; this draws it,
//! turns clicks into `TaggerMessage`s and starts the background jobs a transition asks for
//! (see `jobs`).

mod files;
mod jobs;
mod keys;
mod matching;
mod meta;
mod side;
mod tools;
mod ui;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use aulos_core::tagger::thumbs::ThumbCache;
use aulos_core::tagger::{
    Confirm, Facts, FileId, MatchField, ScanPhase, TagFile, TaggerMessage, keys as tag_keys,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ExternalPaths, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, RenderImage,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, px,
};
use gpui_ce_elements::editable_text::TextChanged;

pub use jobs::open_tracks;
pub use keys::bind as bind_keys;
use keys::focus_page;

use super::PageKey;
use crate::app::AulosApp;
use crate::theme::dp;
use crate::widgets::{Icon, InputField, Seg, Segmented};
use ui::{Bar, GAP, Handler, Look, banner, busy_rail, spinner, tool_button, tool_icon};

/// The files table takes this share of the page, within these bounds.
const FILES_SHARE: f32 = 0.38;
const FILES_W_MIN: f32 = 280.0;
const FILES_W_MAX: f32 = 620.0;
const SIDE_W: f32 = 280.0;
/// The least the centre column works with. When the three columns do not fit, the right one's
/// cards move under the field table.
const META_W_MIN: f32 = 520.0;
const PAD: f32 = 16.0;

/// One row of the files list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    /// The header of the cluster at this index.
    Head(usize),
    File(FileId),
}

/// What the centre column shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Center {
    Fields,
    Rename,
    Filename,
    Batch,
    /// Reviewing the applied MusicBrainz release.
    Match,
}

/// A text input kept in step with a value of the editor state.
struct Synced {
    field: InputField,
    /// The state-side value the field was last set to or read from.
    synced: String,
}

/// UI-only state of the page.
pub struct State {
    thumbs: ThumbCache<Arc<RenderImage>>,
    /// Every image in `thumbs`, to free from the window's atlas when the editor empties.
    thumb_images: Vec<Arc<RenderImage>>,
    /// The files filter.
    filter: Option<InputField>,
    /// The file the last plain click landed on; shift-click extends from it.
    anchor: Option<FileId>,
    /// The add-field form is open.
    add_open: bool,
    /// The pane shown on phones (0 files, 1 metadata).
    pane: usize,
    /// The flattened rows of the files list.
    list: ListState,
    items: Vec<Item>,
    /// Files the applied release left without a track.
    unmatched: HashSet<FileId>,
    /// Text inputs that follow editor state, by id.
    inputs: HashMap<String, Synced>,
    /// Ids of the inputs the last frame drew; the others are dropped at the next one.
    drawn: HashSet<String>,
    /// The tab of the centre column.
    center: Center,
    /// Settings and previews of the rename, file name and batch tabs.
    tools: tools::Tools,
    /// The sorted column and whether it ascends; `None`: grouped by album.
    sort: Option<(files::Col, bool)>,
    /// Every file in the order the table shows them (filter ignored).
    order: Vec<FileId>,
    /// What `items` and `order` were built for.
    rows_key: Option<files::RowsKey>,
    /// The visible columns of the table and their widths.
    cols: Vec<(files::Col, f32)>,
    /// Keeps the page on the focus path so its shortcuts work with no field focused.
    page_focus: Option<FocusHandle>,
    /// The page takes the focus at the next frame.
    focus_pending: bool,
    /// The input (by id) the next frame focuses.
    pending_focus: Option<String>,
    /// The field input being typed into, so a new field starts a new undo step.
    typing: Option<String>,
    /// Scrolls the field rows to the one a key moved to.
    rows_scroll: UniformListScrollHandle,
    /// The release's per-field changes for an editor revision.
    matching: Option<(u64, Vec<MatchField>)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            thumbs: ThumbCache::default(),
            thumb_images: Vec::new(),
            filter: None,
            anchor: None,
            add_open: false,
            pane: 0,
            list: ListState::new(0, ListAlignment::Top, px(300.0)),
            items: Vec::new(),
            unmatched: HashSet::new(),
            inputs: HashMap::new(),
            drawn: HashSet::new(),
            center: Center::Fields,
            tools: tools::Tools::default(),
            sort: None,
            order: Vec::new(),
            rows_key: None,
            cols: Vec::new(),
            page_focus: None,
            focus_pending: false,
            pending_focus: None,
            typing: None,
            rows_scroll: UniformListScrollHandle::new(),
            matching: None,
        }
    }
}

// ---------------------------------------------------------------- entry points

/// The route was entered: pick up results that arrived meanwhile.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.tagger.focus_pending = true;
    ensure_filter(app, cx);
    jobs::decode_thumbs(app, cx);
}

/// Per-frame work driven by session events: decode the thumbnails the table needs.
pub fn pump(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    jobs::decode_thumbs(app, cx);
}

/// Up and Down step through the files; Enter starts editing the first field. (Inside a field
/// they belong to it: see `keys`.)
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    match key {
        PageKey::Up => files::step_selection(app, -1),
        PageKey::Down => files::step_selection(app, 1),
        PageKey::Confirm => {
            let st = &app.session.tagger;
            let first = st
                .rows()
                .iter()
                .find(|r| !r.multiline)
                .map(|r| r.key.clone());
            if let Some(first) = first.filter(|_| st.selection_editable()) {
                keys::focus_row(app, &first, cx);
            }
        }
    }
    cx.notify();
}

fn ensure_filter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.tagger.filter.is_none() {
        let field = InputField::new(cx);
        cx.subscribe(&field.state(), |_, _, _: &TextChanged, cx| cx.notify())
            .detach();
        app.views.tagger.filter = Some(field);
    }
}

// ---------------------------------------------------------------- helpers

/// A click handler that dispatches `msg`.
fn act(
    cx: &Context<AulosApp>,
    msg: TaggerMessage,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |app, _, _, cx| send(app, msg.clone(), cx))
}

fn send(app: &mut AulosApp, msg: TaggerMessage, cx: &mut Context<AulosApp>) {
    jobs::dispatch(app, msg, cx);
}

/// "1 file" / "N files".
fn files_text(n: usize) -> String {
    aulos_core::fl!("tagger-files-count", count = n)
}

/// The state-side text for the input `id`, if its value still exists.
fn wanted(app: &AulosApp, id: &str) -> Option<String> {
    let st = &app.session.tagger;
    if let Some(key) = id.strip_prefix("f:") {
        return st
            .rows()
            .iter()
            .find(|r| r.key == key)
            .map(|r| st.input_text(r));
    }
    if id.starts_with("t:") {
        return Some(app.views.tagger.tools.text(id).to_owned());
    }
    match id {
        "add-custom" => Some(st.add_field().custom.clone()),
        "add-value" => Some(st.add_field().value.clone()),
        "q-artist" => st.lookup().map(|l| l.artist.clone()),
        "q-album" => st.lookup().map(|l| l.album.clone()),
        "q-barcode" => st.lookup().map(|l| l.barcode.clone()),
        "q-catno" => st.lookup().map(|l| l.catalog_number.clone()),
        "q-relid" => st.lookup().map(|l| l.release_id.clone()),
        _ => None,
    }
}

/// The user typed into the input `id`: push its text into the editor state.
fn on_input(app: &mut AulosApp, id: &str, cx: &mut Context<AulosApp>) {
    let Some(entry) = app.views.tagger.inputs.get(id) else {
        return;
    };
    let text = entry.field.text(cx);
    let Some(want) = wanted(app, id) else { return };
    if text != want {
        // Typing in a field different from the last one starts a new undo step.
        if id.starts_with("f:") && app.views.tagger.typing.as_deref() != Some(id) {
            app.session.tagger.seal_edit();
            app.views.tagger.typing = Some(id.to_owned());
        }
        if id.starts_with("t:") {
            app.views.tagger.tools.set_text(id, &text);
        }
        let st = &mut app.session.tagger;
        if let Some(key) = id.strip_prefix("f:") {
            st.set_field_text(key, text);
        } else {
            match id {
                "add-custom" => st.set_add_custom(text),
                "add-value" => st.set_add_value(text),
                "q-artist" => st.set_query_artist(text),
                "q-album" => st.set_query_album(text),
                "q-barcode" => st.set_query_barcode(text),
                "q-catno" => st.set_query_catalog_number(text),
                "q-relid" => st.set_query_release_id(text),
                _ => {}
            }
        }
        cx.notify();
    }
    // What the state made of the text (it may normalise): the field is in step with it now.
    let now = wanted(app, id).unwrap_or(want);
    if let Some(entry) = app.views.tagger.inputs.get_mut(id) {
        entry.synced = now;
    }
}

/// The text field for `id`, following `want` (the state's value) as it changes elsewhere.
fn input(
    app: &mut AulosApp,
    window: &mut Window,
    id: &str,
    want: String,
    cx: &mut Context<AulosApp>,
) -> InputField {
    app.views.tagger.drawn.insert(id.to_owned());
    if !app.views.tagger.inputs.contains_key(id) {
        let field = InputField::new(cx);
        field.set_text(&want, cx);
        let key = id.to_owned();
        cx.subscribe(&field.state(), move |app, _, _: &TextChanged, cx| {
            on_input(app, &key, cx)
        })
        .detach();
        app.views.tagger.inputs.insert(
            id.to_owned(),
            Synced {
                field: field.clone(),
                synced: want,
            },
        );
        return field;
    }
    let entry = app
        .views
        .tagger
        .inputs
        .get_mut(id)
        .expect("checked just above");
    let field = entry.field.clone();
    let differs = field.text(cx) != want;
    if entry.synced != want {
        entry.synced = want.clone();
        if differs {
            field.set_text(&want, cx);
        }
    } else if differs && !field.is_focused(window, cx) {
        field.set_text(&want, cx);
    }
    field
}

/// Frees what the editor no longer shows: the inputs of rows the last frame did not draw, and
/// every thumbnail once the editor is empty.
fn release_stale(app: &mut AulosApp, window: &mut Window) {
    let st = &mut app.views.tagger;
    let drawn = std::mem::take(&mut st.drawn);
    st.inputs.retain(|id, _| drawn.contains(id));
    if app.session.tagger.is_empty() && !st.thumb_images.is_empty() {
        for image in st.thumb_images.drain(..) {
            window.drop_image(image).ok();
        }
        st.thumbs = ThumbCache::default();
    }
}

// ---------------------------------------------------------------- page

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    ensure_filter(app, cx);
    release_stale(app, window);
    jobs::decode_thumbs(app, cx);
    let facts = Facts::compute(&app.session.tagger);
    let handle = app
        .views
        .tagger
        .page_focus
        .get_or_insert_with(|| cx.focus_handle())
        .clone();
    if std::mem::take(&mut app.views.tagger.focus_pending) {
        window.focus(&handle, cx);
    }

    let page = div()
        .id("tagger-page")
        .track_focus(&handle)
        .size_full()
        .flex()
        .flex_col()
        .gap(dp(GAP))
        .px(dp(PAD))
        .pb(dp(12.0))
        .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
            jobs::dropped(app, paths.paths(), cx);
            cx.notify();
        }))
        .child(header(app, &facts, cx));
    let mut page = keys::install(page, cx);
    for banner in banners(app, &facts, cx) {
        page = page.child(banner);
    }
    page.child(body(app, window, &facts, cx)).into_any_element()
}

fn body(
    app: &mut AulosApp,
    window: &mut Window,
    facts: &Facts,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let content_w = (app.width - super::sidebar::width(app) - 2.0 * PAD).max(300.0);
    let editable = facts.selection_editable;
    let frame = || {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .gap(dp(GAP))
    };

    if app.compact() {
        let pane = app.views.tagger.pane;
        let entity = cx.entity();
        let switch = Segmented::new(
            "tagger-pane",
            [
                Seg::from(aulos_core::fl!("tagger-pane-files")),
                Seg::from(aulos_core::fl!("tagger-metadata-title")),
            ],
            pane,
        )
        .height(34.0)
        .on_change(move |ix, _, cx| {
            entity.update(cx, |app, cx| {
                app.views.tagger.pane = ix;
                cx.notify();
            });
        });
        let content = if pane == 0 {
            files::panel(app, facts.busy, facts.unsaved, content_w, cx).into_any_element()
        } else {
            stacked(app, window, facts, content_w, cx)
        };
        return div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(dp(GAP))
            .child(switch)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element();
    }

    // What the files table can have beside the other two columns.
    let files_room = content_w - SIDE_W - META_W_MIN - 2.0 * GAP;
    let narrow = files_room < FILES_W_MIN;
    let files_w = if narrow {
        (content_w * 0.36).clamp(220.0, 340.0)
    } else {
        (content_w * FILES_SHARE)
            .min(files_room)
            .clamp(FILES_W_MIN, FILES_W_MAX)
    };
    let files = files::panel(app, facts.busy, facts.unsaved, files_w, cx);
    if narrow {
        let rest = content_w - files_w - GAP;
        return frame()
            .child(files)
            .child(stacked(app, window, facts, rest, cx))
            .into_any_element();
    }
    let meta_w = (content_w - files_w - SIDE_W - 2.0 * GAP).max(META_W_MIN);
    let meta = center(app, window, facts, true, meta_w, cx);
    let side = side::cards(app, window, editable, SIDE_W, cx);
    frame()
        .child(files)
        .child(meta)
        .child(
            div()
                .id("tagger-side")
                .flex_none()
                .w(dp(SIDE_W))
                .h_full()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(dp(GAP))
                .children(side),
        )
        .into_any_element()
}

/// The centre column: the tab bar over the tab's content. `pinned`: it fills its parent's
/// height (the content scrolls inside); else it grows with its content.
fn center(
    app: &mut AulosApp,
    window: &mut Window,
    facts: &Facts,
    pinned: bool,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let with_match = app
        .session
        .tagger
        .lookup()
        .is_some_and(|l| l.plan.is_some());
    if !with_match && app.views.tagger.center == Center::Match {
        app.views.tagger.center = Center::Fields;
    }
    let tab = app.views.tagger.center;
    let bar = tools::tab_bar(app, with_match, cx);
    let content = match tab {
        Center::Fields => meta::card(
            app,
            window,
            facts.selection_editable,
            facts.selected_dirty,
            pinned,
            width,
            cx,
        ),
        Center::Match => matching::panel(app, pinned, width, cx),
        tool => tools::panel(app, window, tool, pinned, width, cx),
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(dp(width))
        .gap(dp(GAP))
        .when(pinned, |d| d.h_full())
        .child(div().flex_none().flex().w_full().child(bar))
        .child(if pinned {
            div().flex_1().min_h_0().child(content)
        } else {
            div().child(content)
        })
        .into_any_element()
}

/// The metadata card with the side cards under it, in one scrolling column `width` dp wide.
fn stacked(
    app: &mut AulosApp,
    window: &mut Window,
    facts: &Facts,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let editable = facts.selection_editable;
    let meta = center(app, window, facts, false, width, cx);
    let side = side::cards(app, window, editable, width, cx);
    div()
        .id("tagger-stacked")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(dp(GAP))
        .child(meta)
        .children(side)
        .into_any_element()
}

// ---------------------------------------------------------------- header & banners

fn header(app: &AulosApp, facts: &Facts, cx: &mut Context<AulosApp>) -> Div {
    let pal = app.pal;
    let st = &app.session.tagger;
    let key_set = app.session.config.config.acoustid_key().is_some();

    let scan_ui = header_scan(app, cx);
    let save_label = match st.save_progress() {
        Some((done, total)) => aulos_core::fl!("tagger-saving", done = done, total = total),
        None if facts.savable > 0 => aulos_core::fl!("tagger-ui-save-files", count = facts.savable),
        None => aulos_core::fl!("tagger-save"),
    };
    let user_key = app.session.config.acoustid_key_stored == Some(true);
    let can_submit = !facts.busy && facts.submittable > 0 && key_set && user_key;
    let submit_label = if facts.submittable > 0 {
        aulos_core::fl!("tagger-submit-count", count = facts.submittable)
    } else {
        aulos_core::fl!("tagger-submit")
    };
    let submit_tip = (!can_submit && facts.submittable > 0 && !user_key)
        .then(|| aulos_core::fl!("tagger-ui-submit-key-hover"));
    let revert_msg = if facts.selected_dirty {
        TaggerMessage::RevertSelected
    } else {
        TaggerMessage::RevertAll
    };

    // Undo, redo and save stay together at the right end; the tools wrap in the space left.
    let tools = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .map(|d| {
            if app.compact() {
                d.w_full()
            } else {
                d.flex_1()
            }
        })
        .min_w_0()
        .items_center()
        .gap(dp(8.0))
        .child(
            div()
                .flex_none()
                .mr(dp(8.0))
                .text_size(dp(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("tagger-title")),
        )
        .child(tool_icon(
            "tagger-add-files",
            Icon::FilePlus,
            aulos_core::fl!("tagger-add-files"),
            true,
            &pal,
            act(cx, TaggerMessage::AddFiles),
        ))
        .child(tool_icon(
            "tagger-add-folder",
            Icon::FolderPlus,
            aulos_core::fl!("tagger-add-folder"),
            true,
            &pal,
            act(cx, TaggerMessage::AddFolder),
        ))
        .child(tool_button(
            "tagger-lookup",
            aulos_core::fl!("tagger-lookup-title"),
            Icon::MagnifyingGlass,
            Look::Tool,
            !facts.busy && facts.has_target,
            None,
            &pal,
            act(cx, TaggerMessage::Lookup),
        ))
        .child(tool_button(
            "tagger-scan",
            aulos_core::fl!("tagger-ui-scan-button"),
            Icon::Fingerprint,
            Look::Tool,
            !facts.busy && facts.has_target && key_set,
            (!key_set).then(|| aulos_core::fl!("tagger-ui-scan-disabled-hover")),
            &pal,
            act(cx, TaggerMessage::Scan),
        ))
        .child(tool_icon(
            "tagger-add-release",
            Icon::ListPlus,
            aulos_core::fl!("tagger-add-as-release-tooltip"),
            !st.is_empty() && !facts.busy,
            &pal,
            act(cx, TaggerMessage::AddAsRelease(None)),
        ))
        .child(tool_icon(
            "tagger-reload",
            Icon::DownloadSimple,
            aulos_core::fl!("tagger-ui-reload"),
            !facts.busy && !st.is_empty(),
            &pal,
            act(cx, TaggerMessage::Reload),
        ))
        .when(st.loading() > 0, |d| {
            d.child(spinner("tagger-loading-spin", 15.0, pal.text_2))
        })
        .child(tool_button(
            "tagger-submit",
            submit_label,
            Icon::PaperPlaneTilt,
            Look::Tool,
            can_submit,
            submit_tip,
            &pal,
            act(cx, TaggerMessage::SubmitAcoustIds),
        ))
        .children(scan_ui);
    let edits = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0))
        .when(st.undoable_saves() > 0, |d| {
            d.child(tool_button(
                "tagger-undo-save",
                aulos_core::fl!("tagger-ui-undo-save"),
                Icon::ArrowCounterClockwise,
                Look::Ghost,
                !facts.busy,
                Some(aulos_core::fl!("tagger-ui-undo-save-hover")),
                &pal,
                act(cx, TaggerMessage::UndoSave),
            ))
        })
        .child(tool_button(
            "tagger-revert",
            aulos_core::fl!("tagger-revert"),
            Icon::X,
            Look::Ghost,
            !st.is_saving() && facts.unsaved > 0,
            None,
            &pal,
            act(cx, revert_msg),
        ))
        .child(tool_icon(
            "tagger-undo",
            Icon::ArrowCounterClockwise,
            aulos_core::fl!("tagger-undo"),
            st.can_undo() && !st.is_saving(),
            &pal,
            act(cx, TaggerMessage::Undo),
        ))
        .child(tool_icon(
            "tagger-redo",
            Icon::ArrowClockwise,
            aulos_core::fl!("tagger-redo"),
            st.can_redo() && !st.is_saving(),
            &pal,
            act(cx, TaggerMessage::Redo),
        ))
        .child(tool_button(
            "tagger-save",
            save_label,
            Icon::FloppyDisk,
            Look::Primary,
            !st.is_saving() && !st.is_renaming() && facts.savable > 0,
            None,
            &pal,
            act(cx, TaggerMessage::Save),
        ));
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_start()
        .gap(dp(8.0))
        .min_h(dp(32.0))
        .when(app.compact(), |d| d.flex_wrap())
        .child(tools)
        .child(edits)
}

/// The AcoustID scan progress: label, rail and a cancel control.
fn header_scan(app: &AulosApp, cx: &mut Context<AulosApp>) -> Option<Div> {
    use crate::widgets::{IconButton, progress_bar};
    let pal = app.pal;
    let scan = app.session.tagger.scan()?;
    let total = scan.files.len();
    let (label, frac, busy) = match scan.phase {
        ScanPhase::Running => (
            aulos_core::fl!("tagger-ui-scan-progress", done = scan.done, total = total),
            if total == 0 {
                0.0
            } else {
                scan.done as f32 / total as f32
            },
            false,
        ),
        ScanPhase::Resolving => (aulos_core::fl!("tagger-ui-scan-loading-release"), 0.0, true),
        ScanPhase::Done | ScanPhase::NoMatch | ScanPhase::Cancelled => return None,
    };
    let rail = if busy {
        busy_rail("tagger-scan-rail", 4.0, pal.reed, pal.track)
    } else {
        progress_bar(frac, 4.0, pal.reed, pal.track).into_any_element()
    };
    Some(
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .gap(dp(8.0))
            .child(ui::mono_text(label, 11.5, pal.text_2))
            .child(div().w(dp(120.0)).child(rail))
            .child(
                IconButton::ghost("tagger-cancel-scan", Icon::X, cx)
                    .size(24.0, 14.0)
                    .tip(aulos_core::fl!("tagger-scan-cancel"))
                    .on_click(act(cx, TaggerMessage::CancelScan)),
            ),
    )
}

fn boxed(f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Handler {
    Box::new(f)
}

fn banners(app: &AulosApp, facts: &Facts, cx: &mut Context<AulosApp>) -> Vec<Div> {
    let pal = app.pal;
    let st = &app.session.tagger;
    let mut out = Vec::new();

    if let Some(n) = st.notice() {
        let (tone, glyph) = if n.error {
            (pal.danger, Icon::WarningCircle)
        } else {
            (pal.ok, Icon::Info)
        };
        out.push(banner(
            "tagger-notice",
            tone,
            glyph,
            n.text.clone(),
            Bar::None,
            vec![(
                aulos_core::fl!("tagger-dismiss"),
                boxed(act(cx, TaggerMessage::DismissNotice)),
            )],
            &pal,
        ));
    }
    if let Some(confirm) = st.confirm() {
        let unsaved = match confirm {
            Confirm::ClearAll => facts.unsaved,
            Confirm::Remove(ids) | Confirm::Reload(ids) => ids
                .iter()
                .filter_map(|id| st.file(*id))
                .filter(|f| f.has_unsaved_edits())
                .count(),
        };
        out.push(banner(
            "tagger-confirm",
            pal.warn,
            Icon::Warning,
            aulos_core::fl!("tagger-ui-discard-banner", count = unsaved),
            Bar::None,
            vec![
                (
                    aulos_core::fl!("tagger-discard"),
                    boxed(act(cx, TaggerMessage::ConfirmDiscard)),
                ),
                (
                    aulos_core::fl!("tagger-cancel"),
                    boxed(act(cx, TaggerMessage::CancelDiscard)),
                ),
            ],
            &pal,
        ));
    }
    if st.loading() > 0 {
        out.push(banner(
            "tagger-loading-banner",
            pal.reed,
            Icon::FilePlus,
            aulos_core::fl!("tagger-loading", count = st.loading()),
            Bar::Busy,
            vec![(
                aulos_core::fl!("tagger-cancel"),
                boxed(act(cx, TaggerMessage::CancelLoad)),
            )],
            &pal,
        ));
    }
    let conflicts = st.conflict_count();
    if conflicts > 0 && !st.is_saving() {
        out.push(banner(
            "tagger-conflicts",
            pal.warn,
            Icon::Warning,
            aulos_core::fl!("tagger-ui-conflict-banner", count = conflicts),
            Bar::None,
            vec![
                (
                    aulos_core::fl!("tagger-ui-overwrite"),
                    boxed(act(cx, TaggerMessage::SaveOverwrite)),
                ),
                (
                    aulos_core::fl!("tagger-ui-reload"),
                    boxed(act(cx, TaggerMessage::Reload)),
                ),
            ],
            &pal,
        ));
    }
    // Selected files whose Album artist differs from the selection's majority.
    let selected = st.selected_files();
    if selected.len() > 1 {
        let artist = |f: &TagFile| f.edited.get(tag_keys::ALBUMARTIST).unwrap_or("").to_owned();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for f in &selected {
            *counts.entry(artist(f)).or_default() += 1;
        }
        if let Some((major, _)) = counts
            .iter()
            .max_by_key(|(k, n)| (**n, std::cmp::Reverse((*k).clone())))
        {
            let odd: Vec<FileId> = selected
                .iter()
                .filter(|f| artist(f) != *major)
                .map(|f| f.id)
                .collect();
            if !odd.is_empty() {
                out.push(banner(
                    "tagger-mismatch",
                    pal.warn,
                    Icon::Warning,
                    aulos_core::fl!("tagger-ui-album-artist-mismatch", count = odd.len()),
                    Bar::None,
                    vec![(
                        aulos_core::fl!("tagger-ui-show-files"),
                        boxed(cx.listener(move |app, _, _, cx| {
                            send(app, TaggerMessage::SelectFile(odd[0]), cx);
                            for id in &odd[1..] {
                                send(app, TaggerMessage::ToggleFile(*id), cx);
                            }
                        })),
                    )],
                    &pal,
                ));
            }
        }
    }
    let key_set = app.session.config.config.acoustid_key().is_some();
    let key_banner = if !key_set && !st.is_empty() {
        Some(aulos_core::fl!("tagger-ui-key-missing-banner"))
    } else if app.session.config.acoustid_key_stored == Some(false) && facts.submittable > 0 {
        Some(aulos_core::fl!("tagger-ui-user-key-missing-banner"))
    } else {
        None
    };
    if let Some(text) = key_banner {
        out.push(banner(
            "tagger-key",
            pal.warn,
            Icon::Warning,
            text,
            Bar::None,
            vec![(
                aulos_core::fl!("tagger-open-settings"),
                boxed(act(cx, TaggerMessage::OpenSettings)),
            )],
            &pal,
        ));
    }
    if let Some(scan) = st.scan() {
        let total = scan.files.len();
        let failures = scan.failures.len();
        match scan.phase {
            ScanPhase::Running => {}
            ScanPhase::Resolving => out.push(banner(
                "tagger-scan-resolving",
                pal.reed,
                Icon::Fingerprint,
                aulos_core::fl!("tagger-ui-scan-identified", count = scan.identified),
                Bar::Busy,
                vec![(
                    aulos_core::fl!("tagger-scan-cancel"),
                    boxed(act(cx, TaggerMessage::CancelScan)),
                )],
                &pal,
            )),
            ScanPhase::NoMatch => out.push(banner(
                "tagger-scan-nomatch",
                pal.warn,
                Icon::Warning,
                aulos_core::fl!(
                    "tagger-scan-no-match",
                    identified = scan.identified,
                    total = total
                ),
                Bar::None,
                Vec::new(),
                &pal,
            )),
            ScanPhase::Done | ScanPhase::Cancelled => {
                if failures > 0 {
                    out.push(banner(
                        "tagger-scan-failures",
                        pal.warn,
                        Icon::Warning,
                        aulos_core::fl!("tagger-scan-failures", count = failures),
                        Bar::None,
                        Vec::new(),
                        &pal,
                    ));
                }
            }
        }
    }
    if st.is_submitting() {
        out.push(banner(
            "tagger-submitting",
            pal.reed,
            Icon::PaperPlaneTilt,
            aulos_core::fl!("tagger-submitting"),
            Bar::Busy,
            vec![(
                aulos_core::fl!("tagger-cancel"),
                boxed(act(cx, TaggerMessage::CancelSubmit)),
            )],
            &pal,
        ));
    }
    if let Some((done, total)) = st.save_progress() {
        let frac = if total == 0 {
            0.0
        } else {
            done as f32 / total as f32
        };
        out.push(banner(
            "tagger-save-progress",
            pal.reed,
            Icon::FloppyDisk,
            aulos_core::fl!("tagger-saving", done = done, total = total),
            Bar::Fraction(frac),
            vec![(
                aulos_core::fl!("tagger-cancel"),
                boxed(act(cx, TaggerMessage::CancelSave)),
            )],
            &pal,
        ));
    }
    out
}
