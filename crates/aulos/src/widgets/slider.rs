//! A horizontal slider (seek bar, volume): a view that owns its drag state and reports
//! changes as events, so the owner decides what a drag means.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, DispatchPhase, ElementId, EventEmitter, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Render, Rgba, Styled, Window, canvas, div,
    relative,
};

use crate::theme::dp;

/// Height of the hit area, in px; the rail is thinner.
const HIT_HEIGHT: f32 = 16.0;
const KNOB: f32 = 10.0;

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
            bounds: Rc::default(),
        }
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
        self.fill = fill;
        self.track = track;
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
        let bounds = Rc::clone(&self.bounds);
        let this = cx.entity();
        let (moved, released) = (this.clone(), this);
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
        root = root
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
