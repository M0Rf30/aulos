//! Touch gestures shared by the phone views, built on gpui's touch model: a pan arrives as
//! touch-phase `ScrollWheelEvent`s, a held touch as `LongPressEvent`, and a touch an element
//! claims at the start as `TouchDragEvent`.
//!
//! The decisions (axis lock, swipe, fling, dismiss) are pure functions over distances in dp and
//! speeds in dp/s, so every surface uses the same thresholds and they are unit-tested without a
//! window. The zones ([`pan_zone`], [`long_press_zone`], [`touch_drag_zone`]) are invisible
//! absolute children that turn gpui's events into those decisions; they log to the
//! `aulos::touch` target.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, ColorExt as _, Corners, ElementId, HitboxBehavior, IntoElement,
    LongPressEvent, Modifiers, MouseMoveEvent, MouseUpEvent, PaintQuad, PlatformInput, Point,
    ScrollDelta, ScrollWheelEvent, Styled, TouchDragEvent, TouchPhase, Window, canvas, point, px,
};

use crate::theme::{ThemeExt, dp};

/// Smallest travel (dp) that picks an axis for a drag.
pub const AXIS_SLOP: f32 = 2.0;
/// Travel (dp) that always counts as a swipe.
pub const SWIPE_DIST: f32 = 60.0;
/// Speed (dp/s) that counts as a fling.
pub const FLING_VELOCITY: f32 = 800.0;
/// Travel (dp) a fling needs at least, so a twitch is not a swipe.
pub const FLING_MIN_DIST: f32 = 24.0;
/// Drag distance (dp) past which a pulled sheet closes.
pub const DISMISS_DIST: f32 = 120.0;
/// Seconds a released sheet or cover takes to settle back.
pub const SETTLE_SECS: f32 = 0.18;
/// Seconds of recent movement the release velocity is measured over.
const VELOCITY_WINDOW: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swipe {
    Left,
    Right,
    Up,
    Down,
}

/// A 2-D quantity in dp (travel) or dp/s (velocity); positive y is down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }
}

/// The axis a drag of `total` travel commits to: `None` while it is still inside the slop,
/// otherwise the larger component (ties go vertical).
pub fn lock_axis(total: Vec2) -> Option<Axis> {
    if total.length() < AXIS_SLOP {
        None
    } else if total.x.abs() > total.y.abs() {
        Some(Axis::Horizontal)
    } else {
        Some(Axis::Vertical)
    }
}

fn travelled(distance: f32, velocity: f32) -> bool {
    let d = distance.abs();
    d >= SWIPE_DIST
        || (d >= FLING_MIN_DIST
            && velocity.abs() >= FLING_VELOCITY
            && distance.signum() == velocity.signum())
}

/// The swipe a finished drag was: long enough, or a fling in its own direction, along the axis
/// it moved most.
pub fn classify(total: Vec2, velocity: Vec2) -> Option<Swipe> {
    match lock_axis(total)? {
        Axis::Horizontal if travelled(total.x, velocity.x) => Some(if total.x < 0.0 {
            Swipe::Left
        } else {
            Swipe::Right
        }),
        Axis::Vertical if travelled(total.y, velocity.y) => Some(if total.y < 0.0 {
            Swipe::Up
        } else {
            Swipe::Down
        }),
        _ => None,
    }
}

/// Whether a sheet pulled down by `offset` (velocity `fling`, dp/s, positive down) closes: past
/// `threshold`, or a quick downward flick.
pub fn should_dismiss(offset: f32, fling: f32, threshold: f32) -> bool {
    offset >= threshold || (offset >= FLING_MIN_DIST && fling >= FLING_VELOCITY)
}

/// How far a cover dragged by `travel` is drawn: it follows the finger at 60 % and never leaves
/// `reach`.
pub fn cover_follow(travel: f32, reach: f32) -> f32 {
    (travel * 0.6).clamp(-reach, reach)
}

/// A finished drag.
#[derive(Clone, Copy, Debug)]
pub struct Release {
    pub total: Vec2,
    /// Velocity at release (dp/s); zero when the finger had already stopped.
    pub velocity: Vec2,
}

impl Release {
    pub fn swipe(&self) -> Option<Swipe> {
        classify(self.total, self.velocity)
    }
}

/// Accumulates a pan: travel, the axis it committed to, and the recent trail the release
/// velocity is measured on. Times are seconds on any monotonic clock.
#[derive(Clone, Debug, Default)]
pub struct PanTrack {
    total: Vec2,
    axis: Option<Axis>,
    trail: VecDeque<(f32, Vec2)>,
}

impl PanTrack {
    /// Adds the movement of one event at time `t`.
    pub fn push(&mut self, t: f32, delta: Vec2) {
        self.total.x += delta.x;
        self.total.y += delta.y;
        if self.axis.is_none() {
            self.axis = lock_axis(self.total);
        }
        self.trail.push_back((t, self.total));
        while self.trail.len() > 2
            && self
                .trail
                .front()
                .is_some_and(|f| t - f.0 > VELOCITY_WINDOW)
        {
            self.trail.pop_front();
        }
    }

    pub fn total(&self) -> Vec2 {
        self.total
    }

    pub fn axis(&self) -> Option<Axis> {
        self.axis
    }

    /// Velocity over the last [`VELOCITY_WINDOW`] seconds, zero when nothing has moved for that
    /// long before `now` (the finger rested before lifting).
    pub fn velocity(&self, now: f32) -> Vec2 {
        let (Some(&(t1, p1)), Some(&(t0, p0))) = (self.trail.back(), self.trail.front()) else {
            return Vec2::ZERO;
        };
        let dt = t1 - t0;
        if now - t1 > VELOCITY_WINDOW || dt < 0.005 {
            return Vec2::ZERO;
        }
        Vec2::new((p1.x - p0.x) / dt, (p1.y - p0.y) / dt)
    }

    pub fn release(&self, now: f32) -> Release {
        Release {
            total: self.total,
            velocity: self.velocity(now),
        }
    }
}

// -- zones ------------------------------------------------------------------------------------

/// Log lines carry this target.
const TARGET: &str = "aulos::touch";

/// The clock pan times are measured on.
static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Persistent per-zone state: the same `key` under the same parents finds it again next frame.
fn keyed<S: Clone + 'static>(window: &mut Window, key: ElementId, init: impl FnOnce() -> S) -> S {
    window.with_global_id(key, |id, window| {
        window.with_element_state(id, |state: Option<S>, _| {
            let state = state.unwrap_or_else(init);
            (state.clone(), state)
        })
    })
}

/// dp per logical pixel's inverse: multiply pixels by this to get dp.
fn to_dp(window: &Window) -> f32 {
    1.0 / f32::from(dp(1.0).to_pixels(window.rem_size()))
}

/// What a pan did, in dp.
#[derive(Clone, Copy, Debug)]
pub enum PanPhase {
    Started,
    Moved,
    Ended(Release),
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
pub struct PanUpdate {
    pub phase: PanPhase,
    /// Travel since the pan began (dp).
    pub total: Vec2,
}

enum PanState {
    Idle,
    /// Began on the zone; waiting for the axis to commit.
    Pending(PanTrack),
    Active(PanTrack),
    /// Not for this zone (wrong axis or direction): ignored until the pan ends.
    Rejected,
}

/// An invisible absolute child that follows a touch pan which began on it, even after the
/// finger leaves its bounds (the element may move with the finger). `axis` limits it to one
/// axis; `accept` gets the travel at the moment the axis commits and can refuse the pan (e.g. a
/// pull that begins upwards). Only touch pans count: wheels and trackpads do nothing here.
pub fn pan_zone(
    key: impl Into<ElementId>,
    axis: Option<Axis>,
    accept: fn(Vec2) -> bool,
    handler: impl Fn(&PanUpdate, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let key = key.into();
    let handler = Rc::new(handler);
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let state = keyed(window, key, || Rc::new(RefCell::new(PanState::Idle)));
            let handler = handler.clone();
            window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                let ScrollDelta::Pixels(delta) = event.delta else {
                    return;
                };
                let k = to_dp(window);
                let delta = Vec2::new(f32::from(delta.x) * k, f32::from(delta.y) * k);
                let now = EPOCH.get_or_init(Instant::now).elapsed().as_secs_f32();
                let mut st = state.borrow_mut();
                match event.touch_phase {
                    TouchPhase::Started => {
                        *st = if window.last_input_was_touch() && hitbox.is_hovered(window) {
                            PanState::Pending(PanTrack::default())
                        } else {
                            PanState::Idle
                        };
                    }
                    TouchPhase::Moved | TouchPhase::Ended => {}
                    TouchPhase::Cancelled => {
                        let was = std::mem::replace(&mut *st, PanState::Idle);
                        drop(st);
                        if let PanState::Active(track) = was {
                            log::debug!(target: TARGET, "pan cancelled");
                            handler(
                                &PanUpdate {
                                    phase: PanPhase::Cancelled,
                                    total: track.total(),
                                },
                                window,
                                cx,
                            );
                        }
                        return;
                    }
                }
                let mut emit: Option<PanUpdate> = None;
                if event.touch_phase == TouchPhase::Ended {
                    // A pan that never committed ends without an update.
                    if let PanState::Active(mut track) = std::mem::replace(&mut *st, PanState::Idle)
                    {
                        track.push(now, delta);
                        let release = track.release(now);
                        log::debug!(
                            target: TARGET,
                            "pan ended total=({:.0},{:.0})dp velocity=({:.0},{:.0})dp/s swipe={:?}",
                            release.total.x,
                            release.total.y,
                            release.velocity.x,
                            release.velocity.y,
                            release.swipe()
                        );
                        emit = Some(PanUpdate {
                            phase: PanPhase::Ended(release),
                            total: release.total,
                        });
                    }
                } else {
                    match &mut *st {
                        PanState::Idle | PanState::Rejected => {}
                        PanState::Pending(track) => {
                            track.push(now, delta);
                            if let Some(found) = track.axis() {
                                if axis.is_none_or(|a| a == found) && accept(track.total()) {
                                    let track = std::mem::take(track);
                                    let total = track.total();
                                    log::debug!(
                                        target: TARGET,
                                        "pan started axis={found:?} total=({:.0},{:.0})dp",
                                        total.x,
                                        total.y
                                    );
                                    emit = Some(PanUpdate {
                                        phase: PanPhase::Started,
                                        total,
                                    });
                                    *st = PanState::Active(track);
                                } else {
                                    *st = PanState::Rejected;
                                }
                            }
                        }
                        PanState::Active(track) => {
                            track.push(now, delta);
                            emit = Some(PanUpdate {
                                phase: PanPhase::Moved,
                                total: track.total(),
                            });
                        }
                    }
                }
                drop(st);
                if let Some(update) = emit {
                    handler(&update, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// An invisible absolute child that calls `handler` with the press point when a long press
/// starts on it, claiming the touch (so it neither taps nor scrolls) and tinting the element
/// while the finger is down. `radius` is the element's corner radius (dp) for the tint.
pub fn long_press_zone(
    key: impl Into<ElementId>,
    radius: f32,
    handler: impl Fn(Point<gpui::Pixels>, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let key = key.into();
    let handler = Rc::new(handler);
    canvas(
        |bounds, window, _| (bounds, window.insert_hitbox(bounds, HitboxBehavior::Normal)),
        move |_, (bounds, hitbox), window, cx| {
            let pressed = keyed(window, key, || Rc::new(Cell::new(false)));
            if pressed.get() {
                let r = dp(radius).to_pixels(window.rem_size());
                window.paint_quad(
                    PaintQuad::new(bounds)
                        .background(cx.pal().seg_sel.opacity(0.7))
                        .corner_radii(Corners::all(r)),
                );
            }
            let handler = handler.clone();
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                match event.phase {
                    TouchPhase::Started => {
                        if window.default_prevented() || !hitbox.is_hovered(window) {
                            return;
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        pressed.set(true);
                        log::debug!(
                            target: TARGET,
                            "long press at ({:.0},{:.0})",
                            f32::from(event.start_position.x),
                            f32::from(event.start_position.y)
                        );
                        handler(event.start_position, window, cx);
                        window.refresh();
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled => {
                        if pressed.replace(false) {
                            window.refresh();
                        }
                    }
                    TouchPhase::Moved => {}
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// What a claimed touch drag did.
#[derive(Clone, Copy, Debug)]
pub struct TouchDragUpdate {
    pub phase: TouchPhase,
    pub position: Point<gpui::Pixels>,
}

/// An invisible absolute child that claims a touch that begins on it (a drag handle) and then
/// reports every move until it ends. The touch neither taps nor scrolls.
pub fn touch_drag_zone(
    key: impl Into<ElementId>,
    handler: impl Fn(&TouchDragUpdate, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let key = key.into();
    let handler = Rc::new(handler);
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let active = keyed(window, key, || Rc::new(Cell::new(false)));
            let handler = handler.clone();
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                if event.phase == TouchPhase::Started {
                    if window.default_prevented() || !hitbox.is_hovered(window) {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    active.set(true);
                    log::debug!(target: TARGET, "touch drag claimed");
                } else if !active.get() {
                    return;
                }
                let finished = matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled);
                if finished {
                    active.set(false);
                    log::debug!(target: TARGET, "touch drag {:?}", event.phase);
                }
                handler(
                    &TouchDragUpdate {
                        phase: event.phase,
                        position: event.position,
                    },
                    window,
                    cx,
                );
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

// -- hover after touch --------------------------------------------------------------------------

/// Where the pointer is parked after a touch: far outside the window, so nothing is hovered.
const PARKED: f32 = -10_000.0;

static TOUCH_SEEN: AtomicBool = AtomicBool::new(false);

/// Whether the user is on a touch screen right now: a touch happened more recently than a real
/// mouse movement. Hover-only controls (row grips, remove buttons) should show without hover.
pub fn touch_ui() -> bool {
    TOUCH_SEEN.load(Ordering::Relaxed)
}

fn park_pointer(window: &mut Window, cx: &mut App) {
    window.defer(cx, |window, cx| {
        window.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(PARKED), px(PARKED)),
                pressed_button: None,
                modifiers: Modifiers::none(),
            }),
            cx,
        );
    });
}

/// gpui keeps the last touch position as the pointer, so the row you tapped (or the one a pan
/// started on) stays hovered until the next input. This invisible element, drawn once per
/// frame anywhere in the window, parks the pointer off-screen after each touch gesture ends.
/// A real mouse movement ends touch mode again.
pub fn hover_guard() -> AnyElement {
    canvas(
        |_, _, _| (),
        |_, _, window, _| {
            let finger_down = keyed(window, "touch-finger".into(), || Rc::new(Cell::new(false)));
            let flying = keyed(window, "touch-flying".into(), || Rc::new(Cell::new(false)));
            window.on_mouse_event({
                let (finger_down, flying) = (finger_down.clone(), flying.clone());
                move |event: &MouseMoveEvent, phase, _, _| {
                    if phase.capture() && event.position.x > px(PARKED) {
                        TOUCH_SEEN.store(false, Ordering::Relaxed);
                        finger_down.set(false);
                        flying.set(false);
                    }
                }
            });
            // A tap: gpui synthesises a mouse press and release at the touch point.
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase.capture() && window.last_input_was_touch() {
                    TOUCH_SEEN.store(true, Ordering::Relaxed);
                    park_pointer(window, cx);
                }
            });
            window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                match event.touch_phase {
                    TouchPhase::Started if window.last_input_was_touch() => {
                        TOUCH_SEEN.store(true, Ordering::Relaxed);
                        finger_down.set(true);
                        flying.set(false);
                    }
                    TouchPhase::Ended | TouchPhase::Cancelled if finger_down.replace(false) => {
                        flying.set(true);
                        park_pointer(window, cx);
                    }
                    // Fling momentum keeps re-aiming the pointer at where the pan began.
                    TouchPhase::Moved | TouchPhase::Ended if flying.get() => {
                        if event.touch_phase == TouchPhase::Ended {
                            flying.set(false);
                        }
                        park_pointer(window, cx);
                    }
                    _ => {}
                }
            });
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase.capture()
                    && matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                {
                    park_pointer(window, cx);
                }
            });
            window.on_mouse_event(move |event: &TouchDragEvent, phase, window, cx| {
                if phase.capture()
                    && matches!(event.phase, TouchPhase::Ended | TouchPhase::Cancelled)
                {
                    park_pointer(window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// The part of `bounds` a position is in, for hit-testing against rows.
pub fn nearest_row(rows: &[(usize, Bounds<gpui::Pixels>)], y: gpui::Pixels) -> Option<usize> {
    rows.iter()
        .min_by(|(_, a), (_, b)| {
            let gap = |r: &Bounds<gpui::Pixels>| {
                if y < r.top() {
                    r.top() - y
                } else if y > r.bottom() {
                    y - r.bottom()
                } else {
                    px(0.0)
                }
            };
            gap(a)
                .partial_cmp(&gap(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(index, _)| *index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn axis_waits_for_slop_then_takes_the_larger_component() {
        assert_eq!(lock_axis(v(1.0, 1.0)), None);
        assert_eq!(lock_axis(v(20.0, 5.0)), Some(Axis::Horizontal));
        assert_eq!(lock_axis(v(-5.0, 20.0)), Some(Axis::Vertical));
        assert_eq!(lock_axis(v(10.0, 10.0)), Some(Axis::Vertical));
    }

    #[test]
    fn long_drags_swipe_in_their_direction() {
        assert_eq!(classify(v(-70.0, 10.0), Vec2::ZERO), Some(Swipe::Left));
        assert_eq!(classify(v(70.0, -10.0), Vec2::ZERO), Some(Swipe::Right));
        assert_eq!(classify(v(5.0, -80.0), Vec2::ZERO), Some(Swipe::Up));
        assert_eq!(classify(v(5.0, 80.0), Vec2::ZERO), Some(Swipe::Down));
    }

    #[test]
    fn short_slow_drags_are_not_swipes() {
        assert_eq!(classify(v(40.0, 0.0), v(300.0, 0.0)), None);
        assert_eq!(classify(v(1.0, 1.0), v(2000.0, 0.0)), None);
    }

    #[test]
    fn a_short_fling_swipes_only_when_it_keeps_its_direction() {
        assert_eq!(classify(v(-30.0, 0.0), v(-1200.0, 0.0)), Some(Swipe::Left));
        // Finger slowed and came back: velocity points the other way.
        assert_eq!(classify(v(-30.0, 0.0), v(900.0, 0.0)), None);
        // Under the minimum travel a fast twitch is ignored.
        assert_eq!(classify(v(-12.0, 0.0), v(-2000.0, 0.0)), None);
    }

    #[test]
    fn a_swipe_follows_the_dominant_axis() {
        assert_eq!(classify(v(-70.0, 80.0), Vec2::ZERO), Some(Swipe::Down));
        assert_eq!(classify(v(-40.0, 30.0), v(0.0, 2000.0)), None);
    }

    #[test]
    fn sheets_close_past_the_threshold_or_on_a_downward_flick() {
        assert!(should_dismiss(DISMISS_DIST, 0.0, DISMISS_DIST));
        assert!(!should_dismiss(DISMISS_DIST - 1.0, 100.0, DISMISS_DIST));
        assert!(should_dismiss(40.0, 1500.0, DISMISS_DIST));
        assert!(!should_dismiss(10.0, 3000.0, DISMISS_DIST));
        assert!(!should_dismiss(40.0, -1500.0, DISMISS_DIST));
    }

    #[test]
    fn the_cover_trails_the_finger_within_its_reach() {
        assert!((cover_follow(100.0, 150.0) - 60.0).abs() < 1e-3);
        assert_eq!(cover_follow(-1000.0, 150.0), -150.0);
        assert_eq!(cover_follow(0.0, 150.0), 0.0);
    }

    #[test]
    fn a_pan_accumulates_travel_and_commits_to_its_first_axis() {
        let mut pan = PanTrack::default();
        pan.push(0.00, v(0.5, 0.5));
        assert_eq!(pan.axis(), None);
        pan.push(0.01, v(1.0, 9.0));
        assert_eq!(pan.axis(), Some(Axis::Vertical));
        // A later sideways drift does not change the axis.
        pan.push(0.02, v(40.0, 1.0));
        assert_eq!(pan.axis(), Some(Axis::Vertical));
        assert_eq!(pan.total(), v(41.5, 10.5));
    }

    #[test]
    fn release_velocity_is_measured_over_the_recent_trail() {
        let mut pan = PanTrack::default();
        // Slow start, then 10 dp every 10 ms: 1000 dp/s over the last 100 ms.
        pan.push(0.00, v(0.0, 5.0));
        pan.push(0.50, v(0.0, 5.0));
        for i in 1..=10 {
            pan.push(0.50 + i as f32 * 0.01, v(0.0, 10.0));
        }
        let speed = pan.velocity(0.61).y;
        assert!((speed - 1000.0).abs() < 1.0, "{speed}");
        assert_eq!(pan.release(0.61).swipe(), Some(Swipe::Down));
    }

    #[test]
    fn a_finger_that_rested_before_lifting_does_not_fling() {
        let mut pan = PanTrack::default();
        pan.push(0.00, v(0.0, 5.0));
        pan.push(0.02, v(0.0, 30.0));
        assert!(pan.velocity(0.03).y > FLING_VELOCITY);
        assert_eq!(pan.velocity(0.5), Vec2::ZERO);
        // 35 dp without speed is not a swipe either.
        assert_eq!(pan.release(0.5).swipe(), None);
    }

    #[test]
    fn a_single_sample_has_no_velocity() {
        let mut pan = PanTrack::default();
        pan.push(0.0, v(0.0, 50.0));
        assert_eq!(pan.velocity(0.0), Vec2::ZERO);
    }

    #[test]
    fn the_nearest_row_wins_and_the_ends_clamp() {
        use gpui::size;
        let row = |top: f32| Bounds::new(point(px(0.0), px(top)), size(px(100.0), px(40.0)));
        let rows = [(7, row(0.0)), (8, row(40.0)), (12, row(120.0))];
        assert_eq!(nearest_row(&rows, px(10.0)), Some(7));
        assert_eq!(nearest_row(&rows, px(55.0)), Some(8));
        // In the gap below row 8, closer to row 12.
        assert_eq!(nearest_row(&rows, px(110.0)), Some(12));
        assert_eq!(nearest_row(&rows, px(-50.0)), Some(7));
        assert_eq!(nearest_row(&rows, px(900.0)), Some(12));
        assert_eq!(nearest_row(&[], px(1.0)), None);
    }
}
