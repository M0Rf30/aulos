//! The playback position as the UI shows it. The session only learns the position on its tick
//! (twice a second), which would move the seek bar in visible steps on a wide screen. The clock
//! carries the last known position forward by the time elapsed since it arrived, and drives the
//! redraws that animate it only while that is visible: playing, window shown, and a position
//! step that is at least a pixel wide at the current tick spacing.

use std::cell::Cell;
use std::time::Duration;

use gpui::{Context, Pixels, Task, Window, WindowVisibility};
use web_time::Instant;

use crate::app::AulosApp;

/// The session's position tick (`PLAYBACK_TICK` in `aulos-core`). Redraws it already causes need
/// no help from the clock.
const CORE_TICK: Duration = Duration::from_millis(500);
/// The fastest the clock redraws: a bar that wide and a track that short gain nothing from more.
const MIN_STEP: Duration = Duration::from_millis(100);
/// How far past the last reported position the clock goes. A tick that never comes (a stalled
/// stream, a suspended process) must not run the bar on.
const MAX_AHEAD: Duration = Duration::from_millis(1200);
/// The seek bar's share of the window width, for the spacing of the redraws.
const BAR_SHARE: f32 = 0.8;

#[derive(Clone, Copy)]
struct Anchor {
    position: Duration,
    at: Instant,
    playing: bool,
}

pub struct PositionClock {
    anchor: Cell<Option<Anchor>>,
    visible: bool,
    /// Window width in physical pixels, as of the last render.
    width_px: f32,
    driver: Option<Task<()>>,
}

impl PositionClock {
    pub fn new() -> Self {
        Self {
            anchor: Cell::new(None),
            visible: true,
            width_px: 0.0,
            driver: None,
        }
    }

    /// The position to draw: `position` (what the session reported) plus the time since it was
    /// first seen, while `playing`, never past `limit` (the track length; zero when unknown).
    pub fn shown(&self, position: Duration, playing: bool, limit: Duration) -> Duration {
        self.shown_at(position, playing, limit, Instant::now())
    }

    fn shown_at(
        &self,
        position: Duration,
        playing: bool,
        limit: Duration,
        now: Instant,
    ) -> Duration {
        let anchor = match self.anchor.get() {
            Some(a) if a.position == position && a.playing == playing => a,
            _ => {
                let a = Anchor {
                    position,
                    at: now,
                    playing,
                };
                self.anchor.set(Some(a));
                a
            }
        };
        if !playing {
            return position;
        }
        let shown = position + now.saturating_duration_since(anchor.at).min(MAX_AHEAD);
        if limit.is_zero() {
            shown
        } else {
            shown.min(limit.max(position))
        }
    }

    /// Time between redraws that moves a bar for `length` by one pixel, or `None` when the
    /// session's own tick is at least that often.
    fn step(&self, length: Duration) -> Option<Duration> {
        if length.is_zero() || self.width_px < 1.0 {
            return None;
        }
        let step = length.div_f32(self.width_px * BAR_SHARE).max(MIN_STEP);
        (step < CORE_TICK.mul_f32(0.9)).then_some(step)
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }
}

impl AulosApp {
    /// The playback position to draw: the session's, carried forward between its ticks.
    pub(crate) fn shown_position(&self) -> Duration {
        let playback = &self.session.playback;
        let length = playback
            .current_track
            .as_ref()
            .map_or(Duration::ZERO, |t| t.duration);
        self.clock
            .shown(playback.position, playback.is_playing(), length)
    }

    /// Records the window width, in pixels, that the redraw spacing is derived from.
    pub(crate) fn note_viewport(&mut self, window: &Window) {
        let width: Pixels = window.viewport_size().width;
        self.clock.width_px = f32::from(width) * window.scale_factor();
    }

    /// Starts or stops the redraws that animate [`Self::shown_position`]: they run while a
    /// track plays in a visible window and the session's tick is too slow to look smooth.
    pub(crate) fn sync_position_driver(&mut self, cx: &mut Context<Self>) {
        let playback = &self.session.playback;
        let live = playback
            .current_track
            .as_ref()
            .is_none_or(|t| t.is_live_stream());
        let wanted =
            self.clock.visible && !live && playback.is_playing() && self.clock_step().is_some();
        if !wanted {
            self.clock.driver = None;
            return;
        }
        if self.clock.driver.is_some() {
            return;
        }
        self.clock.driver = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(step)) = this.read_with(cx, |app, _| app.clock_step()) else {
                    return;
                };
                cx.background_executor().timer(step).await;
                let alive = this.update(cx, |app, cx| {
                    if app.clock_step().is_none() {
                        app.clock.driver = None;
                        return false;
                    }
                    app.notify_position(cx);
                    true
                });
                if !alive.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    fn clock_step(&self) -> Option<Duration> {
        let length = self
            .session
            .playback
            .current_track
            .as_ref()
            .map_or(Duration::ZERO, |t| t.duration);
        self.clock.step(length)
    }

    /// Hands the window's visibility to the clock; a hidden window stops the redraws.
    pub(crate) fn clock_visibility(
        &mut self,
        visibility: WindowVisibility,
        cx: &mut Context<Self>,
    ) {
        self.clock.set_visible(visibility.is_visible());
        self.sync_position_driver(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEN: Duration = Duration::from_secs(240);

    fn clock(width_px: f32) -> PositionClock {
        PositionClock {
            width_px,
            ..PositionClock::new()
        }
    }

    #[test]
    fn carries_the_position_forward_between_ticks() {
        let c = clock(1000.0);
        let t0 = Instant::now();
        let p = Duration::from_secs(10);
        assert_eq!(c.shown_at(p, true, LEN, t0), p);
        assert_eq!(
            c.shown_at(p, true, LEN, t0 + Duration::from_millis(250)),
            p + Duration::from_millis(250)
        );
        // The next tick re-anchors.
        let p2 = p + Duration::from_millis(500);
        assert_eq!(
            c.shown_at(p2, true, LEN, t0 + Duration::from_millis(510)),
            p2
        );
    }

    #[test]
    fn holds_while_paused_and_restarts_from_the_report_on_resume() {
        let c = clock(1000.0);
        let t0 = Instant::now();
        let p = Duration::from_secs(10);
        c.shown_at(p, true, LEN, t0);
        let later = t0 + Duration::from_secs(30);
        assert_eq!(c.shown_at(p, false, LEN, later), p);
        // Resuming must not jump by the whole pause.
        assert_eq!(c.shown_at(p, true, LEN, later), p);
    }

    #[test]
    fn stays_inside_the_track_and_does_not_run_on_without_ticks() {
        let c = clock(1000.0);
        let t0 = Instant::now();
        let end = LEN - Duration::from_millis(100);
        c.shown_at(end, true, LEN, t0);
        assert_eq!(
            c.shown_at(end, true, LEN, t0 + Duration::from_millis(900)),
            LEN
        );
        let p = Duration::from_secs(5);
        c.shown_at(p, true, LEN, t0);
        assert_eq!(
            c.shown_at(p, true, LEN, t0 + Duration::from_secs(60)),
            p + MAX_AHEAD
        );
    }

    #[test]
    fn redraw_spacing_follows_the_pixel_step_and_yields_to_the_core_tick() {
        // 240 s over 800 px: a pixel every 300 ms, faster than the 500 ms tick.
        assert_eq!(clock(1000.0).step(LEN), Some(Duration::from_millis(300)));
        // A long track moves a pixel less often than the tick already redraws.
        assert_eq!(clock(1000.0).step(Duration::from_secs(1200)), None);
        // A short track on a wide screen is capped.
        assert_eq!(clock(4000.0).step(Duration::from_secs(60)), Some(MIN_STEP));
        assert_eq!(clock(0.0).step(LEN), None);
        assert_eq!(clock(1000.0).step(Duration::ZERO), None);
    }
}
