//! A slider for settings rows and equalizer bands: horizontal (value rail with an always-visible
//! thumb) or vertical (bipolar gain band with a centre line). A view that owns its drag state and
//! reports the pointer's fraction along its axis as events; the owner decides what it means.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Bounds, Context, DispatchPhase, ElementId, EventEmitter, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, Orientation, ParentElement, Pixels, Point, Render, Rgba, Role,
    SharedString, StatefulInteractiveElement, Styled, TouchPhase, Window, canvas, div, relative,
};
use web_time::Instant;

use super::a11y::ControlExt;
use super::gesture;
use super::slider::{StepDown, StepUp, ToEnd, ToStart};
use crate::theme::{ThemeExt, dp};

/// One arrow press, as a fraction of the axis.
const STEP: f32 = 0.05;
/// Height of the horizontal rail's hit area, and how far (dp) the touch target reaches above and
/// below it.
const HIT_HEIGHT: f32 = 18.0;
const TOUCH_REACH: f32 = 8.0;
/// A second tap this soon after the first resets, as a double click does.
const DOUBLE_TAP: Duration = Duration::from_millis(300);
/// How far (px) a finger may wander and still count as a tap.
const TAP_SLOP: f64 = 8.0;

/// What the slider tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AxisEvent {
    /// The pointer pressed or dragged: the fraction along the axis, `0.0..=1.0` (vertical:
    /// from the top).
    Moved(f32),
    /// A double click (the band goes back to its neutral value).
    Reset,
}

pub struct AxisSlider {
    id: ElementId,
    vertical: bool,
    value: f32,
    /// Where the filled part starts, as a fraction along the axis (0 for a plain rail, 0.5 for
    /// a bipolar band).
    origin: f32,
    dragging: bool,
    /// Where the finger that drags landed, and when the last tap ended.
    pressed: Point<Pixels>,
    tapped: Option<Instant>,
    fill: Rgba,
    thumb: Rgba,
    track: Rgba,
    /// Centre line colour of a bipolar band.
    mid: Rgba,
    /// The name a screen reader announces.
    label: SharedString,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<AxisEvent> for AxisSlider {}

impl AxisSlider {
    /// A horizontal rail filled from the left.
    pub fn horizontal(id: impl Into<ElementId>, fill: Rgba, thumb: Rgba, track: Rgba) -> Self {
        Self::build(id.into(), false, 0.0, fill, thumb, track, track)
    }

    /// A vertical band filled from its centre, with a centre line in `mid`.
    pub fn band(id: impl Into<ElementId>, fill: Rgba, thumb: Rgba, track: Rgba, mid: Rgba) -> Self {
        Self::build(id.into(), true, 0.5, fill, thumb, track, mid)
    }

    fn build(
        id: ElementId,
        vertical: bool,
        origin: f32,
        fill: Rgba,
        thumb: Rgba,
        track: Rgba,
        mid: Rgba,
    ) -> Self {
        Self {
            id,
            vertical,
            value: origin,
            origin,
            dragging: false,
            pressed: Point::default(),
            tapped: None,
            fill,
            thumb,
            track,
            mid,
            label: SharedString::default(),
            bounds: Rc::default(),
        }
    }

    /// What a screen reader calls the slider.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Moves the value with the keyboard: `fraction` along the axis, reported like a drag.
    fn nudge(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let value = fraction.clamp(0.0, 1.0);
        self.value = value;
        cx.emit(AxisEvent::Moved(value));
        cx.notify();
    }

    /// Moves the thumb, unless the user is dragging it.
    pub fn set_value(&mut self, value: f32, cx: &mut Context<Self>) {
        let value = value.clamp(0.0, 1.0);
        if !self.dragging && (self.value - value).abs() > f32::EPSILON {
            self.value = value;
            cx.notify();
        }
    }

    pub fn set_colors(
        &mut self,
        fill: Rgba,
        thumb: Rgba,
        track: Rgba,
        mid: Rgba,
        cx: &mut Context<Self>,
    ) {
        if (self.fill, self.thumb, self.track, self.mid) != (fill, thumb, track, mid) {
            (self.fill, self.thumb, self.track, self.mid) = (fill, thumb, track, mid);
            cx.notify();
        }
    }

    fn follow(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let (length, offset) = if self.vertical {
            (bounds.size.height, position.y - bounds.origin.y)
        } else {
            (bounds.size.width, position.x - bounds.origin.x)
        };
        let length = f32::from(length);
        if length <= 0.0 {
            return;
        }
        let value = (f32::from(offset) / length).clamp(0.0, 1.0);
        self.value = value;
        cx.emit(AxisEvent::Moved(value));
        cx.notify();
    }

    /// A finger on the slider drags it like the pointer (a touch pan sends no mouse events).
    fn touch(&mut self, update: &gesture::TouchDragUpdate, cx: &mut Context<Self>) {
        match update.phase {
            TouchPhase::Started => {
                if self
                    .tapped
                    .take()
                    .is_some_and(|at| at.elapsed() < DOUBLE_TAP)
                {
                    cx.emit(AxisEvent::Reset);
                    return;
                }
                self.dragging = true;
                self.pressed = update.position;
                self.follow(update.position, cx);
            }
            TouchPhase::Moved if self.dragging => self.follow(update.position, cx),
            TouchPhase::Ended if self.dragging => {
                self.follow(update.position, cx);
                self.dragging = false;
                if (update.position - self.pressed).magnitude() <= TAP_SLOP {
                    self.tapped = Some(Instant::now());
                }
            }
            TouchPhase::Cancelled => self.dragging = false,
            _ => {}
        }
    }
}

impl Render for AxisSlider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = cx.pal();
        let bounds = Rc::clone(&self.bounds);
        let this = cx.entity();
        let (moved, released, touched) = (this.clone(), this.clone(), this);
        let (lo, hi) = (self.origin.min(self.value), self.origin.max(self.value));

        let mut rail = div().relative().bg(self.track).rounded(dp(2.0)).child(
            canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
        let mut filled = div().absolute().bg(self.fill).rounded(dp(2.0));
        let mut knob = div().absolute().bg(self.thumb);
        let root = div().id(self.id.clone()).relative().flex().cursor_pointer();
        let root = if self.vertical {
            rail = rail.h_full().w(dp(4.0));
            filled = filled
                .left_0()
                .w_full()
                .top(relative(lo))
                .h(relative(hi - lo));
            knob = knob
                .top(relative(self.value))
                .mt(dp(-6.0))
                .left(dp(-4.0))
                .size(dp(12.0))
                .rounded(dp(6.0));
            let centre = div()
                .absolute()
                .top(relative(0.5))
                .left(dp(-4.0))
                .w(dp(12.0))
                .h(dp(1.0))
                .bg(self.mid);
            rail = rail.child(centre);
            root.size_full().justify_center().py(dp(6.0))
        } else {
            rail = rail.w_full().h(dp(4.0));
            filled = filled
                .top_0()
                .h_full()
                .left(relative(lo))
                .w(relative(hi - lo));
            knob = knob
                .left(relative(self.value))
                .ml(dp(-7.0))
                .top(dp(-5.0))
                .size(dp(14.0))
                .rounded(dp(7.0));
            root.w_full().h(dp(HIT_HEIGHT)).items_center().px(dp(7.0))
        };
        let touch_zone = div().absolute().left_0().w_full();
        let touch_zone = if self.vertical {
            touch_zone.top_0().h_full()
        } else {
            touch_zone
                .top(dp(-TOUCH_REACH))
                .h(dp(HIT_HEIGHT + 2.0 * TOUCH_REACH))
        };
        // "Up" raises a vertical band, whose fraction counts from the top.
        let (up, down) = if self.vertical {
            (-STEP, STEP)
        } else {
            (STEP, -STEP)
        };
        let reading = if self.vertical {
            1.0 - self.value
        } else {
            self.value
        };
        root.child(rail.child(filled).child(knob))
            .child(touch_zone.child(gesture::touch_drag_zone(
                "axis-touch",
                move |update, _, cx| touched.update(cx, |this, cx| this.touch(update, cx)),
            )))
            .control(&pal, Role::Slider)
            .key_context("Control Slider")
            .aria_label(self.label.clone())
            .aria_orientation(if self.vertical {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            })
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value(f64::from(reading) * 100.0)
            .aria_numeric_value_step(f64::from(STEP) * 100.0)
            .on_action(cx.listener(move |this, _: &StepUp, _, cx| this.nudge(this.value + up, cx)))
            .on_action(
                cx.listener(move |this, _: &StepDown, _, cx| this.nudge(this.value + down, cx)),
            )
            .on_action(cx.listener(move |this, _: &ToStart, _, cx| {
                this.nudge(if this.vertical { 1.0 } else { 0.0 }, cx);
            }))
            .on_action(cx.listener(move |this, _: &ToEnd, _, cx| {
                this.nudge(if this.vertical { 0.0 } else { 1.0 }, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        cx.emit(AxisEvent::Reset);
                        return;
                    }
                    this.dragging = true;
                    this.follow(event.position, cx);
                }),
            )
            .on_mouse_move_all(move |event, phase, _, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |this, cx| {
                        if this.dragging {
                            this.follow(event.position, cx);
                        }
                    });
                }
            })
            .on_mouse_up_all(move |event, phase, _, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    released.update(cx, |this, cx| {
                        if this.dragging {
                            this.dragging = false;
                            cx.notify();
                        }
                    });
                }
            })
    }
}
