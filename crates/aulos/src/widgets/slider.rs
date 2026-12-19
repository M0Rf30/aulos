//! A horizontal slider (seek bar, volume): a view that owns its drag state and reports
//! changes as events, so the owner decides what a drag means.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, DispatchPhase, ElementId, EventEmitter, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, Orientation, ParentElement, Pixels, Render, Rgba, Role,
    SharedString, StatefulInteractiveElement, Styled, TouchPhase, Window, actions, canvas, div,
    relative,
};

use super::a11y::ControlExt as _;
use super::gesture;
use crate::theme::{ThemeExt, dp};

actions!(
    slider,
    [
        /// Left / Down: one step down.
        StepDown,
        /// Right / Up: one step up.
        StepUp,
        /// Home: to the start.
        ToStart,
        /// End: to the end.
        ToEnd,
    ]
);

/// Binds the keys of a focused slider (context `Slider`, deeper than the app's own).
pub fn bind_keys(cx: &mut gpui::App) {
    use gpui::KeyBinding;
    let slider = Some("Slider");
    cx.bind_keys([
        KeyBinding::new("left", StepDown, slider),
        KeyBinding::new("down", StepDown, slider),
        KeyBinding::new("right", StepUp, slider),
        KeyBinding::new("up", StepUp, slider),
        KeyBinding::new("home", ToStart, slider),
        KeyBinding::new("end", ToEnd, slider),
    ]);
}

/// The fraction after `steps` arrow presses of `step` from `value`, kept in `0.0..=1.0`.
fn stepped(value: f32, step: f32, steps: i32) -> f32 {
    (value + step * steps as f32).clamp(0.0, 1.0)
}

/// Height of the hit area, in px; the rail is thinner.
const HIT_HEIGHT: f32 = 16.0;
const KNOB: f32 = 10.0;
/// How far (dp) the touch target reaches above and below the hit area, so a finger can hit it.
const TOUCH_REACH: f32 = 8.0;

/// What a slider tells its owner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SliderEvent {
    /// The value changed during a press or drag (`0.0..=1.0`).
    Change(f32),
    /// The press ended: the value to commit.
    Commit(f32),
}

pub struct Slider {
    id: ElementId,
    value: f32,
    dragging: bool,
    enabled: bool,
    rail: f32,
    fill: Rgba,
    track: Rgba,
    /// What it sets, for screen readers.
    label: SharedString,
    /// How far an arrow key moves it (a fraction of the whole).
    step: f32,
    /// The element's bounds, recorded by a canvas at prepaint.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<SliderEvent> for Slider {}

impl Slider {
    /// `rail` is the rail thickness in px.
    pub fn new(id: impl Into<ElementId>, rail: f32, fill: Rgba, track: Rgba) -> Self {
        Self {
            id: id.into(),
            value: 0.0,
            dragging: false,
            enabled: true,
            rail,
            fill,
            track,
            label: SharedString::default(),
            step: 0.05,
            bounds: Rc::default(),
        }
    }

    /// The accessible name ("Volume").
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// How far one arrow key press moves the thumb, as a fraction of the rail.
    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    /// Moves the thumb, unless the user is dragging it.
    pub fn set_value(&mut self, value: f32, cx: &mut Context<Self>) {
        let value = value.clamp(0.0, 1.0);
        if !self.dragging && (self.value - value).abs() > f32::EPSILON {
            self.value = value;
            cx.notify();
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.enabled != enabled {
            self.enabled = enabled;
            cx.notify();
        }
    }

    pub fn set_colors(&mut self, fill: Rgba, track: Rgba, cx: &mut Context<Self>) {
        // Callers set the colours from their render: a notify every time would invalidate the
        // view that is rendering, and so ask for another frame forever.
        if self.fill != fill || self.track != track {
            self.fill = fill;
            self.track = track;
            cx.notify();
        }
    }

    /// A key moved the thumb: report it like a press that ended at once.
    fn jump(&mut self, value: f32, cx: &mut Context<Self>) {
        if (value - self.value).abs() <= f32::EPSILON {
            return;
        }
        self.value = value;
        cx.emit(SliderEvent::Change(value));
        cx.emit(SliderEvent::Commit(value));
        cx.notify();
    }

    /// Follows the pointer at window x `x`.
    fn follow(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let width = f32::from(bounds.size.width);
        if width <= 0.0 {
            return;
        }
        let value = (f32::from(x - bounds.origin.x) / width).clamp(0.0, 1.0);
        self.value = value;
        cx.emit(SliderEvent::Change(value));
        cx.notify();
    }
}

impl Render for Slider {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = cx.pal();
        let bounds = Rc::clone(&self.bounds);
        let this = cx.entity();
        let (moved, released, touched) = (this.clone(), this.clone(), this);
        let mut root = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(dp(HIT_HEIGHT))
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .h(dp(self.rail))
                    .rounded(dp(self.rail / 2.0))
                    .bg(self.track)
                    .child(
                        div()
                            .h_full()
                            .w(relative(self.value))
                            .rounded(dp(self.rail / 2.0))
                            .bg(self.fill),
                    ),
            );
        if !self.enabled {
            return root.opacity(0.4);
        }
        let step = self.step;
        root = root
            .control(&pal, Role::Slider)
            .key_context("Control Slider")
            .aria_label(self.label.clone())
            .aria_orientation(Orientation::Horizontal)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .aria_numeric_value(f64::from(self.value) * 100.0)
            .aria_numeric_value_step(f64::from(step) * 100.0)
            .on_action(cx.listener(move |this, _: &StepDown, _, cx| {
                this.jump(stepped(this.value, step, -1), cx);
            }))
            .on_action(cx.listener(move |this, _: &StepUp, _, cx| {
                this.jump(stepped(this.value, step, 1), cx);
            }))
            .on_action(cx.listener(|this, _: &ToStart, _, cx| this.jump(0.0, cx)))
            .on_action(cx.listener(|this, _: &ToEnd, _, cx| this.jump(1.0, cx)))
            .cursor_pointer()
            .child(
                div()
                    .absolute()
                    .top(dp((HIT_HEIGHT - KNOB) / 2.0))
                    .left(relative(self.value))
                    .ml(dp(-KNOB / 2.0))
                    .size(dp(KNOB))
                    .rounded(dp(KNOB / 2.0))
                    .bg(self.fill),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    this.dragging = true;
                    this.follow(event.position.x, cx);
                }),
            )
            // Touch: the finger is claimed where it lands, so the press seeks (a tap included)
            // and the drag follows it, without scrolling or pulling whatever is behind.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .top(dp(-TOUCH_REACH))
                    .h(dp(HIT_HEIGHT + 2.0 * TOUCH_REACH))
                    .child(gesture::touch_drag_zone(
                        "slider-touch",
                        move |update, _, cx| {
                            touched.update(cx, |this, cx| match update.phase {
                                TouchPhase::Started => {
                                    this.dragging = true;
                                    this.follow(update.position.x, cx);
                                }
                                TouchPhase::Moved if this.dragging => {
                                    this.follow(update.position.x, cx);
                                }
                                TouchPhase::Ended if this.dragging => {
                                    this.follow(update.position.x, cx);
                                    this.dragging = false;
                                    cx.emit(SliderEvent::Commit(this.value));
                                    cx.notify();
                                }
                                TouchPhase::Cancelled if this.dragging => {
                                    this.dragging = false;
                                    cx.emit(SliderEvent::Commit(this.value));
                                    cx.notify();
                                }
                                _ => {}
                            });
                        },
                    )),
            )
            .on_mouse_move_all(move |event, phase, _, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |this, cx| {
                        if this.dragging {
                            this.follow(event.position.x, cx);
                        }
                    });
                }
            })
            .on_mouse_up_all(move |event, phase, _, _, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    released.update(cx, |this, cx| {
                        if this.dragging {
                            this.dragging = false;
                            cx.emit(SliderEvent::Commit(this.value));
                            cx.notify();
                        }
                    });
                }
            });
        root
    }
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn arrow_steps_stay_on_the_rail() {
        assert!((stepped(0.5, 0.05, 1) - 0.55).abs() < 1e-6);
        assert_eq!(stepped(0.98, 0.05, 1), 1.0);
        assert_eq!(stepped(0.02, 0.05, -1), 0.0);
    }
}
