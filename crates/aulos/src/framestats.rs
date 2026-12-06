//! Opt-in frame timing: `AULOS_FRAME_STATS=1` (desktop) or `adb shell setprop debug.aulos.frame_stats 1`
//! (Android) makes the window log, every few seconds, the CPU cost of the frames it drew.
//!
//! gpui-ce exposes no per-frame hook without its `profiler` feature, so the root view wraps
//! its element tree in a [`Probe`] that times the phases of a draw from the inside:
//!
//! - `render`: [`AulosApp::render`](crate::app::AulosApp) building the element tree (page, rows);
//! - `layout`: element `request_layout` plus taffy's pass (between the probe's `request_layout`
//!   and `prepaint`);
//! - `prepaint`: hitboxes, and the rows a `uniform_list` builds for the visible range;
//! - `paint`: the scene (quads, shadows, text, images) handed to the renderer.
//!
//! `total` is render start to paint end. It leaves out the GPU submission (`present`) and any
//! wait for vsync; `gap` is the time between the starts of consecutive frames, so a frame
//! that overran its budget (or a run of idle frames) shows there. Frames the root view did not
//! rebuild are not seen, which is the point: the rate says how often the whole window redraws.
//!
//! Output goes to `tracing` (logcat on Android) as one line per window:
//! `frames=N (x.x/s) route=… total p50/p95/max=… render … layout … prepaint … paint … gap …`.

use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use web_time::Instant;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Window,
};

/// How often the collected frames are reported.
const REPORT_EVERY: Duration = Duration::from_secs(5);

fn flag(value: &str) -> bool {
    !matches!(value.trim(), "" | "0" | "false" | "off")
}

/// Whether the frame statistics were asked for. Decided once.
pub fn enabled() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| {
        std::env::var("AULOS_FRAME_STATS").is_ok_and(|v| flag(&v)) || property_enabled()
    });
    *ON
}

#[cfg(target_os = "android")]
fn property_enabled() -> bool {
    unsafe extern "C" {
        fn __system_property_get(
            name: *const std::ffi::c_char,
            value: *mut std::ffi::c_char,
        ) -> i32;
    }
    // PROP_VALUE_MAX is 92.
    let mut value = [0u8; 92];
    // SAFETY: the name is NUL-terminated and `value` has room for PROP_VALUE_MAX bytes, which
    // is the most `__system_property_get` writes (NUL included).
    let len = unsafe {
        __system_property_get(
            c"debug.aulos.frame_stats".as_ptr(),
            value.as_mut_ptr().cast(),
        )
    };
    let Ok(len) = usize::try_from(len) else {
        return false;
    };
    std::str::from_utf8(&value[..len]).is_ok_and(flag)
}

#[cfg(not(target_os = "android"))]
fn property_enabled() -> bool {
    false
}

#[derive(Default, Clone, Copy)]
struct Sample {
    render: f32,
    layout: f32,
    prepaint: f32,
    paint: f32,
    total: f32,
    gap: f32,
}

struct Collector {
    since: Instant,
    last_start: Option<Instant>,
    samples: Vec<Sample>,
    label: String,
    /// The frame being timed.
    render_start: Instant,
    render: Duration,
    layout_start: Instant,
    layout: Duration,
    prepaint_start: Instant,
    prepaint: Duration,
}

/// The frames collected so far. Only the UI thread touches it; the mutex is for the static.
static STATE: Mutex<Option<Collector>> = Mutex::new(None);

fn ms(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.0
}

fn with<R>(f: impl FnOnce(&mut Collector) -> R) -> R {
    {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let c = state.get_or_insert_with(|| Collector {
            since: now,
            last_start: None,
            samples: Vec::new(),
            label: String::new(),
            render_start: now,
            render: Duration::ZERO,
            layout_start: now,
            layout: Duration::ZERO,
            prepaint_start: now,
            prepaint: Duration::ZERO,
        });
        f(c)
    }
}

/// Logs how long a launch stage took (the UI thread is blocked for all of them before the first
/// frame), and, once, how long after the last stage the first frame started.
pub fn startup(stage: &str, since: Instant, last: bool) {
    if !enabled() {
        return;
    }
    tracing::info!(target: "aulos::frames", "startup {stage}: {:.1} ms", ms(since.elapsed()));
    if last {
        *FIRST_FRAME.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }
}

/// When `AulosApp::new` returned, until the first render reports the gap.
static FIRST_FRAME: Mutex<Option<Instant>> = Mutex::new(None);

/// Marks the start of the root view's render.
pub fn begin_render() {
    with(|c| {
        c.render_start = Instant::now();
        let launched = FIRST_FRAME
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(launched) = launched {
            tracing::info!(
                target: "aulos::frames",
                "startup first render began {:.1} ms after AulosApp::new returned",
                ms(launched.elapsed())
            );
        }
    });
}

/// Wraps the root element: call at the end of the root view's render.
pub fn probe(child: AnyElement, label: String) -> Probe {
    with(|c| {
        c.render = c.render_start.elapsed();
        c.label = label;
    });
    Probe { child }
}

fn percentile(sorted: &[f32], q: f32) -> f32 {
    let at = ((sorted.len() - 1) as f32 * q).round() as usize;
    sorted[at]
}

fn summary(samples: &[Sample], pick: fn(&Sample) -> f32) -> String {
    let mut v: Vec<f32> = samples.iter().map(pick).collect();
    v.sort_by(f32::total_cmp);
    format!(
        "{:.1}/{:.1}/{:.1}",
        percentile(&v, 0.5),
        percentile(&v, 0.95),
        v[v.len() - 1]
    )
}

/// Logs and clears what was collected since the last report, whatever its age.
pub fn report_now() {
    {
        let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(c) = state.as_mut() else { return };
        let elapsed = c.since.elapsed();
        let frames = c.samples.len();
        let rate = frames as f32 / elapsed.as_secs_f32();
        if frames == 0 {
            tracing::info!(target: "aulos::frames", "frames=0 (0.0/s) route={}", c.label);
        } else {
            tracing::info!(
                target: "aulos::frames",
                "frames={frames} ({rate:.1}/s) route={} ms p50/p95/max: total {} render {} layout {} prepaint {} paint {} gap {}",
                c.label,
                summary(&c.samples, |s| s.total),
                summary(&c.samples, |s| s.render),
                summary(&c.samples, |s| s.layout),
                summary(&c.samples, |s| s.prepaint),
                summary(&c.samples, |s| s.paint),
                summary(&c.samples, |s| s.gap),
            );
        }
        c.samples.clear();
        c.since = Instant::now();
    }
}

/// Reports once [`REPORT_EVERY`] has passed since the last report. Called by a timer (so an
/// idle window reports `frames=0`) and after every frame.
pub fn flush() {
    let due = STATE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(|c| c.since.elapsed() >= REPORT_EVERY.mul_f32(0.9));
    if due {
        report_now();
    }
}

/// The element that times the phases of one draw of its child.
pub struct Probe {
    child: AnyElement,
}

impl IntoElement for Probe {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Probe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = self.child.request_layout(window, cx);
        with(|c| c.layout_start = Instant::now());
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let started = Instant::now();
        with(|c| {
            // Time before this point since the probe's request_layout: taffy's own pass.
            c.layout = c.layout_start.elapsed();
            c.prepaint_start = started;
        });
        self.child.prepaint(window, cx);
        with(|c| c.prepaint = c.prepaint_start.elapsed());
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let started = Instant::now();
        self.child.paint(window, cx);
        let done = Instant::now();
        with(|c| {
            let sample = Sample {
                render: ms(c.render),
                layout: ms(c.layout),
                prepaint: ms(c.prepaint),
                paint: ms(done - started),
                total: ms(done - c.render_start),
                gap: c.last_start.map_or(0.0, |t| ms(c.render_start - t)),
            };
            c.last_start = Some(c.render_start);
            c.samples.push(sample);
        });
        flush();
    }
}
