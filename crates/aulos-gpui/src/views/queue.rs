//! The queue sheet (port of `crates/aulos/src/views/queue.rs`): the playing track, the upcoming
//! rows grouped by what queued them (drag to reorder, click to jump, × to remove), "Clear" in
//! the header and "Save as playlist" in the footer.

use std::hash::{Hash, Hasher};
use std::rc::Rc;

use aulos_core::format::format_duration_coarse;
use aulos_core::player::queue::{QueueGroup, QueueOrigin};
use gpui::{
    AnyElement, Context, DragMoveEvent, FontWeight, InteractiveElement, IntoElement, ListAlignment,
    ListState, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div, list,
    px,
};

use super::{PageKey, menus};
use crate::app::AulosApp;
use crate::theme::{FONT_MONO, dp, radius};
use crate::widgets::{EmptyState, Icon, Pill, PillKind, RowDrag, cover, draggable, icon, tip};

const FOOTER_H: f32 = 52.0;
const NOW_H: f32 = 56.0;
const ROW_H: f32 = 46.0;
/// Height of a group heading (`PLAYING NEXT`, `FROM <ALBUM>`…).
const GROUP_H: f32 = 28.0;
/// The list name of a queue row's drag (so a playlist row dropped here is not a reorder).
const DRAG_LIST: &str = "queue";

/// UI-only state of the sheet: the list's scroll state and the shape it was built for.
pub struct State {
    list: ListState,
    sig: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            sig: 0,
        }
    }
}

pub fn enter(_app: &mut AulosApp, _cx: &mut Context<AulosApp>) {}

pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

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
            (g.origin as u8, g.start, g.len).hash(&mut h);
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
/// (`UP NEXT` when the queue was not started from a single album) or `ADDED TO QUEUE`.
fn group_title(group: &QueueGroup, context_label: Option<&str>) -> String {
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
pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let player = app.session.playback.player.as_ref();
    let queue = player.map_or(&[][..], |p| p.queue());
    let idx = player.map_or(0, |p| p.queue_index());
    let has_now = idx < queue.len();
    let up_start = if has_now { idx + 1 } else { 0 };
    let upcoming = queue.len().saturating_sub(up_start);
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
    .enabled(upcoming > 0)
    .on_click(cx.listener(|app, _, _, cx| {
        app.session.queue_clear();
        cx.notify();
    }))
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
        .flex()
        .flex_col()
        .size_full()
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
    sheet = sheet.child(
        div()
            .id("queue-rows")
            .flex_1()
            .min_h_0()
            .pt(dp(8.0))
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
        .map(|p| p.queue().iter().map(|t| t.source_uri.clone()).collect())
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
                            div()
                                .truncate()
                                .text_size(dp(11.5))
                                .text_color(pal.text_2)
                                .child(track.grouping_artist().to_owned()),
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

    let remove = div()
        .id(("queue-remove", abs))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(24.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .tooltip(tip(aulos_core::fl!("remove")))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, _, _, cx| {
            let update = app.session.queue_remove(abs);
            app.run(update, cx);
        }))
        .child(
            div()
                .invisible()
                .group_hover("queue-row", |s| s.visible())
                .child(icon(Icon::X, 13.0, false, pal.text_3)),
        );
    let grip = div()
        .flex_none()
        .w(dp(14.0))
        .invisible()
        .group_hover("queue-row", |s| s.visible())
        .child(icon(Icon::DotsSixVertical, 14.0, false, pal.text_3));

    let row = div()
        .id(("queue-row", abs))
        .group("queue-row")
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .h(dp(ROW_H))
        .pl(dp(10.0))
        .pr(dp(6.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .hover(move |s| s.bg(pal.seg_sel))
        .drag_over::<RowDrag>(move |s, drag, _, _| {
            if drag.list != DRAG_LIST || drag.from == abs {
                return s;
            }
            // The row lands where this one is: a line on the side it goes to.
            let s = s.border_color(accent.fill);
            if drag.from > abs {
                s.border_t_2()
            } else {
                s.border_b_2()
            }
        })
        .on_drop::<RowDrag>(move |drag, _, cx| {
            if drag.list != DRAG_LIST {
                return;
            }
            let slot = if drag.from < abs { abs + 1 } else { abs };
            if let Some(to) = super::drop_target(drag.from, slot) {
                let from = drag.from;
                drop_this.update(cx, |app, cx| {
                    app.session.queue_move(from, to);
                    cx.notify();
                });
            }
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            let update = app.session.queue_jump(abs);
            app.run(update, cx);
        }))
        .child(grip)
        .child(cover(image, 36.0, 4.0, &key, pal))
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
                        .text_color(pal.text)
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(dp(11.5))
                        .text_color(pal.text_2)
                        .child(track.grouping_artist().to_owned()),
                ),
        )
        .child(
            div()
                .flex_none()
                .font_family(FONT_MONO)
                .text_size(dp(11.0))
                .text_color(pal.text_2)
                .child(track.duration_string()),
        )
        .child(remove);

    div()
        .px(dp(8.0))
        .child(draggable(
            row,
            RowDrag {
                list: DRAG_LIST,
                from: abs,
                label: track.title.clone().into(),
            },
        ))
        .into_any_element()
}
