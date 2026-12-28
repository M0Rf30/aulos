//! Single-row text that scrolls sideways when it is wider than its box (the now bar's title,
//! the expanded view's album), plus the text measuring it needs.

use std::cell::Cell;
use std::rc::Rc;
use web_time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClickEvent, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, Rgba, SharedString, Stateful, StatefulInteractiveElement,
    Styled, TextRun, Window, canvas, div, linear_color_stop, linear_gradient, transparent_black,
};

use super::a11y::ControlExt as _;
use crate::theme::{dp, font_mono};

/// Gap between the two copies of the text while it scrolls, in dp.
const GAP: f32 = 36.0;
/// Scroll speed, in dp per second.
const SPEED: f32 = 32.0;
/// How long the text holds at the start before each pass.
const PAUSE: Duration = Duration::from_millis(1200);
/// How many times the text scrolls past before it rests: a frame per vsync for as long as a
/// song plays would keep the GPU, and the battery, busy for a label.
const PASSES: u32 = 2;
/// The longest a text keeps scrolling (a very long one gets a single pass).
const MAX_ANIMATED: Duration = Duration::from_secs(20);
/// Width of the faded edges, in dp.
const FADE: f32 = 14.0;

/// The width `text` takes on one row at `size` dp, in dp.
pub fn text_width(window: &Window, text: &str, size: f32, weight: FontWeight, mono: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut font = window.text_style().font();
    font.family = if mono {
        font_mono()
    } else {
        crate::theme::font()
    };
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
        letter_spacing: None,
    };
    let rem = f32::from(window.rem_size());
    let px_size: Pixels = window.rem_size() * (size / 16.0);
    let width = window
        .text_system()
        .layout_line(text, px_size, &[run])
        .width;
    f32::from(width) / rem * 16.0
}

struct Seen {
    /// The width the box had at the last frame (dp is derived by the caller's rem size).
    bounds: Cell<Bounds<Pixels>>,
    since: Cell<Instant>,
    /// When the wake-up timer of the current hold fires; renders during the hold leave it be.
    wake_at: Cell<Option<Instant>>,
    text: std::cell::RefCell<SharedString>,
}

type Open = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A stretch of a [`Marquee`]'s text; one with an `open` is a link.
#[derive(Clone)]
pub struct Part {
    text: SharedString,
    open: Option<Open>,
}

impl Part {
    pub fn text(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            open: None,
        }
    }

    pub fn link(
        text: impl Into<SharedString>,
        open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            text: text.into(),
            open: Some(Rc::new(open)),
        }
    }

    /// The part on its own, outside a marquee; `color` is what it is underlined in.
    pub fn element(self, id: impl Into<ElementId>, color: Rgba) -> Stateful<Div> {
        let cell = div().id(id).child(self.text.clone());
        match self.open {
            Some(open) => cell
                .link(self.text, color)
                .on_click(move |event, window, cx| open(event, window, cx)),
            None => cell,
        }
    }
}

/// `parts` with a middle dot between each two.
pub fn dotted(parts: Vec<Part>) -> Vec<Part> {
    let mut out = Vec::with_capacity(parts.len() * 2);
    for part in parts {
        if !out.is_empty() {
            out.push(Part::text(" \u{00B7} "));
        }
        out.push(part);
    }
    out
}

/// A one-row label that scrolls when it does not fit. `bg` is the colour behind it, which the
/// clipped edges fade into.
#[derive(IntoElement)]
pub struct Marquee {
    id: ElementId,
    /// The whole text, for measuring; `parts` is what is drawn.
    text: SharedString,
    parts: Vec<Part>,
    size: f32,
    weight: FontWeight,
    color: Rgba,
    bg: Rgba,
    height: f32,
    reduce_motion: bool,
    centered: bool,
}

impl Marquee {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self::of(id, vec![Part::text(text)])
    }

    /// A label made of `parts`, some of them links.
    pub fn of(id: impl Into<ElementId>, parts: Vec<Part>) -> Self {
        let text = match parts.as_slice() {
            [only] => only.text.clone(),
            parts => parts
                .iter()
                .map(|part| &*part.text)
                .collect::<String>()
                .into(),
        };
        Self {
            id: id.into(),
            text,
            parts,
            size: 13.0,
            weight: FontWeight::NORMAL,
            color: gpui::rgb(0xffffff),
            bg: gpui::rgb(0x000000),
            height: 18.0,
            reduce_motion: false,
            centered: false,
        }
    }

    /// Font size in dp, and the row's height.
    pub fn size(mut self, size: f32, height: f32) -> Self {
        self.size = size;
        self.height = height;
        self
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn color(mut self, color: Rgba) -> Self {
        self.color = color;
        self
    }

    pub fn bg(mut self, bg: Rgba) -> Self {
        self.bg = bg;
        self
    }

    /// Centres the text while it fits.
    pub fn centered(mut self) -> Self {
        self.centered = true;
        self
    }

    /// Reduced motion: the text stays put and is cut with an ellipsis.
    pub fn reduce_motion(mut self, on: bool) -> Self {
        self.reduce_motion = on;
        self
    }

    /// Adds the parts to `row`. `copy` tells the two copies of a scrolling text apart: only the
    /// first is reached with Tab. `shrink` cuts parts that do not fit with an ellipsis.
    fn fill(&self, row: Div, copy: usize, shrink: bool) -> Div {
        let row = row
            .flex()
            .items_center()
            .whitespace_nowrap()
            .text_size(dp(self.size))
            .font_weight(self.weight)
            .text_color(self.color);
        self.parts.iter().enumerate().fold(row, |row, (ix, part)| {
            let id = (self.id.clone(), format!("part-{ix}-{copy}"));
            let cell = part.clone().element(id, self.color);
            let cell = if part.open.is_some() {
                cell.tab_stop(copy == 0)
            } else {
                cell
            };
            // The dots between names stay whole.
            row.child(if shrink && part.text.trim() != "\u{00B7}" {
                cell.min_w_0().truncate()
            } else {
                cell.flex_none()
            })
        })
    }
}

impl RenderOnce for Marquee {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let seen = window.use_keyed_state((self.id.clone(), "marquee"), cx, |_, _| {
            Rc::new(Seen {
                bounds: Cell::default(),
                since: Cell::new(Instant::now()),
                wake_at: Cell::new(None),
                text: Default::default(),
            })
        });
        let seen = seen.read(cx).clone();
        if *seen.text.borrow() != self.text {
            *seen.text.borrow_mut() = self.text.clone();
            seen.since.set(Instant::now());
        }
        let rem = f32::from(window.rem_size());
        let box_w = f32::from(seen.bounds.get().size.width) / rem * 16.0;
        let full = text_width(window, &self.text, self.size, self.weight, false);
        let overflow = full - box_w;

        let recorder = Rc::clone(&seen);
        let mut root = div()
            .relative()
            .w_full()
            .h(dp(self.height))
            .overflow_hidden()
            .child(
                canvas(move |b, _, _| recorder.bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        let label = |left: f32, copy: usize| {
            let row = div().absolute().top_0().left(dp(left)).h(dp(self.height));
            self.fill(row, copy, false)
        };
        if box_w <= 0.0 || overflow <= 0.5 || self.reduce_motion {
            return root
                .child(
                    self.fill(
                        div()
                            .size_full()
                            .when(self.centered, |d| d.justify_center()),
                        0,
                        // A text that fits must not lose its end to a rounding error.
                        box_w > 0.0 && overflow > 0.5,
                    ),
                )
                .into_any_element();
        }
        let cycle = Duration::from_secs_f32((full + GAP) / SPEED);
        let period = (cycle + PAUSE).as_secs_f64();
        let elapsed = seen.since.get().elapsed().as_secs_f64();
        // After the last pass the text rests at its start (the end of a pass looks the same),
        // so a title that stays on screen stops asking for a frame every vsync.
        let passes = (MAX_ANIMATED.as_secs_f64() / period)
            .floor()
            .clamp(1.0, f64::from(PASSES));
        let resting = elapsed >= period * passes;
        let t = Duration::from_secs_f64(elapsed % period);
        let offset = if resting || t < PAUSE {
            0.0
        } else {
            (t - PAUSE).as_secs_f32() * SPEED
        };
        if resting {
            // Nothing is scheduled: a new text restarts the passes.
        } else if t < PAUSE {
            // Nothing moves while it holds: wake up when the hold ends.
            let now = Instant::now();
            if seen.wake_at.get().is_none_or(|at| at <= now) {
                let wake = PAUSE - t;
                seen.wake_at.set(Some(now + wake));
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(wake).await;
                        cx.update(|window, _| window.refresh()).ok();
                    })
                    .detach();
            }
        } else {
            window.request_animation_frame();
        }
        let clear = transparent_black();
        let bg = gpui::rgb_to_hsla(self.bg);
        root =
            root.child(label(-offset, 0))
                .child(label(-offset + full + GAP, 1))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(dp(FADE))
                        .h_full()
                        .bg(linear_gradient(
                            90.0,
                            linear_color_stop(bg, 0.0),
                            linear_color_stop(clear, 1.0),
                        )),
                )
                .child(div().absolute().top_0().right_0().w(dp(FADE)).h_full().bg(
                    linear_gradient(
                        90.0,
                        linear_color_stop(clear, 0.0),
                        linear_color_stop(bg, 1.0),
                    ),
                ));
        root.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Marquee, Part, dotted};

    #[test]
    fn dots_go_between_parts_only() {
        let line = |parts: &[&str]| {
            let parts = parts.iter().map(|p| Part::text((*p).to_owned())).collect();
            Marquee::of("line", dotted(parts)).text.to_string()
        };
        assert_eq!(
            line(&["Band", "Record", "1999"]),
            "Band \u{00B7} Record \u{00B7} 1999"
        );
        assert_eq!(line(&["Band"]), "Band");
        assert_eq!(line(&[]), "");
    }
}
