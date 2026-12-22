//! The window layout: sidebar, toolbar, page, now bar, and the side sheet frame.

use web_time::Instant;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::Sheet;
use crate::shell::{Bars, Body};
use crate::theme::{Palette, dp, motion, radius, size};
use crate::widgets::sheet::{BottomSheet, SheetHeight};
use crate::widgets::{Icon, IconButton};

/// How much of the page a modal bottom sheet (the queue, properties) covers on compact widths.
const SHEET_SHARE: f32 = 0.88;

/// A value easing towards a target over a fixed time .
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    secs: f32,
    ease_out: bool,
}

impl Tween {
    /// At rest at `value`; `ease_out` decelerates (cubic) instead of moving linearly.
    pub fn new(value: f32, ease_out: bool) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            secs: 0.0,
            ease_out,
        }
    }

    fn progress(&self) -> f32 {
        if self.secs <= 0.0 {
            return 1.0;
        }
        let k = (self.start.elapsed().as_secs_f32() / self.secs).clamp(0.0, 1.0);
        if self.ease_out {
            1.0 - (1.0 - k).powi(3)
        } else {
            k
        }
    }

    /// The value now.
    pub fn value(&self) -> f32 {
        self.from + (self.to - self.from) * self.progress()
    }

    /// Whether it is still moving.
    pub fn active(&self) -> bool {
        self.secs > 0.0 && self.start.elapsed().as_secs_f32() < self.secs && self.from != self.to
    }

    /// Heads for `to` over `secs` (`0.0` jumps); a repeat of the current target is ignored.
    pub fn set(&mut self, to: f32, secs: f32) {
        if (to - self.to).abs() < f32::EPSILON {
            return;
        }
        self.from = if secs <= 0.0 { to } else { self.value() };
        self.to = to;
        self.start = Instant::now();
        self.secs = secs;
    }
}

/// UI-only state of the window frame.
#[derive(Default)]
pub struct State {
    /// The sheet shown last frame, and how many times a sheet has opened (the slide-in
    /// animation's identity).
    sheet_seen: Option<Sheet>,
    sheet_opens: u64,
    /// The now bar's volume popover (narrow layouts) is open.
    pub volume_open: bool,
}

/// The window's height in dp.
pub fn window_height(window: &Window) -> f32 {
    // Below the system bars and the keyboard, where the layout lives.
    let insets = window.insets().effective();
    let covered = insets.top.max(gpui::px(0.0)) + insets.bottom.max(gpui::px(0.0));
    f32::from(window.viewport_size().height - covered) / f32::from(window.rem_size()) * 16.0
}

/// Lays out the window below the overlays: the body and the bars (views of their own, see
/// `shell.rs`), then the expanded player and the sheet over them.
pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    app.views.expanded.retire_art(window);
    if app.views.mini.on {
        return super::mini::render(app, window, cx);
    }
    let slide = app.views.expanded.slide();
    if app.views.expanded.sliding() {
        window.request_animation_frame();
    }
    let covered = app.views.expanded.open && slide >= 1.0 && !app.views.expanded.sliding();
    // One guard for the whole window: hover does not stick on what a finger touched.
    let mut root = div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .child(crate::widgets::gesture::hover_guard());
    // Files dropped anywhere that has no drop zone of its own (the tag editor and the converter
    // take theirs first) open in the player.
    #[cfg(desktop)]
    {
        root = root.on_drop(cx.listener(|app, paths: &gpui::ExternalPaths, _, cx| {
            app.open_dropped(paths.paths(), cx);
        }));
    }
    if !covered {
        root = root.child(app.frame.body.clone().cached(Body::style()));
        // The soft keyboard takes the lower part of the screen: the mini player and the tab bar
        // step aside while it is up.
        let keyboard = window.insets().ime.bottom > gpui::px(0.0);
        if !(app.compact() && keyboard) {
            root = root.child(app.frame.bars.clone().cached(Bars::style(app.compact())));
        }
    }
    if slide > 0.0 {
        let height = window_height(window);
        let layer = super::expanded::render(app, window, cx);
        root = root.child(
            div()
                .absolute()
                .left_0()
                .top(dp(height * (1.0 - slide)))
                .w_full()
                .h(dp(height))
                .child(layer),
        );
    }
    let sheet = sheet(app, window, cx);
    root.children(sheet).into_any_element()
}

/// Sidebar, toolbar and page: what the `Body` view renders.
pub fn body(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    super::sidebar::sync(app, window);
    let pal = app.pal;
    let toolbar = super::toolbar::render(app, window, cx);
    let page = super::render_page(app, window, cx);
    let sidebar = (!app.compact()).then(|| super::sidebar::render(app, cx));
    let content = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(pal.bg)
        .child(toolbar)
        .child(div().flex().flex_col().flex_1().min_h_0().child(page));
    div()
        .flex()
        .flex_row()
        .size_full()
        .children(sidebar)
        .child(content)
        .into_any_element()
}

/// The open side sheet: an absolute panel at the right edge between the toolbar and the now bar,
/// sliding in from the right when it opens. The body comes from `queue::render` /
/// `properties::render`.
fn sheet(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let kind = app.sheet;
    let state = &mut app.views.chrome;
    if kind != state.sheet_seen {
        if kind.is_some() {
            state.sheet_opens += 1;
        }
        state.sheet_seen = kind;
    }
    let opens = state.sheet_opens;
    let kind = kind?;
    let body = match kind {
        Sheet::Queue => super::queue::render(app, window, cx),
        Sheet::Properties => super::properties::render(app, window, cx),
    };
    let reduce = app.session.config.config.reduce_motion;
    if app.compact() {
        // A modal bottom sheet over the page: scrim, grab handle, drag down to close.
        let this = cx.entity();
        return Some(
            BottomSheet {
                id: "side-sheet",
                serial: opens,
                height: SheetHeight::Fixed(window_height(window) * SHEET_SHARE),
                inset_bottom: 0.0,
                reduce_motion: reduce,
                body,
            }
            .render(&pal, window, cx, move |_, cx| {
                this.update(cx, |app, cx| app.close_sheet(cx));
            }),
        );
    }
    let (width, top, bottom) = super::sheet_extent(app, kind);
    let panel = div()
        .id("sheet")
        .absolute()
        .right(dp(8.0))
        .top(dp(top))
        .bottom(dp(bottom))
        .w(dp(width))
        .flex()
        .flex_col()
        .occlude()
        .overflow_hidden()
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.track)
        .rounded(dp(radius::LG))
        .shadow_lg()
        .child(body);
    if reduce {
        return Some(panel.into_any_element());
    }
    Some(
        panel
            .with_animation(
                ("sheet-in", opens as usize),
                Animation::new(std::time::Duration::from_secs_f32(motion::PANEL)),
                move |panel, t| panel.right(dp(8.0 - (1.0 - t) * (width + 16.0))),
            )
            .into_any_element(),
    )
}

/// The header of a side sheet: `title`, an optional dim `meta` line next to it, `actions`, and a
/// close button.
pub fn sheet_header(
    title: String,
    meta: Option<String>,
    actions: Vec<AnyElement>,
    pal: &Palette,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(4.0))
        .h(dp(52.0))
        .pl(dp(16.0))
        .pr(dp(10.0))
        .child(
            div()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .children(meta),
        )
        .children(actions)
        .child(
            IconButton::new("sheet-close", Icon::X, pal.text_2, pal.hover)
                .size(
                    if cfg!(target_os = "android") || crate::widgets::gesture::touch_ui() {
                        size::TOUCH
                    } else {
                        28.0
                    },
                    14.0,
                )
                .tip(aulos_core::fl!("tagger-lookup-close"))
                .on_click(cx.listener(|app, _, _, cx| app.close_sheet(cx))),
        )
        .into_any_element()
}
