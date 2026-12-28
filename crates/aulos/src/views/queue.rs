//! The queue sheet (port of `crates/aulos/src/views/queue.rs`): the playing track, the upcoming
//! rows grouped by what queued them (drag to reorder, click to jump, × to remove), "Clear" in
//! the header and "Save as playlist" in the footer.

use std::hash::{Hash, Hasher};
use std::rc::Rc;

use aulos_core::format::format_duration_coarse;
use aulos_core::player::queue::{QueueGroup, QueueOrigin};
use aulos_core::session::playlist_track_id;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ColorExt, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment,
    ListState, MouseButton, ParentElement, Pixels, Point, Role, StatefulInteractiveElement, Styled,
    Window, div, list, px,
};

use super::chrome::Tween;
use super::menus;
use super::now_bar::page_link;
use crate::app::AulosApp;
use crate::overlay::MenuAnchor;
use crate::theme::{dp, radius};
use crate::toast::ToastAction;
use crate::widgets::gesture::{self, Axis, PanPhase, Swipe};
use crate::widgets::{
    Columns, EmptyState, Icon, Pill, PillKind, TouchReorder, TrackRow, auto_scroll, cover,
    drop_target, icon, reorderable, tip,
};

const FOOTER_H: f32 = 52.0;
const NOW_H: f32 = 56.0;
const ROW_H: f32 = 46.0;
/// The row on touch layouts: a comfortable finger target.
const TOUCH_ROW_H: f32 = 56.0;
/// A sideways drag this far (dp) removes the row on release.
const REMOVE_DIST: f32 = 110.0;
/// Height of a group heading (`PLAYING NEXT`, `FROM <ALBUM>`…).
const GROUP_H: f32 = 28.0;
/// The list name of a queue row's drag (so a playlist row dropped here is not a reorder).
const DRAG_LIST: &str = "queue";

/// UI-only state of the sheet: the list's scroll state and the shape it was built for.
pub struct State {
    list: ListState,
    sig: u64,
    /// Touch reordering through the rows' grips.
    reorder: TouchReorder,
    /// The row being swiped away (queue index) and how far (dp) it is drawn from its place.
    swipe: Option<usize>,
    swipe_x: Tween,
}

impl Default for State {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            sig: 0,
            reorder: TouchReorder::default(),
            swipe: None,
            swipe_x: Tween::new(0.0, true),
        }
    }
}

impl AulosApp {
    /// Takes the upcoming row `index` (or, without one, every upcoming row) out of the queue,
    /// with a toast that puts it back.
    fn drop_from_queue(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let (update, message) = match index {
            Some(index) => (
                self.session.queue_remove(index),
                aulos_core::fl!("queue-removed-toast"),
            ),
            None => (
                self.session.queue_clear(),
                aulos_core::fl!("queue-cleared-toast"),
            ),
        };
        self.run(update, cx);
        if self.session.can_undo_queue() {
            let undo = Some(ToastAction::UndoQueue);
            self.toast_rich(Icon::Trash, message, "", "", undo, cx);
        }
    }

    /// A sideways drag on an upcoming row: it follows the finger, and past [`REMOVE_DIST`] (or a
    /// quick flick) letting go removes it; otherwise it slides back.
    fn swipe_queue_row(&mut self, abs: usize, update: &gesture::PanUpdate, cx: &mut Context<Self>) {
        let settle = self.settle_secs();
        let state = &mut self.views.queue;
        match update.phase {
            PanPhase::Started | PanPhase::Moved => {
                state.swipe = Some(abs);
                state.swipe_x.set(update.total.x, 0.0);
            }
            PanPhase::Ended(release) => {
                let flick = matches!(release.swipe(), Some(Swipe::Left | Swipe::Right))
                    && release.total.x.abs() >= 72.0;
                if release.total.x.abs() >= REMOVE_DIST || flick {
                    state.swipe = None;
                    state.swipe_x.set(0.0, 0.0);
                    self.drop_from_queue(Some(abs), cx);
                } else {
                    state.swipe_x.set(0.0, settle);
                }
            }
            PanPhase::Cancelled => state.swipe_x.set(0.0, settle),
        }
        cx.notify();
    }
}

/// What the list shows, derived from the player once per frame.
struct Plan {
    has_now: bool,
    up_start: usize,
    groups: Vec<QueueGroup>,
    context_label: Option<String>,
}

impl Plan {
    /// Rows of the list: the playing track (heading and row) and then, per group, a heading
    /// and its rows; one row for "nothing next" when there are none.
    fn items(&self) -> usize {
        let head = if self.has_now { 2 } else { 0 };
        let body = if self.groups.is_empty() {
            1
        } else {
            self.groups.iter().map(|g| 1 + g.len).sum()
        };
        head + body
    }

    fn signature(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.has_now.hash(&mut h);
        self.up_start.hash(&mut h);
        for g in &self.groups {
            (g.origin as u8, g.start, g.len, g.wrapped).hash(&mut h);
        }
        self.context_label.hash(&mut h);
        h.finish()
    }
}

enum Item {
    NowLabel,
    Now,
    Heading(usize),
    Up(usize),
    NothingNext,
}

impl Plan {
    fn item(&self, mut ix: usize) -> Item {
        if self.has_now {
            match ix {
                0 => return Item::NowLabel,
                1 => return Item::Now,
                _ => ix -= 2,
            }
        }
        if self.groups.is_empty() {
            return Item::NothingNext;
        }
        for (n, group) in self.groups.iter().enumerate() {
            if ix == 0 {
                return Item::Heading(n);
            }
            ix -= 1;
            if ix < group.len {
                return Item::Up(group.start + ix);
            }
            ix -= group.len;
        }
        Item::NothingNext
    }
}

/// Heading of a run of upcoming rows: `PLAYING NEXT`, `FROM <ALBUM> · 9 LEFT`
/// (`UP NEXT` when the queue was not started from a single album), `ADDED TO QUEUE`, or
/// `REPEATING` for the start of the queue that plays again under repeat-all.
fn group_title(group: &QueueGroup, context_label: Option<&str>) -> String {
    if group.wrapped {
        return aulos_core::fl!("queue-group-repeating");
    }
    match (group.origin, context_label) {
        (QueueOrigin::PlayNext, _) => aulos_core::fl!("queue-group-playing-next"),
        (QueueOrigin::Added, _) => aulos_core::fl!("queue-group-added"),
        (QueueOrigin::Context, Some(album)) => aulos_core::fl!(
            "queue-group-from-album",
            album = album.to_uppercase(),
            count = group.len
        ),
        (QueueOrigin::Context, None) => aulos_core::fl!("queue-group-up-next"),
    }
}

/// The whole sheet body, header included.
pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let player = app.session.playback.player.as_ref();
    let queue = player.map_or(&[][..], |p| p.queue());
    let idx = player.map_or(0, |p| p.queue_index());
    let has_now = idx < queue.len();
    let up_start = if has_now { idx + 1 } else { 0 };
    let total: u64 = queue.iter().map(|t| t.duration.as_secs()).sum();
    let meta = if queue.is_empty() {
        aulos_core::fl!("queue-empty-meta")
    } else {
        format!("{} · {}", queue.len(), format_duration_coarse(total))
    };
    let empty = queue.is_empty();
    let plan = Rc::new(Plan {
        has_now,
        up_start,
        groups: player.map_or_else(Vec::new, |p| p.queue_groups()),
        context_label: player.and_then(|p| p.queue_context_label().map(str::to_owned)),
    });

    let clear = Pill::new(
        "queue-clear",
        aulos_core::fl!("queue-clear"),
        PillKind::Ghost,
    )
    .height(28.0)
    .enabled(!plan.groups.is_empty())
    .on_click(cx.listener(|app, _, _, cx| app.drop_from_queue(None, cx)))
    .into_any_element();
    let header = super::chrome::sheet_header(
        aulos_core::fl!("queue-title"),
        Some(meta),
        vec![clear],
        &pal,
        cx,
    );

    let hairline = || div().flex_none().h(dp(1.0)).bg(pal.stroke);
    let mut sheet = div()
        .id("queue-sheet")
        .flex()
        .flex_col()
        .size_full()
        .on_drag_over::<crate::widgets::TrackDrag>(move |s, _, _, _| s.bg(pal.surface_sel))
        .on_drop(cx.listener(|app, drag: &crate::widgets::TrackDrag, _, cx| {
            menus::drop_on_queue(app, drag, cx);
        }))
        .child(header)
        .child(hairline());

    if empty {
        return sheet
            .child(div().flex_1().min_h_0().child(EmptyState::new(
                Icon::ListPlus,
                aulos_core::fl!("queue-empty-title"),
                aulos_core::fl!("queue-empty-hint"),
            )))
            .into_any_element();
    }

    // The list is virtualised: the rows have fixed heights, but a change of shape (a group
    // appearing, the playing track leaving) moves which index is a heading.
    let count = plan.items();
    let sig = plan.signature();
    let state = &mut app.views.queue;
    if state.sig != sig || state.list.item_count() != count {
        state.sig = sig;
        state.list.splice(0..state.list.item_count(), count);
    }
    let rows = {
        let plan = plan.clone();
        list(
            state.list.clone(),
            cx.processor(move |app, ix: usize, _window, cx| item(app, &plan, ix, cx)),
        )
        .size_full()
    };
    let scroller = state.list.clone();
    if state.swipe_x.active() {
        window.request_animation_frame();
    } else if state.swipe.is_some() && state.swipe_x.value() == 0.0 {
        state.swipe = None;
    }
    let reorder = state.reorder.clone();
    reorder.begin_frame();
    reorder.tick(window, |distance| scroller.scroll_by(distance));
    let scroller = state.list.clone();
    sheet = sheet.child(
        auto_scroll(
            div()
                .id("queue-rows")
                .relative()
                .flex_1()
                .min_h_0()
                .pt(dp(8.0))
                .child(reorder.viewport_probe()),
            DRAG_LIST,
            scroller,
            cx,
        )
        .child(rows),
    );

    sheet
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .h(dp(FOOTER_H))
                .px(dp(16.0))
                .border_t_1()
                .border_color(pal.stroke)
                .child(
                    Pill::new(
                        "queue-save",
                        aulos_core::fl!("queue-save-as-playlist"),
                        PillKind::Secondary,
                    )
                    .icon(Icon::Playlist)
                    .height(30.0)
                    .on_click(cx.listener(|app, _, window, cx| save(app, window, cx))),
                ),
        )
        .into_any_element()
}

/// "Save as playlist": asks for a name and creates the playlist from the whole queue.
fn save(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    let uris: Vec<String> = app
        .session
        .playback
        .player
        .as_ref()
        .map(|p| p.queue().iter().map(|t| playlist_track_id(t)).collect())
        .unwrap_or_default();
    app.prompt(
        aulos_core::fl!("queue-save-title"),
        aulos_core::fl!("queue-save-name"),
        aulos_core::fl!("queue-save-hint"),
        aulos_core::fl!("queue-save-submit"),
        move |app, name, _, cx| menus::save_as_playlist(app, name, uris, cx),
        window,
        cx,
    );
}

fn item(app: &mut AulosApp, plan: &Plan, ix: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    match plan.item(ix) {
        Item::NowLabel => label(app, aulos_core::fl!("queue-group-now-playing")),
        Item::Now => now_row(app, cx),
        Item::Heading(n) => {
            let group = &plan.groups[n];
            label(app, group_title(group, plan.context_label.as_deref()))
        }
        Item::Up(abs) => up_row(app, abs, cx),
        Item::NothingNext => div()
            .h(dp(220.0))
            .child(EmptyState::new(
                Icon::ArrowBendDownRight,
                aulos_core::fl!("queue-nothing-next-title"),
                aulos_core::fl!("queue-nothing-next-hint"),
            ))
            .into_any_element(),
    }
}

/// A group heading on its own row.
fn label(app: &AulosApp, text: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .h(dp(GROUP_H))
        .px(dp(14.0))
        .text_size(dp(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(app.pal.text_3)
        .child(text)
        .into_any_element()
}

/// The playing track: tinted panel, cover, title and artist, and a static equaliser glyph.
fn now_row(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let (pal, accent) = (app.pal, app.accent);
    let Some(track) = app
        .session
        .playback
        .player
        .as_ref()
        .and_then(|p| p.queue().get(p.queue_index()))
        .cloned()
    else {
        return div().into_any_element();
    };
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let artist = page_link(
        track.grouping_artist().to_owned(),
        app.artist_route(&track),
        cx,
    );
    let bar = |h: f32| div().w(dp(3.0)).h(dp(h)).rounded(dp(1.0)).bg(accent.fill);
    div()
        .px(dp(8.0))
        .pb(dp(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(10.0))
                .h(dp(NOW_H))
                .px(dp(8.0))
                .rounded(dp(radius::MD))
                .bg(accent.row_tint)
                .child(cover(image, 40.0, 5.0, &key, pal))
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
                                .text_color(accent.text)
                                .child(track.title.clone()),
                        )
                        .child(
                            div().flex().child(
                                artist
                                    .element("queue-now-artist", pal.text)
                                    .min_w_0()
                                    .truncate()
                                    .text_size(dp(11.5))
                                    .text_color(pal.text_2),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_end()
                        .flex_none()
                        .gap(dp(2.0))
                        .h(dp(15.0))
                        .mr(dp(6.0))
                        .child(bar(10.0))
                        .child(bar(15.0))
                        .child(bar(7.0)),
                ),
        )
        .into_any_element()
}

/// An upcoming row: grip, cover, title and artist, duration, and remove. A click jumps to it;
/// dragging moves it onto another row.
fn up_row(app: &mut AulosApp, abs: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let (pal, accent) = (app.pal, app.accent);
    let Some(track) = app
        .session
        .playback
        .player
        .as_ref()
        .and_then(|p| p.queue().get(abs))
        .cloned()
    else {
        return div().into_any_element();
    };
    let key = track.cover_key();
    let image = app.covers.thumb(&key, &app.session.library.covers, cx);
    let this = cx.entity();
    let drop_this = this.clone();
    let swipe_this = this.clone();

    // Touch has no hover: the grip and the remove button are always there, and finger-sized.
    let touch = app.compact() || gesture::touch_ui();
    let reorder = app.views.queue.reorder.clone();
    let swipe_dx = if touch && app.views.queue.swipe == Some(abs) {
        app.views.queue.swipe_x.value()
    } else {
        0.0
    };
    let move_this = this.clone();
    let remove_name = aulos_core::fl!("remove");
    let remove = div()
        .id(("queue-remove", abs))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(if touch { 36.0 } else { 24.0 }))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .tooltip(tip(remove_name.clone()))
        .role(Role::Button)
        .aria_label(remove_name)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, _, _, cx| app.drop_from_queue(Some(abs), cx)))
        .child(
            div()
                .when(!touch, |d| {
                    d.invisible().group_hover_style("trk", |s| s.visible())
                })
                .child(icon(Icon::X, 13.0, false, pal.text_3)),
        );
    let grip = div()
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
                    d.invisible().group_hover_style("trk", |s| s.visible())
                })
                .child(icon(Icon::DotsSixVertical, 14.0, false, pal.text_3)),
        )
        .child(reorder.handle("queue-grip", abs, move |from, slot, _, cx| {
            if let Some(to) = drop_target(from, slot) {
                move_this.update(cx, |app, cx| {
                    let update = app.session.queue_move(from, to);
                    app.run(update, cx);
                });
            }
        }));

    let cols = Columns {
        quality: false,
        ..Columns::media(false, false)
    };
    let swipe_zone = touch.then(|| {
        gesture::pan_zone(
            ("queue-swipe", abs),
            Some(Axis::Horizontal),
            |_| true,
            move |update, _, cx| {
                swipe_this.update(cx, |app, cx| app.swipe_queue_row(abs, update, cx));
            },
        )
    });
    let label = track.title.clone().into();
    let context = {
        let (this, track) = (this.clone(), track.clone());
        move |at: Point<Pixels>, window: &mut Window, cx: &mut gpui::App| {
            this.update(cx, |app, cx| {
                let menu = menus::track_menu(app, &track, None);
                app.open_menu(menu, MenuAnchor::At(at), window, cx);
            });
            cx.stop_propagation();
        }
    };
    let row = TrackRow::new(("queue-row", abs), &track, String::new(), cols, pal, accent)
        .on_context_menu(context)
        .media(
            cover(image, 36.0, radius::XS, &key, pal).into_any_element(),
            track.grouping_artist().to_owned(),
        )
        .numbered(false)
        .height(if touch { TOUCH_ROW_H } else { ROW_H })
        .hover_bg(pal.seg_sel)
        .leading(grip)
        .trailing(remove)
        .on_click(cx.listener(move |app, _, _, cx| {
            let update = app.session.queue_jump(abs);
            app.run(update, cx);
        }));
    let row = if touch {
        row
    } else {
        let track = track.clone();
        row.on_subtitle(cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
            app.open_artist_of(&track, cx);
        }))
    };
    let row = row.decorate({
        let reorder = reorder.clone();
        move |row| {
            reorderable(
                row.relative()
                    .left(dp(swipe_dx))
                    .child(reorder.row_probe(abs))
                    .children(swipe_zone),
                DRAG_LIST,
                abs,
                label,
                &reorder,
                accent,
                move |from, to, cx| {
                    drop_this.update(cx, |app, cx| {
                        let update = app.session.queue_move(from, to);
                        app.run(update, cx);
                    });
                },
            )
        }
    });

    // Under a row pulled sideways: what letting go does.
    let backdrop = div()
        .absolute()
        .top_0()
        .left(dp(8.0))
        .right(dp(8.0))
        .h(dp(TOUCH_ROW_H))
        .rounded(dp(radius::SM))
        .bg(pal.danger.opacity(0.85))
        .flex()
        .flex_row()
        .items_center()
        .px(dp(18.0))
        .when(swipe_dx > 0.0, |d| d.justify_start())
        .when(swipe_dx <= 0.0, |d| d.justify_end())
        .child(icon(Icon::TrashSimple, 20.0, false, gpui::rgb(0xffffff)));
    div()
        .relative()
        .px(dp(8.0))
        .when(swipe_dx != 0.0, |d| d.child(backdrop))
        .child(row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(origin: QueueOrigin, start: usize, len: usize) -> QueueGroup {
        QueueGroup {
            origin,
            start,
            len,
            wrapped: false,
        }
    }

    fn plan(has_now: bool, groups: Vec<QueueGroup>) -> Plan {
        Plan {
            has_now,
            up_start: usize::from(has_now),
            groups,
            context_label: None,
        }
    }

    /// The virtual list's item at each index: the playing label and row, then a heading and the
    /// rows of each group, in play order.
    #[test]
    fn items_walk_the_now_playing_row_and_each_group() {
        let p = plan(
            true,
            vec![
                group(QueueOrigin::PlayNext, 1, 2),
                group(QueueOrigin::Context, 3, 1),
            ],
        );
        assert_eq!(p.items(), 2 + (1 + 2) + (1 + 1));
        let kinds: Vec<_> = (0..p.items()).map(|ix| p.item(ix)).collect();
        assert!(matches!(
            kinds.as_slice(),
            [
                Item::NowLabel,
                Item::Now,
                Item::Heading(0),
                Item::Up(1),
                Item::Up(2),
                Item::Heading(1),
                Item::Up(3)
            ]
        ));
    }

    #[test]
    fn an_empty_queue_shows_one_nothing_next_row() {
        let p = plan(false, Vec::new());
        assert_eq!(p.items(), 1);
        assert!(matches!(p.item(0), Item::NothingNext));
        let p = plan(true, Vec::new());
        assert_eq!(p.items(), 3);
        assert!(matches!(p.item(2), Item::NothingNext));
    }

    /// A change of shape must change the signature (the list is rebuilt on it); the same shape
    /// must not.
    #[test]
    fn the_signature_follows_the_shape() {
        let a = plan(true, vec![group(QueueOrigin::Added, 1, 3)]);
        let same = plan(true, vec![group(QueueOrigin::Added, 1, 3)]);
        assert_eq!(a.signature(), same.signature());
        assert_ne!(
            a.signature(),
            plan(true, vec![group(QueueOrigin::Added, 1, 4)]).signature()
        );
        assert_ne!(
            a.signature(),
            plan(true, vec![group(QueueOrigin::PlayNext, 1, 3)]).signature()
        );
        assert_ne!(
            a.signature(),
            plan(false, vec![group(QueueOrigin::Added, 1, 3)]).signature()
        );
    }
}
