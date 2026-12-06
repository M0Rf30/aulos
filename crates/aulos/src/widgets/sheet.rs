//! The modal bottom sheet of the phone layout: a scrim, a panel anchored to the bottom edge with
//! a grab handle on top, and a body the caller fills. It slides up when it opens; dragging the
//! handle down (or a quick flick) closes it, as do a tap on the scrim and the caller's own back
//! handling. Menus use it on compact widths (see `popup::render`), and so does the queue.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ColorExt, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::gesture::{self, Axis, PanPhase};
use crate::theme::{Palette, dp, motion};
use crate::views::chrome::Tween;

type CloseFn = Rc<dyn Fn(&mut Window, &mut App)>;

/// Height of the strip that carries the handle (and the drag).
pub const HANDLE_ZONE_H: f32 = 28.0;
/// Corner radius of the panel's top edge.
const RADIUS: f32 = 16.0;
/// How far (dp) below its rest position the panel starts when it opens.
const ENTER_FROM: f32 = 520.0;
/// Where a dismissed panel is sent; further than any panel is tall.
const EXIT_TO: f32 = 900.0;
/// Pulling the handle further than this (dp) closes the sheet on release.
const DISMISS_DIST: f32 = 90.0;
const EXIT_SECS: f32 = 0.18;

/// How tall the panel is.
#[derive(Clone, Copy, Debug)]
pub enum SheetHeight {
    /// As tall as the body, up to this many dp (the body scrolls beyond that).
    Fit(f32),
    /// Exactly this many dp.
    Fixed(f32),
}

/// The drag and slide state of one open sheet.
struct Pull {
    offset: Tween,
    /// Sent away by a drag: closes once the exit animation is over.
    closing: bool,
    entered: bool,
    fired: bool,
}

/// Everything a sheet needs from its caller.
pub struct BottomSheet {
    /// Names the sheet; `serial` tells one opening from the next (a fresh slide-in).
    pub id: &'static str,
    pub serial: u64,
    pub height: SheetHeight,
    /// Space (dp) kept clear under the body: the navigation bar's inset when the sheet is
    /// drawn over it.
    pub inset_bottom: f32,
    pub reduce_motion: bool,
    pub body: AnyElement,
}

impl BottomSheet {
    /// The scrim and panel as one absolute element covering its parent. `on_close` runs when the
    /// user dismisses the sheet (scrim tap or drag); the caller closes it on its own for the
    /// back key and for actions.
    pub fn render(
        self,
        pal: &Palette,
        window: &mut Window,
        cx: &mut App,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let on_close: CloseFn = Rc::new(on_close);
        let reduce = self.reduce_motion;
        let pull: Entity<Pull> =
            window.use_keyed_state((self.id, self.serial as usize), cx, |_, _| Pull {
                offset: Tween::new(if reduce { 0.0 } else { ENTER_FROM }, true),
                closing: false,
                entered: false,
                fired: false,
            });
        let enter_secs = if reduce { 0.0 } else { motion::PANEL + 0.04 };
        let (offset, moving, fire) = {
            let p = pull.read(cx);
            (
                p.offset.value(),
                p.offset.active() || !p.entered,
                p.closing && !p.offset.active() && !p.fired,
            )
        };
        pull.update(cx, |p, _| {
            if !p.entered {
                p.entered = true;
                p.offset.set(0.0, enter_secs);
            }
            if fire {
                p.fired = true;
            }
        });
        if moving {
            window.request_animation_frame();
        }
        if fire {
            let on_close = on_close.clone();
            window.defer(cx, move |window, cx| on_close(window, cx));
        }

        let drag = {
            let pull = pull.clone();
            let settle = if reduce { 0.0 } else { gesture::SETTLE_SECS };
            let exit = if reduce { 0.0 } else { EXIT_SECS };
            gesture::pan_zone(
                "sheet-handle",
                Some(Axis::Vertical),
                |total| total.y > 0.0,
                move |update, window, cx| {
                    pull.update(cx, |p, _| match update.phase {
                        PanPhase::Started | PanPhase::Moved => {
                            p.offset.set(update.total.y.max(0.0), 0.0);
                        }
                        PanPhase::Ended(release) => {
                            if gesture::should_dismiss(
                                release.total.y,
                                release.velocity.y,
                                DISMISS_DIST,
                            ) {
                                p.closing = true;
                                p.offset.set(EXIT_TO, exit);
                            } else {
                                p.offset.set(0.0, settle);
                            }
                        }
                        PanPhase::Cancelled => p.offset.set(0.0, settle),
                    });
                    window.refresh();
                },
            )
        };
        let handle = div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(dp(HANDLE_ZONE_H))
            .child(
                div()
                    .w(dp(36.0))
                    .h(dp(4.0))
                    .rounded(dp(2.0))
                    .bg(pal.text_3.opacity(0.6)),
            )
            .child(drag);

        let scrim = (0.5 * (1.0 - offset / 360.0)).clamp(0.0, 0.5);
        let close = on_close.clone();
        let panel = div()
            .id("sheet-panel")
            .absolute()
            .left_0()
            .w_full()
            .bottom(dp(-offset))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_tl(dp(RADIUS))
            .rounded_tr(dp(RADIUS))
            .bg(pal.surface_1)
            .border_t_1()
            .border_color(pal.stroke_strong)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .map(|d| match self.height {
                SheetHeight::Fit(max) => d.max_h(dp(max)),
                SheetHeight::Fixed(h) => d.h(dp(h)),
            })
            .child(handle)
            .child(
                div()
                    .id("sheet-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    // A fixed-height sheet's body lays itself out (and scrolls itself).
                    .when(matches!(self.height, SheetHeight::Fit(_)), |d| {
                        d.overflow_y_scroll()
                    })
                    .child(self.body),
            )
            .child(div().flex_none().h(dp(self.inset_bottom)));
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .id("sheet-scrim")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .bg(gpui::black().opacity(scrim))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| close(window, cx)),
            )
            .child(panel)
            .into_any_element()
    }
}
