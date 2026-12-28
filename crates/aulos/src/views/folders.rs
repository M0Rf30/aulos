//! The folders page: browse the library by on-disk (or on-provider) directory structure — a
//! folder tree on the left, the open folder's subfolders and tracks on the right.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use aulos_core::library::Track;
use aulos_core::library::folder_tree::{FolderState, FolderTree};
use aulos_core::session::QueuePlacement;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Role, ScrollStrategy, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div,
    relative, uniform_list,
};

use super::PageKey;
use crate::app::AulosApp;
use crate::theme::{FiguresExt, dp, font_mono, radius};
use crate::widgets::{
    Columns, ControlExt, EmptyState, HEADER_HEIGHT, Icon, Phone, Pill, PillKind, TrackAt,
    TrackHeader, current_key, icon, picked, row_click, row_height, selection_bar, skeleton,
    track_row,
};

const TREE_ROW_H: f32 = 28.0;
/// How many breadcrumb segments are shown before the middle is elided.
const MAX_CRUMBS: usize = 4;

#[derive(Default)]
pub struct State {
    folder: FolderState,
    /// Directories opened in the tree.
    expanded: HashSet<PathBuf>,
    /// Bumped whenever `expanded` changes, to invalidate `rows`.
    expand_version: u64,
    rows: Vec<TreeRow>,
    rows_key: Option<(u64, PathBuf, u64)>,
    tree_scroll: UniformListScrollHandle,
    list_scroll: UniformListScrollHandle,
}

/// One visible row of the folder tree.
#[derive(Clone)]
struct TreeRow {
    dir: PathBuf,
    depth: usize,
    expandable: bool,
    open: bool,
    count: usize,
}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

/// The folder's own name; the library root has none.
fn dir_label(dir: &Path) -> String {
    match dir.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None if dir.as_os_str().is_empty() => aulos_core::fl!("folders-root"),
        None => dir.to_string_lossy().into_owned(),
    }
}

fn flatten(
    tree: &FolderTree,
    dir: &Path,
    depth: usize,
    expanded: &HashSet<PathBuf>,
    out: &mut Vec<TreeRow>,
) {
    let children = tree.child_dirs(dir);
    let open = !children.is_empty() && (depth == 0 || expanded.contains(dir));
    out.push(TreeRow {
        dir: dir.to_path_buf(),
        depth,
        expandable: !children.is_empty(),
        open,
        count: tree.track_count_in(dir, true),
    });
    if open {
        for child in children {
            flatten(tree, child, depth + 1, expanded, out);
        }
    }
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let generation = app.session.library.generation();
    if app.session.library.folder_tree_gen != Some(generation) {
        let tree = FolderTree::build(&app.session.library.tracks);
        let state = &mut app.views.folders;
        // Stay in the open folder, or its nearest ancestor that survived.
        let previous = state.folder.current().to_path_buf();
        state.folder.set_tree(tree);
        if let Some(dir) = previous
            .ancestors()
            .find(|dir| state.folder.tree().contains(dir))
        {
            state.folder.open(dir.to_path_buf());
        }
        state
            .expanded
            .retain(|dir| state.folder.tree().contains(dir));
        state.expand_version += 1;
        app.session.library.folder_tree_gen = Some(generation);
    }
    let pal = app.pal;
    let pad = app.page_pad();
    let has_tracks = !app.session.library.tracks.is_empty();
    let title = div()
        .flex_none()
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(if app.compact() { 4.0 } else { 14.0 }))
        .text_size(dp(26.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(pal.text)
        // The Library chip names the page on a phone.
        .children((!app.compact()).then(|| aulos_core::fl!("folders")));
    let body: AnyElement = if !has_tracks {
        if app.session.library.scanning {
            loading(app, cx)
        } else {
            EmptyState::new(
                Icon::FolderSimple,
                aulos_core::fl!("folders-empty-title"),
                aulos_core::fl!("folders-empty-body"),
            )
            .into_any_element()
        }
    } else {
        content(app, cx)
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(title)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

fn tree_width(app: &AulosApp) -> f32 {
    if app.compact() {
        0.0
    } else if app.narrow() {
        220.0
    } else {
        260.0
    }
}

fn content(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let current = app.views.folders.folder.effective_current();
    let base = app.views.folders.folder.base();
    let crumbs = app.views.folders.folder.visible_breadcrumbs();

    let key = (
        app.session.library.generation(),
        base.clone(),
        app.views.folders.expand_version,
    );
    if app.views.folders.rows_key.as_ref() != Some(&key) {
        let state = &mut app.views.folders;
        let mut rows = Vec::new();
        flatten(state.folder.tree(), &base, 0, &state.expanded, &mut rows);
        state.rows = rows;
        state.rows_key = Some(key);
    }

    let compact = app.compact();
    let actions = folder_actions(cx);
    let bar = if compact {
        div()
            .flex()
            .flex_col()
            .gap(dp(8.0))
            .child(breadcrumbs(app, &crumbs, cx))
            .child(actions)
    } else {
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(breadcrumbs(app, &crumbs, cx))
            .child(actions)
    };

    let tree_w = tree_width(app);
    let mut split = div()
        .flex()
        .flex_row()
        .gap(dp(16.0))
        .flex_1()
        .min_h_0()
        .px(dp(pad))
        .pb(dp(24.0));
    if tree_w > 0.0 {
        split = split.child(tree_panel(app, &current, tree_w, cx));
    }
    split = split.child(
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(listing(app, &current, cx)),
    );

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(div().flex_none().px(dp(pad)).pb(dp(14.0)).child(bar))
        .child(split)
        .into_any_element()
}

/// "Play folder" and "Add to queue".
fn folder_actions(cx: &mut Context<AulosApp>) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .gap(dp(8.0))
        .child(
            Pill::new(
                "folder-play",
                aulos_core::fl!("play-folder"),
                PillKind::Primary,
            )
            .icon(Icon::Play)
            .height(30.0)
            .on_click(cx.listener(|app, _, _, cx| {
                let tracks = folder_tracks(app);
                if !tracks.is_empty() {
                    let update = app.session.play_tracks(tracks, 0);
                    app.run(update, cx);
                }
            })),
        )
        .child(
            Pill::new(
                "folder-queue",
                aulos_core::fl!("queue-add"),
                PillKind::Secondary,
            )
            .icon(Icon::ListPlus)
            .height(30.0)
            .on_click(cx.listener(|app, _, _, cx| {
                let tracks = folder_tracks(app);
                if !tracks.is_empty() {
                    let update = app.session.queue_tracks(tracks, QueuePlacement::End);
                    app.run(update, cx);
                }
            })),
        )
        .into_any_element()
}

/// A 28 dp breadcrumb segment; `active` marks the open folder (last one).
fn crumb(
    app: &AulosApp,
    id: impl Into<gpui::ElementId>,
    label: String,
    glyph: Option<Icon>,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    let pal = app.pal;
    let color = if active { pal.text } else { pal.text_2 };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .gap(dp(6.0))
        .h(dp(28.0))
        .px(dp(8.0))
        .rounded(dp(radius::SM))
        .text_size(dp(13.0))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(color)
        .map(|d| {
            if active {
                d.bg(pal.surface_sel)
            } else {
                d.cursor_pointer().hover_style(move |s| s.bg(pal.hover))
            }
        })
        .children(glyph.map(|g| icon(g, 14.0, false, color)))
        .child(label)
}

fn chevron(app: &AulosApp) -> AnyElement {
    div()
        .flex_none()
        .h(dp(28.0))
        .flex()
        .items_center()
        .child(icon(Icon::CaretRight, 11.0, false, app.pal.text_4))
        .into_any_element()
}

fn breadcrumbs(
    app: &AulosApp,
    crumbs: &[(PathBuf, String)],
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let last = crumbs.len().saturating_sub(1);
    // Long paths keep the first segment, an ellipsis and the last two.
    let hidden = if crumbs.len() > MAX_CRUMBS {
        1..crumbs.len() - 2
    } else {
        0..0
    };
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(4.0))
        .min_w_0();
    for (i, (dir, label)) in crumbs.iter().enumerate() {
        if hidden.contains(&i) {
            if i == hidden.start {
                row = row
                    .child(chevron(app))
                    .child(crumb(app, "crumb-ellipsis", "…".into(), None, false).cursor_default());
            }
            continue;
        }
        if i > 0 {
            row = row.child(chevron(app));
        }
        let glyph = (i == 0).then_some(Icon::House);
        let open = dir.clone();
        let mut c = crumb(app, ("crumb", i), label.clone(), glyph, i == last);
        if i != last {
            c = c
                .control(&app.pal, Role::Link)
                .aria_label(label.clone())
                .on_click(cx.listener(move |app, _, _, cx| {
                    open_dir(app, open.clone());
                    cx.notify();
                }));
        }
        row = row.child(c);
    }
    row.into_any_element()
}

fn panel(app: &AulosApp) -> gpui::Div {
    let pal = app.pal;
    div()
        .rounded(dp(10.0))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
}

fn tree_panel(
    app: &mut AulosApp,
    current: &Path,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let count = app.views.folders.rows.len();
    let current = current.to_path_buf();
    let list = uniform_list(
        "folders-tree",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            let rows: Vec<TreeRow> = app.views.folders.rows[range.clone()].to_vec();
            range
                .zip(rows)
                .map(|(i, row)| tree_row(app, cx, i, &row, row.dir == current))
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.folders.tree_scroll)
    .size_full();
    panel(app)
        .flex_none()
        .w(dp(width))
        .h_full()
        .p(dp(9.0))
        .child(list)
        .into_any_element()
}

fn tree_row(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    row: &TreeRow,
    selected: bool,
) -> AnyElement {
    let pal = app.pal;
    let icon_color = if selected { pal.text } else { pal.text_2 };
    let open_dir_path = row.dir.clone();
    let toggle_path = row.dir.clone();
    let caret = if row.expandable {
        let glyph = if row.open {
            Icon::CaretDown
        } else {
            Icon::CaretRight
        };
        let mut c = div()
            .id(("tree-caret", i))
            .flex_none()
            .w(dp(18.0))
            .h(dp(TREE_ROW_H))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(glyph, 11.0, false, pal.text_4));
        if row.depth > 0 {
            c = c
                .control(&pal, Role::Button)
                .aria_label(dir_label(&row.dir))
                .aria_expanded(row.open)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    let s = &mut app.views.folders;
                    if !s.expanded.remove(&toggle_path) {
                        s.expanded.insert(toggle_path.clone());
                    }
                    s.expand_version += 1;
                    cx.notify();
                }));
        }
        c
    } else {
        div().id(("tree-caret", i)).flex_none().w(dp(18.0))
    };
    let glyph = if row.depth == 0 {
        Icon::HardDrives
    } else if row.open {
        Icon::FolderOpen
    } else {
        Icon::FolderSimple
    };
    div()
        .id(("tree-row", i))
        .control(&pal, Role::TreeItem)
        .aria_label(dir_label(&row.dir))
        .aria_selected(selected)
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .w_full()
        .h(dp(TREE_ROW_H))
        .pl(dp(8.0 + row.depth as f32 * 16.0))
        .pr(dp(8.0))
        .gap(dp(8.0))
        .rounded(dp(radius::XS))
        .cursor_pointer()
        .map(|d| {
            if selected {
                d.bg(pal.surface_sel)
            } else {
                d.hover_style(move |s| s.bg(pal.hover))
            }
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            open_dir(app, open_dir_path.clone());
            cx.notify();
        }))
        .child(caret)
        .child(icon(glyph, 15.0, selected, icon_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(13.0))
                .text_color(if selected { pal.text } else { pal.text_15 })
                .child(dir_label(&row.dir)),
        )
        .child(
            div()
                .flex_none()
                .font_family(font_mono())
                .text_size(dp(10.5))
                .text_color(pal.text_4)
                .child(row.count.to_string()),
        )
        .into_any_element()
}

/// One listing entry: a subfolder or one of the folder's own tracks.
fn listing(app: &mut AulosApp, current: &Path, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let tree = app.views.folders.folder.tree();
    let dirs: Vec<PathBuf> = tree.child_dirs(current).to_vec();
    let direct: Vec<usize> = tree.direct_tracks(current).to_vec();
    if dirs.is_empty() && direct.is_empty() {
        return EmptyState::new(
            Icon::FolderOpen,
            aulos_core::fl!("folder-empty"),
            aulos_core::fl!("folder-empty-hint"),
        )
        .into_any_element();
    }
    let cols = Columns {
        artist: false,
        album: !app.compact(),
        quality: !app.compact(),
        rating: !app.narrow(),
        phone: Phone::Cover,
    };
    let height = row_height(app.compact());
    let total = dirs.len() + direct.len();
    let header = TrackHeader::new(cols, aulos_core::fl!("songs-column-number"), pal);
    let direct: Rc<[usize]> = direct.into();
    let at: TrackAt = {
        let direct = direct.clone();
        Rc::new(move |app, n| {
            let real = *direct.get(n)?;
            app.session.library.tracks.get(real).cloned()
        })
    };
    let list = uniform_list(
        "folders-list",
        total,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            let current = current_key(app);
            range
                .filter_map(|i| {
                    if i < dirs.len() {
                        return Some(dir_row(app, cx, i, &dirs[i], height));
                    }
                    let n = i - dirs.len();
                    let real = direct[n];
                    let track = app.session.library.tracks.get(real)?.clone();
                    let is_current = current.as_deref().is_some_and(|k| track.has_key(k));
                    let is_selected = picked(app, &track);
                    Some(
                        track_row(
                            app,
                            cx,
                            ("folder-track", i),
                            &track,
                            (n + 1).to_string(),
                            cols,
                            height,
                            is_current,
                            is_selected,
                            Some(n),
                            row_click(n, track.clone(), at.clone(), move |app, cx| {
                                play_direct(app, real, cx);
                            }),
                        )
                        .into_any_element(),
                    )
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.folders.list_scroll)
    .flex_1();
    div()
        .size_full()
        .flex()
        .flex_col()
        .children(selection_bar(app, cx))
        .children((!app.compact()).then_some(header))
        .child(list)
        .into_any_element()
}

fn dir_row(
    app: &AulosApp,
    cx: &mut Context<AulosApp>,
    i: usize,
    dir: &Path,
    height: f32,
) -> AnyElement {
    let pal = app.pal;
    let compact = app.compact();
    let count = app.views.folders.folder.tree().track_count_in(dir, true);
    let open = dir.to_path_buf();
    div()
        .id(("folder-dir", i))
        .control(&pal, Role::Button)
        .aria_label(dir_label(dir))
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .w_full()
        .h(dp(height))
        .pl(dp(16.0))
        .pr(dp(10.0))
        .gap(dp(14.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .on_click(cx.listener(move |app, _, _, cx| {
            open_dir(app, open.clone());
            cx.notify();
        }))
        .child(icon(
            Icon::FolderSimple,
            if compact { 22.0 } else { 16.0 },
            true,
            pal.text_2,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(if compact { 16.0 } else { 13.0 }))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text)
                .child(dir_label(dir)),
        )
        .child(
            div()
                .flex_none()
                .figures(compact)
                .text_size(dp(if compact { 13.0 } else { 11.5 }))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("folders-song-count", count = count)),
        )
        .into_any_element()
}

/// Skeleton panels while the first scan has not produced any track yet.
fn loading(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let tree_w = tree_width(app);
    let mut tree = panel(app)
        .flex_none()
        .w(dp(tree_w))
        .h_full()
        .p(dp(9.0))
        .flex()
        .flex_col();
    for i in 0..12_u32 {
        let indent = if i % 3 == 0 { 0.0 } else { 16.0 };
        tree = tree.child(
            div()
                .h(dp(29.0))
                .flex_none()
                .flex()
                .items_center()
                .pl(dp(8.0 + indent))
                .child(
                    div()
                        .w(relative(if i % 2 == 0 { 0.7 } else { 0.5 }))
                        .child(skeleton(("fold-sk-t", i), None, 14.0, cx)),
                ),
        );
    }
    let height = row_height(app.compact());
    let mut list = div().flex_1().min_w_0().flex().flex_col().child(
        div()
            .h(dp(HEADER_HEIGHT))
            .border_b_1()
            .border_color(pal.stroke),
    );
    for i in 0..12_u32 {
        list = list.child(
            div()
                .h(dp(height))
                .flex()
                .items_center()
                .pl(dp(50.0))
                .child(
                    div()
                        .w(relative(0.4))
                        .child(skeleton(("fold-sk-r", i), None, 14.0, cx)),
                ),
        );
    }
    let mut split = div()
        .size_full()
        .flex()
        .flex_row()
        .gap(dp(16.0))
        .px(dp(pad))
        .pb(dp(24.0));
    if tree_w > 0.0 {
        split = split.child(tree);
    }
    split.child(list).into_any_element()
}

/// Navigates to `dir` and reveals it (and its ancestors) in the tree.
fn open_dir(app: &mut AulosApp, dir: PathBuf) {
    app.views.selection.clear();
    let s = &mut app.views.folders;
    let base = s.folder.base();
    let mut cursor = Some(dir.as_path());
    while let Some(d) = cursor {
        if d == base || d.as_os_str().is_empty() {
            break;
        }
        s.expanded.insert(d.to_path_buf());
        cursor = d.parent();
    }
    s.expand_version += 1;
    s.folder.open(dir);
    // The list's offset belongs to the folder just left.
    s.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
}

/// Whether a folder below the one browsing starts in is open.
pub(super) fn can_step_back(app: &AulosApp) -> bool {
    let folder = &app.views.folders.folder;
    folder.effective_current() != folder.base()
}

/// Goes up one folder; false at the top.
pub(super) fn step_back(app: &mut AulosApp) -> bool {
    let crumbs = app.views.folders.folder.visible_breadcrumbs();
    let Some((parent, _)) = crumbs.iter().rev().nth(1) else {
        return false;
    };
    open_dir(app, parent.clone());
    true
}

/// The open folder's own tracks, in list order (`Ctrl+A`).
pub(super) fn shown_rows(app: &AulosApp) -> Vec<Arc<Track>> {
    let folder = &app.views.folders.folder;
    folder
        .tree()
        .direct_tracks(&folder.effective_current())
        .iter()
        .filter_map(|&i| app.session.library.tracks.get(i).cloned())
        .collect()
}

/// Plays library track `index` from the open folder's own tracks.
fn play_direct(app: &mut AulosApp, index: usize, cx: &mut Context<AulosApp>) {
    let folder = &app.views.folders.folder;
    let dir = folder.effective_current();
    let direct = folder.tree().direct_tracks(&dir);
    let tracks: Vec<Track> = direct
        .iter()
        .filter_map(|&i| app.session.library.tracks.get(i).map(|t| Track::clone(t)))
        .collect();
    if let Some(position) = direct.iter().position(|&i| i == index) {
        let update = app.session.play_tracks(tracks, position);
        app.run(update, cx);
    }
}

/// Every track under the open folder, recursively, in path order.
fn folder_tracks(app: &AulosApp) -> Vec<Track> {
    let folder = &app.views.folders.folder;
    let dir = folder.effective_current();
    folder
        .tree()
        .tracks_in(&dir, true)
        .into_iter()
        .filter_map(|i| app.session.library.tracks.get(i).map(|t| Track::clone(t)))
        .collect()
}

pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>) {
    let dir = app.views.folders.folder.effective_current();
    let direct: Vec<usize> = app.views.folders.folder.tree().direct_tracks(&dir).to_vec();
    if direct.is_empty() {
        return;
    }
    let dirs = app.views.folders.folder.tree().child_dirs(&dir).len();
    let lib = &app.session.library;
    let at = app.views.selection.cursor_in(&direct, |&i, k| {
        lib.tracks.get(i).is_some_and(|t| t.has_key(k))
    });
    let target = match key {
        PageKey::Down => at.map_or(0, |i| (i + 1).min(direct.len() - 1)),
        PageKey::Up => at.map_or(0, |i| i.saturating_sub(1)),
        PageKey::Confirm => {
            if let Some(i) = at {
                play_direct(app, direct[i], cx);
            }
            return;
        }
    };
    if let Some(track) = app.session.library.tracks.get(direct[target]) {
        app.views.selection.move_to(target, track.clone());
    }
    app.views
        .folders
        .list_scroll
        .scroll_to_item(dirs + target, ScrollStrategy::Nearest);
    cx.notify();
}
