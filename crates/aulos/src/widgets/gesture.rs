//! Touch gestures shared by the phone views: swipe classification, the
//! drag-to-dismiss offset of sheets, and per-widget pan tracking.
//!
//! The decisions (axis lock, swipe, dismiss) are pure functions so every
//! surface uses the same thresholds.

use egui::{Context, Id, Response, Vec2};

/// Movement before a drag commits to an axis (about egui's click distance).
pub const AXIS_SLOP: f32 = 6.0;
/// Travel that always counts as a swipe.
pub const SWIPE_DIST: f32 = 60.0;
/// Pointer speed (points/s) that counts as a fling.
pub const FLING_VELOCITY: f32 = 800.0;
/// Travel a fling needs at least, so a twitch is not a swipe.
pub const FLING_MIN_DIST: f32 = 24.0;
/// Drag distance past which a pulled sheet closes.
pub const DISMISS_DIST: f32 = 120.0;
/// Seconds a released sheet or cover takes to settle back.
pub const SETTLE_SECS: f32 = 0.18;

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

/// The axis a drag of `total` travel commits to: `None` while it is still
/// inside the slop, otherwise the larger component (ties go vertical).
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

/// The swipe a finished drag was: long enough, or a fling in its own
/// direction, along the axis it moved most.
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

/// Whether a sheet pulled down by `offset` (velocity `fling`, points/s,
/// positive down) closes: past `threshold`, or a quick downward flick.
pub fn should_dismiss(offset: f32, fling: f32, threshold: f32) -> bool {
    offset >= threshold || (offset >= FLING_MIN_DIST && fling >= FLING_VELOCITY)
}

/// A finished drag.
#[derive(Clone, Copy, Debug)]
pub struct Release {
    pub axis: Option<Axis>,
    pub total: Vec2,
    /// Pointer velocity at release, points/s.
    pub velocity: Vec2,
}

impl Release {
    pub fn swipe(&self) -> Option<Swipe> {
        classify(self.total, self.velocity)
    }
}

/// What a widget's drag is doing this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pan {
    /// The axis the drag has committed to.
    pub axis: Option<Axis>,
    /// Travel since the press (zero when not dragging).
    pub total: Vec2,
    /// Set on the frame the drag ends.
    pub release: Option<Release>,
}

impl Pan {
    /// The drag is under way along `axis`.
    pub fn along(&self, axis: Axis) -> bool {
        self.axis == Some(axis)
    }

    /// The drag ended having moved along `axis`.
    pub fn released_along(&self, axis: Axis) -> Option<Release> {
        self.release.filter(|r| r.axis == Some(axis))
    }
}

#[derive(Clone, Copy, Default)]
struct PanState {
    axis: Option<Axis>,
    total: Vec2,
}

/// Tracks the drag on `resp` (which must sense drags): the committed axis,
/// the travel, and the release.
pub fn pan(resp: &Response) -> Pan {
    let ctx = &resp.ctx;
    let key = resp.id.with("aulos-pan");
    let mut st = ctx
        .data(|d| d.get_temp::<PanState>(key))
        .unwrap_or_default();
    if resp.drag_started() {
        st = PanState::default();
    }
    if resp.dragged() {
        if let Some(total) = resp.total_drag_delta() {
            st.total = total;
            if st.axis.is_none() {
                st.axis = lock_axis(total);
            }
        }
        ctx.data_mut(|d| d.insert_temp(key, st));
        return Pan {
            axis: st.axis,
            total: st.total,
            release: None,
        };
    }
    if resp.drag_stopped() {
        ctx.data_mut(|d| d.remove::<PanState>(key));
        return Pan {
            axis: None,
            total: Vec2::ZERO,
            release: Some(Release {
                axis: st.axis,
                total: st.total,
                velocity: ctx.input(|i| i.pointer.velocity()),
            }),
        };
    }
    Pan::default()
}

/// A drag offset in egui memory: set from the drag, read back animated so a
/// released offset eases to its target.
pub fn offset_target(ctx: &Context, id: Id) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0)
}

pub fn set_offset_target(ctx: &Context, id: Id, value: f32) {
    ctx.data_mut(|d| d.insert_temp(id, value));
    ctx.request_repaint();
}

/// The offset to draw this frame: it follows the finger while the pointer is
/// down and eases to the target afterwards (instantly under reduced motion).
pub fn offset_shown(ctx: &Context, id: Id) -> f32 {
    let target = offset_target(ctx, id);
    let follow = ctx.input(|i| i.pointer.any_down()) || crate::theme::motion::reduced(ctx);
    ctx.animate_value_with_time(
        id.with("shown"),
        target,
        if follow { 0.0 } else { SETTLE_SECS },
    )
}

/// Forgets the offset without animating (a surface that has gone away).
pub fn reset_offset(ctx: &Context, id: Id) {
    ctx.data_mut(|d| d.remove::<f32>(id));
    ctx.animate_value_with_time(id.with("shown"), 0.0, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    #[test]
    fn axis_waits_for_slop_then_takes_the_larger_component() {
        assert_eq!(lock_axis(vec2(3.0, 2.0)), None);
        assert_eq!(lock_axis(vec2(20.0, 5.0)), Some(Axis::Horizontal));
        assert_eq!(lock_axis(vec2(-5.0, 20.0)), Some(Axis::Vertical));
        assert_eq!(lock_axis(vec2(10.0, 10.0)), Some(Axis::Vertical));
    }

    #[test]
    fn long_drags_swipe_in_their_direction() {
        assert_eq!(classify(vec2(-70.0, 10.0), Vec2::ZERO), Some(Swipe::Left));
        assert_eq!(classify(vec2(70.0, -10.0), Vec2::ZERO), Some(Swipe::Right));
        assert_eq!(classify(vec2(5.0, -80.0), Vec2::ZERO), Some(Swipe::Up));
        assert_eq!(classify(vec2(5.0, 80.0), Vec2::ZERO), Some(Swipe::Down));
    }

    #[test]
    fn short_slow_drags_are_not_swipes() {
        assert_eq!(classify(vec2(40.0, 0.0), vec2(300.0, 0.0)), None);
        assert_eq!(classify(vec2(2.0, 1.0), vec2(2000.0, 0.0)), None);
    }

    #[test]
    fn a_short_fling_swipes_only_when_it_keeps_its_direction() {
        assert_eq!(
            classify(vec2(-30.0, 0.0), vec2(-1200.0, 0.0)),
            Some(Swipe::Left)
        );
        // Finger slowed and came back: velocity points the other way.
        assert_eq!(classify(vec2(-30.0, 0.0), vec2(900.0, 0.0)), None);
        // Under the minimum travel a fast twitch is ignored.
        assert_eq!(classify(vec2(-12.0, 0.0), vec2(-2000.0, 0.0)), None);
    }

    #[test]
    fn a_swipe_follows_the_dominant_axis() {
        assert_eq!(classify(vec2(-70.0, 80.0), Vec2::ZERO), Some(Swipe::Down));
        assert_eq!(classify(vec2(-40.0, 30.0), vec2(0.0, 2000.0)), None);
    }

    #[test]
    fn sheets_close_past_the_threshold_or_on_a_downward_flick() {
        assert!(should_dismiss(DISMISS_DIST, 0.0, DISMISS_DIST));
        assert!(!should_dismiss(DISMISS_DIST - 1.0, 100.0, DISMISS_DIST));
        assert!(should_dismiss(40.0, 1500.0, DISMISS_DIST));
        assert!(!should_dismiss(10.0, 3000.0, DISMISS_DIST));
        assert!(!should_dismiss(40.0, -1500.0, DISMISS_DIST));
    }
}
