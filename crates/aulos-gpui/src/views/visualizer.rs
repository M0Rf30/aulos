//! The full-window visualizer: lactea's surface with a HUD that fades when idle.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aulos_core::player::pcm::PcmBuffer;
use gpui::{
    Context, EventEmitter, FontWeight, InteractiveElement, IntoElement, MouseMoveEvent,
    ParentElement, Render, Styled, Window, div, rgba,
};

use crate::theme::{Palette, dp, radius, sp};
use crate::viz::{Command, Settings, Viz};
use crate::widgets::{Icon, IconButton};

/// The HUD stays this long after the last pointer movement, then fades out.
const HUD_HOLD: Duration = Duration::from_millis(2500);
const HUD_FADE: Duration = Duration::from_millis(500);

pub enum VisualizerEvent {
    Close,
}

pub struct VisualizerView {
    viz: Viz,
    pcm: Option<Arc<Mutex<PcmBuffer>>>,
    pal: Palette,
    last_input: Instant,
}

impl EventEmitter<VisualizerEvent> for VisualizerView {}

impl VisualizerView {
    pub fn new(settings: Settings, pal: Palette) -> Self {
        Self {
            viz: Viz::new(settings),
            pcm: None,
            pal,
            last_input: Instant::now(),
        }
    }

    pub fn set_palette(&mut self, pal: Palette) {
        self.pal = pal;
    }

    /// Starts showing, fed from `pcm`.
    pub fn open(&mut self, pcm: Arc<Mutex<PcmBuffer>>) {
        self.pcm = Some(pcm);
        self.last_input = Instant::now();
    }

    /// Stops showing and frees the GPU side; returns the settings to persist.
    pub fn close(&mut self) -> Settings {
        self.pcm = None;
        self.viz.suspend();
        self.viz.settings().clone()
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        self.act(Command::Next, cx);
    }

    pub fn previous(&mut self, cx: &mut Context<Self>) {
        self.act(Command::Previous, cx);
    }

    pub fn toggle_lock(&mut self, cx: &mut Context<Self>) {
        self.act(Command::ToggleLock, cx);
    }

    fn act(&mut self, command: Command, cx: &mut Context<Self>) {
        self.last_input = Instant::now();
        self.viz.command(command);
        cx.notify();
    }
}

impl Render for VisualizerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Redraw every frame: the picture moves with the music.
        window.request_animation_frame();
        if let Some(pcm) = &self.pcm {
            self.viz.frame(window, pcm);
        }
        let pal = self.pal;
        let idle = self.last_input.elapsed();
        let hud = if idle < HUD_HOLD {
            1.0
        } else {
            1.0 - ((idle - HUD_HOLD).as_secs_f32() / HUD_FADE.as_secs_f32()).min(1.0)
        };
        let white = rgba(0xFFFFFFEB);
        let hover = rgba(0xFFFFFF26);
        let button = |id: &'static str, icon: Icon, on: bool| {
            IconButton::new(id, icon, if on { pal.reed } else { white }, hover)
        };
        let name = self.viz.preset_name().unwrap_or_default();
        let locked = self.viz.locked();
        let message = match (self.viz.error(), self.viz.preset_count()) {
            (Some(error), _) => Some(aulos_core::fl!("viz-start-failed", reason = error)),
            (None, 0) => Some(aulos_core::fl!(
                "viz-no-presets",
                dir = "/usr/share/projectM/presets"
            )),
            _ if self.viz.surface().is_none() => Some(aulos_core::fl!("viz-starting")),
            _ => None,
        };
        div()
            .id("visualizer")
            .relative()
            .size_full()
            .bg(rgba(0x000000FF))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
                this.last_input = Instant::now();
            }))
            .children(self.viz.surface())
            .children(message.map(|m| {
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(white)
                    .child(m)
            }))
            .child(
                div()
                    .absolute()
                    .bottom(dp(sp::S10))
                    .w_full()
                    .flex()
                    .justify_center()
                    .opacity(hud)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(dp(sp::S4))
                            .p(dp(sp::S4))
                            .rounded(dp(radius::MD))
                            .bg(rgba(0x000000A6))
                            .text_color(white)
                            .child(
                                button("viz-prev", Icon::CaretLeft, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.previous(cx))),
                            )
                            .child(
                                div()
                                    .min_w(dp(220.0))
                                    .max_w(dp(420.0))
                                    .truncate()
                                    .text_center()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name),
                            )
                            .child(
                                button("viz-next", Icon::CaretRight, false)
                                    .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                            )
                            .child(
                                button(
                                    "viz-lock",
                                    if locked {
                                        Icon::LockSimple
                                    } else {
                                        Icon::LockSimpleOpen
                                    },
                                    locked,
                                )
                                .filled()
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_lock(cx))),
                            )
                            .child(button("viz-close", Icon::X, false).on_click(
                                cx.listener(|_, _, _, cx| cx.emit(VisualizerEvent::Close)),
                            )),
                    ),
            )
    }
}
