//! The full-window visualizer: lactea's surface with a HUD that fades when idle, a now-playing
//! chip, and the preset browser sheet. Esc closes (browser first, then full screen, then the
//! view); ←/→ step through the presets, L locks the preset, F toggles full screen, P the browser.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use web_time::{Duration, Instant};

use aulos_core::player::pcm::PcmBuffer;
use aulos_core::visualizer::browser::{Row, build_rows, current_row};
use aulos_core::visualizer::presets::PresetEntry;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, ParentElement, Render, Role,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, UniformListScrollHandle,
    Window, context::AppContextEntity as _, div, rgba,
};
use gpui_ce_elements::editable_text::TextChanged;

use crate::app::AulosApp;
use crate::theme::{Palette, ThemeExt, dp};
use crate::viz::{Command, Settings, Viz};
use crate::widgets::{
    ControlExt as _, Icon, IconButton, InputField, Slider, SliderEvent, TextField, cover, tip,
    uniform_rows,
};

/// The HUD stays this long after the last input, then fades out.
const HUD_HOLD: Duration = Duration::from_millis(2500);
const HUD_FADE: Duration = Duration::from_millis(600);
const CHIP_H: f32 = 30.0;
const BROWSER_W: f32 = 280.0;
const BROWSER_ROW_H: f32 = 28.0;
/// Under the top chips (14 + 30), plus a gap.
const BROWSER_TOP: f32 = 56.0;

pub enum VisualizerEvent {
    Close,
    /// The renderer found no GPU to draw on.
    NoGpu,
    /// Lock, sensitivity or the preset on screen changed: persist them.
    Prefs(Settings),
    /// The user asked for more presets: leave for the preset packs in the settings.
    #[cfg(not(target_arch = "wasm32"))]
    Packs,
    /// The user asked to import preset files (the browser has no folder to put them in).
    #[cfg(target_arch = "wasm32")]
    ImportPresets,
    /// The user asked to drop the presets imported earlier.
    #[cfg(target_arch = "wasm32")]
    ForgetPresets,
}

/// What the app tells the view about the window and the playing track.
#[derive(Clone, Default, PartialEq)]
pub struct Now {
    title: SharedString,
    artist: SharedString,
    key: String,
    cover: Option<Arc<gpui::RenderImage>>,
}

pub struct VisualizerView {
    viz: Viz,
    pcm: Option<Arc<Mutex<PcmBuffer>>>,
    pal: Palette,
    last_input: Instant,
    compact: bool,
    now: Option<Now>,
    focus: FocusHandle,
    /// Move focus to the search field (browser open) or the view (closed) at the next frame.
    refocus: bool,
    /// `NoGpu` was emitted for the current opening.
    gpu_reported: bool,
    browser: bool,
    field: InputField,
    /// What `rows` was built from: the query and the number of presets.
    rows_for: Option<(String, usize)>,
    rows: Arc<Vec<Row>>,
    /// Scroll the browser to the current preset once.
    reveal: bool,
    scroll: UniformListScrollHandle,
    sensitivity: Entity<Slider>,
    saved: Settings,
    /// What the preset packs are doing (downloading the default one), shown while there are no
    /// presets.
    pack_status: Option<String>,
}

impl EventEmitter<VisualizerEvent> for VisualizerView {}

/// Pushes the window width class and the playing track into the view; called while the app
/// renders the visualizer.
pub fn sync(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let compact = app.compact();
    let track = app
        .session
        .playback
        .current_track
        .as_ref()
        .map(|t| (t.title.clone(), t.artist.clone(), t.cover_key()));
    let now = track.map(|(title, artist, key)| {
        let cover = app.covers.thumb(&key, &app.session.library.covers, cx);
        Now {
            title: title.into(),
            artist: artist.into(),
            key,
            cover,
        }
    });
    app.visualizer.update(cx, |v, _| {
        v.compact = compact;
        v.now = now;
    });
}

impl VisualizerView {
    pub fn new(settings: Settings, pal: Palette, cx: &mut Context<Self>) -> Self {
        let field = InputField::new(cx);
        cx.subscribe(&field.state(), |this, _, _: &TextChanged, cx| {
            this.reveal = false;
            this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        let white = rgba(0xFFFFFFFF);
        let sensitivity = cx.new(|_| {
            Slider::new("viz-beat", 4.0, white, rgba(0xFFFFFF40))
                .label(aulos_core::fl!("viz-beat-sensitivity"))
        });
        cx.subscribe(&sensitivity, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(value) = *event {
                this.viz.set_sensitivity(value * 2.0);
                this.last_input = Instant::now();
                cx.notify();
            }
        })
        .detach();
        Self {
            saved: settings.clone(),
            viz: Viz::new(settings),
            pcm: None,
            pal,
            last_input: Instant::now(),
            compact: false,
            now: None,
            focus: cx.focus_handle(),
            refocus: false,
            gpu_reported: false,
            browser: false,
            field,
            rows_for: None,
            rows: Arc::default(),
            reveal: false,
            scroll: UniformListScrollHandle::new(),
            sensitivity,
            pack_status: None,
        }
    }

    /// How many presets were found.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn preset_count(&self) -> usize {
        self.viz.preset_count()
    }

    /// Takes the presets found again (a pack was installed or removed, or files were imported or
    /// forgotten in the browser).
    pub fn rescan(&mut self, scan: crate::viz::Scan, cx: &mut Context<Self>) {
        self.viz.rescan(scan);
        self.rows_for = None;
        cx.notify();
    }

    /// The packs' progress to show in place of the "no presets" hint; `None` when idle.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_pack_status(&mut self, status: Option<String>, cx: &mut Context<Self>) {
        if self.pack_status != status {
            self.pack_status = status;
            cx.notify();
        }
    }

    pub fn set_palette(&mut self, pal: Palette) {
        self.pal = pal;
    }

    /// Starts showing, fed from `pcm`.
    pub fn open(&mut self, pcm: Arc<Mutex<PcmBuffer>>) {
        self.pcm = Some(pcm);
        self.last_input = Instant::now();
        self.browser = false;
        self.refocus = true;
        self.gpu_reported = false;
        self.rows_for = None;
    }

    /// Stops showing and frees the GPU side; returns the settings to persist.
    pub fn close(&mut self) -> Settings {
        self.pcm = None;
        self.browser = false;
        self.viz.suspend();
        self.viz.settings().clone()
    }

    /// The frames [`Self::close`] released, to drop from the window's atlas.
    pub fn take_stale(&mut self) -> Vec<Arc<gpui::RenderImage>> {
        self.viz.take_stale()
    }

    fn touch(&mut self, cx: &mut Context<Self>) {
        self.last_input = Instant::now();
        cx.notify();
    }

    /// The preset before the one on screen, in list order.
    pub fn previous(&mut self, cx: &mut Context<Self>) {
        self.step(-1, cx);
    }

    /// The preset after the one on screen, in list order.
    pub fn next(&mut self, cx: &mut Context<Self>) {
        self.step(1, cx);
    }

    fn step(&mut self, delta: i32, cx: &mut Context<Self>) {
        if let Some(path) = neighbour(self.viz.entries(), self.viz.current(), delta) {
            self.viz.command(Command::Load(path));
        }
        self.touch(cx);
    }

    fn random(&mut self, cx: &mut Context<Self>) {
        self.viz.command(Command::Next);
        self.touch(cx);
    }

    fn load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.viz.command(Command::Load(path));
        self.touch(cx);
    }

    pub fn toggle_lock(&mut self, cx: &mut Context<Self>) {
        self.viz.command(Command::ToggleLock);
        self.touch(cx);
    }

    pub fn toggle_browser(&mut self, cx: &mut Context<Self>) {
        self.browser = !self.browser;
        self.reveal = self.browser;
        self.refocus = true;
        self.touch(cx);
    }

    pub fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        self.touch(cx);
    }

    /// Esc: closes the browser, else leaves full screen; `true` when the view itself should
    /// close.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.browser {
            self.browser = false;
            self.refocus = true;
            cx.notify();
            false
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
            cx.notify();
            false
        } else {
            true
        }
    }

    /// Rebuilds the flattened browser rows when the query or the preset list changed.
    fn update_rows(&mut self, entries: &[PresetEntry], query: &str) {
        let stamp = (query.to_owned(), entries.len());
        if self.rows_for.as_ref() != Some(&stamp) {
            self.rows = Arc::new(build_rows(entries, query));
            self.rows_for = Some(stamp);
        }
    }
}

/// The entry `delta` places from `current` in list order, wrapping around.
fn neighbour(entries: &[PresetEntry], current: Option<&Path>, delta: i32) -> Option<PathBuf> {
    let len = i32::try_from(entries.len()).ok().filter(|n| *n > 0)?;
    let at = current
        .and_then(|c| entries.iter().position(|e| e.path == c))
        .and_then(|i| i32::try_from(i).ok());
    let next = match at {
        Some(i) => (i + delta).rem_euclid(len),
        None if delta < 0 => len - 1,
        None => 0,
    };
    entries
        .get(usize::try_from(next).ok()?)
        .map(|e| e.path.clone())
}

/// A dark pill that groups HUD controls.
fn chip() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .flex_none()
        .gap(dp(2.0))
        .px(dp(2.0))
        .h(dp(CHIP_H))
        .rounded(dp(8.0))
        .bg(rgba(0x00000080))
}

fn white() -> gpui::Rgba {
    rgba(0xFFFFFFFF)
}

/// A HUD icon button; `active` tints it with the accent.
fn hud_button(
    id: &'static str,
    glyph: Icon,
    tip_text: String,
    active: bool,
    cx: &App,
) -> IconButton {
    let color = if active {
        cx.accent().text_on_dark()
    } else {
        white()
    };
    IconButton::new(id, glyph, color, rgba(0xFFFFFF26))
        .size(CHIP_H - 2.0, 15.0)
        .tip(tip_text)
}

impl VisualizerView {
    fn label(text: String) -> gpui::Div {
        div()
            .text_size(dp(12.5))
            .text_color(white())
            .child(SharedString::from(text))
    }

    fn lock_chip(&self, label: bool, cx: &mut Context<Self>) -> gpui::Div {
        let locked = self.viz.locked();
        let (glyph, tip_text) = if locked {
            (Icon::LockSimple, aulos_core::fl!("viz-preset-locked-tip"))
        } else {
            (Icon::LockSimpleOpen, aulos_core::fl!("viz-lock-preset-tip"))
        };
        let mut button = hud_button("viz-lock", glyph, tip_text, locked, cx);
        if locked {
            button = button.filled();
        }
        chip()
            .child(button.on_click(cx.listener(|this, _, _, cx| this.toggle_lock(cx))))
            .children(
                (locked && label)
                    .then(|| Self::label(aulos_core::fl!("viz-preset-locked")).pr(dp(8.0))),
            )
    }

    fn beat_chip(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let value = self.viz.settings().sensitivity / 2.0;
        self.sensitivity.update(cx, |s, cx| s.set_value(value, cx));
        chip()
            .gap(dp(6.0))
            .pl(dp(8.0))
            .pr(dp(6.0))
            .child(Self::label(aulos_core::fl!("viz-beat")))
            .child(
                div()
                    .id("viz-beat-tip")
                    .w(dp(60.0))
                    .tooltip(tip(aulos_core::fl!("viz-beat-sensitivity")))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.sensitivity.clone()),
            )
    }

    fn preset_chip(&self, browser: bool, cx: &mut Context<Self>) -> gpui::Div {
        let chip = chip()
            .child(
                hud_button(
                    "viz-prev",
                    Icon::SkipBack,
                    aulos_core::fl!("viz-previous-preset"),
                    false,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.previous(cx))),
            )
            .child(
                hud_button(
                    "viz-random",
                    Icon::Shuffle,
                    aulos_core::fl!("viz-random-preset"),
                    false,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.random(cx))),
            )
            .child(
                hud_button(
                    "viz-next",
                    Icon::SkipForward,
                    aulos_core::fl!("viz-next-preset"),
                    false,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
            );
        if browser {
            chip.child(self.browser_button(cx))
        } else {
            chip
        }
    }

    fn browser_button(&self, cx: &mut Context<Self>) -> IconButton {
        hud_button(
            "viz-browser",
            Icon::ListMagnifyingGlass,
            aulos_core::fl!("viz-preset-browser"),
            self.browser,
            cx,
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_browser(cx)))
    }

    /// Browser and full-screen toggles.
    fn view_chip(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let (glyph, tip_text) = if window.is_fullscreen() {
            (
                Icon::ArrowsInSimple,
                aulos_core::fl!("viz-leave-fullscreen"),
            )
        } else {
            (Icon::ArrowsOutSimple, aulos_core::fl!("viz-fullscreen"))
        };
        chip().child(self.browser_button(cx)).child(
            hud_button("viz-fullscreen", glyph, tip_text, false, cx)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_fullscreen(window, cx))),
        )
    }

    /// The HUD's controls. A phone gets the minimum over the picture: close, and one chip with
    /// previous / random / next preset and the browser; the lock and the beat slider live in
    /// the browser sheet there, and there is no full-screen toggle.
    fn hud(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let close = chip().child(
            hud_button(
                "viz-close",
                Icon::X,
                aulos_core::fl!("viz-close"),
                false,
                cx,
            )
            .on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                leave_fullscreen(window);
                cx.emit(VisualizerEvent::Close);
            })),
        );
        let controls = div().flex().items_center().gap(dp(8.0));
        let controls = if self.compact {
            controls.child(self.preset_chip(true, cx))
        } else {
            controls
                .child(self.lock_chip(true, cx))
                .child(self.beat_chip(cx))
                .child(self.preset_chip(false, cx))
                .child(self.view_chip(window, cx))
        };
        div()
            .absolute()
            .top(dp(14.0))
            .left(dp(16.0))
            .right(dp(16.0))
            .flex()
            .items_start()
            .justify_between()
            .child(close)
            .child(controls)
    }

    fn now_playing(&self, window: &Window) -> Option<AnyElement> {
        let now = self.now.as_ref()?;
        let preset = self
            .viz
            .current()
            .and_then(Path::file_stem)
            .map(|s| s.to_string_lossy().into_owned());
        let mut sub = now.artist.to_string();
        if let Some(preset) = preset {
            if !sub.is_empty() {
                sub.push_str(" · ");
            }
            sub.push_str(&preset);
        }
        Some(
            div()
                .absolute()
                .left(dp(16.0))
                .bottom(dp(16.0))
                .max_w(window.viewport_size().width * 0.5)
                .flex()
                .items_center()
                .gap(dp(12.0))
                .py(dp(10.0))
                .pl(dp(10.0))
                .pr(dp(14.0))
                .rounded(dp(10.0))
                .bg(rgba(0x00000080))
                .child(cover(now.cover.clone(), 40.0, 5.0, &now.key, self.pal))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(dp(2.0))
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white())
                                .child(now.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(12.0))
                                .text_color(rgba(0xC9D2D6FF))
                                .child(SharedString::from(sub)),
                        ),
                )
                .into_any_element(),
        )
    }

    fn browser_sheet(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = Arc::clone(self.viz.entries());
        let query = self.field.text(cx);
        self.update_rows(&entries, &query);
        let rows = Arc::clone(&self.rows);
        let current = current_row(&rows, &entries, self.viz.current());
        if self.reveal
            && let Some(row) = current
        {
            self.reveal = false;
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        // The sheet is dark in every theme.
        let pal = Palette::new(true);
        let hint = aulos_core::fl!("viz-search-presets", count = entries.len());
        let this = cx.entity();
        let cancel = this.clone();
        let list = uniform_rows("viz-presets", rows.len(), &self.scroll, {
            let rows = Arc::clone(&rows);
            move |range, _, cx| {
                let accent = cx.accent();
                range
                    .filter_map(|i| {
                        let row = *rows.get(i)?;
                        Some(match row {
                            Row::Category(e) => div()
                                .id(("viz-category", i))
                                .h(dp(BROWSER_ROW_H))
                                .w_full()
                                .px(dp(8.0))
                                .pt(dp(6.0))
                                .text_size(dp(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_3)
                                .child(SharedString::from(entries[e].category.to_uppercase()))
                                .into_any_element(),
                            Row::Preset(e) => {
                                let entry = &entries[e];
                                let path = entry.path.clone();
                                let this = this.clone();
                                let is_current = current == Some(i);
                                let line = div()
                                    .id(("viz-preset", i))
                                    .control(&pal, Role::Button)
                                    .aria_label(entry.name.clone())
                                    .h(dp(BROWSER_ROW_H))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .px(dp(8.0))
                                    .rounded(dp(6.0))
                                    .cursor_pointer()
                                    .text_size(dp(12.5))
                                    .child(
                                        div()
                                            .truncate()
                                            .child(SharedString::from(entry.name.clone())),
                                    );
                                let line = if is_current {
                                    line.bg(gpui::ColorExt::opacity(&accent.fill, 0.14))
                                        .text_color(accent.text_on_dark())
                                } else {
                                    line.text_color(rgba(0xD6D2CAFF))
                                        .hover_style(|s| s.bg(rgba(0xFFFFFF0F)))
                                };
                                line.on_click(move |_, _, cx| {
                                    this.update(cx, |v, cx| v.load(path.clone(), cx));
                                })
                                .into_any_element()
                            }
                        })
                    })
                    .collect()
            }
        });
        let no_match = rows.is_empty().then(|| {
            div()
                .pt(dp(12.0))
                .text_size(dp(12.5))
                .text_color(pal.text_3)
                .child(SharedString::from(aulos_core::fl!("viz-no-match")))
        });
        let action = |id: &'static str, label: String| {
            div()
                .id(id)
                .control(&pal, Role::Button)
                .aria_label(label.clone())
                .h(dp(BROWSER_ROW_H))
                .w_full()
                .flex()
                .items_center()
                .px(dp(8.0))
                .rounded(dp(6.0))
                .cursor_pointer()
                .text_size(dp(12.5))
                .text_color(pal.text_2)
                .hover_style(|s| s.bg(rgba(0xFFFFFF0F)))
                .child(SharedString::from(label))
        };
        // Native: the preset packs live in the settings. Browser: the user's own files, imported
        // right here.
        #[cfg(not(target_arch = "wasm32"))]
        let more = [
            action("viz-more-presets", aulos_core::fl!("viz-get-presets")).on_click(cx.listener(
                |_, _, window, cx| {
                    leave_fullscreen(window);
                    cx.emit(VisualizerEvent::Packs);
                },
            )),
        ];
        #[cfg(target_arch = "wasm32")]
        let more = {
            let mut more = vec![
                action("viz-import-presets", aulos_core::fl!("viz-import-presets"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(VisualizerEvent::ImportPresets))),
            ];
            if aulos_core::visualizer::source::has_imported() {
                more.push(
                    action("viz-forget-presets", aulos_core::fl!("viz-forget-presets")).on_click(
                        cx.listener(|_, _, _, cx| cx.emit(VisualizerEvent::ForgetPresets)),
                    ),
                );
            }
            more
        };
        div()
            .id("viz-browser-sheet")
            .absolute()
            .top(dp(BROWSER_TOP))
            .right(dp(16.0))
            .bottom(dp(16.0))
            .w(dp(BROWSER_W))
            .flex()
            .flex_col()
            .gap(dp(4.0))
            .p(dp(10.0))
            .rounded(dp(10.0))
            .bg(rgba(0x141312DB))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .children(self.compact.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(dp(8.0))
                    .pb(dp(4.0))
                    .child(self.lock_chip(false, cx))
                    .child(self.beat_chip(cx))
            }))
            .child(
                TextField::new(&self.field)
                    .placeholder(hint)
                    .leading(Icon::MagnifyingGlass)
                    .on_cancel(move |window, cx| {
                        cancel.update(cx, |v, cx| {
                            v.escape(window, cx);
                        });
                    }),
            )
            .children(no_match)
            .child(div().flex_1().min_h_0().child(list))
            .children(more)
    }
}

/// The rest of the app has no way out of full screen, so leaving the view ends it.
fn leave_fullscreen(window: &mut Window) {
    if window.is_fullscreen() {
        window.toggle_fullscreen();
    }
}

impl Render for VisualizerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Redraw every frame: the picture moves with the music.
        window.request_animation_frame();
        if let Some(pcm) = &self.pcm {
            self.viz.frame(window, pcm);
            if self.viz.no_gpu() && !std::mem::replace(&mut self.gpu_reported, true) {
                cx.emit(VisualizerEvent::NoGpu);
            }
        }
        if std::mem::take(&mut self.refocus) {
            if self.browser {
                self.field.focus(window, cx);
            } else {
                window.focus(&self.focus, cx);
            }
        }
        let current = self.viz.settings();
        if current.locked != self.saved.locked
            || current.sensitivity != self.saved.sensitivity
            || current.preset != self.saved.preset
        {
            self.saved = current.clone();
            cx.emit(VisualizerEvent::Prefs(self.saved.clone()));
        }

        let idle = self.last_input.elapsed();
        // A held slider keeps the HUD: fading would take it away mid-drag.
        let hud = if self.browser || idle < HUD_HOLD || self.sensitivity.read(cx).dragging() {
            1.0
        } else {
            1.0 - ((idle - HUD_HOLD).as_secs_f32() / HUD_FADE.as_secs_f32()).min(1.0)
        };
        let message = match (self.viz.error(), self.viz.preset_count()) {
            (Some(error), _) => Some(aulos_core::fl!("viz-start-failed", reason = error)),
            (None, 0) if self.pack_status.is_some() => self.pack_status.clone(),
            (None, 0) => {
                let dir = aulos_core::visualizer::presets::user_preset_dir().map_or_else(
                    || aulos_core::fl!("viz-presets-folder"),
                    |dir| dir.display().to_string(),
                );
                Some(aulos_core::fl!("viz-no-presets", dir = dir))
            }
            _ if self.viz.surface().is_none() => Some(aulos_core::fl!("viz-starting")),
            _ => None,
        };
        let layer = (hud > 0.0).then(|| {
            let layer = div().absolute().inset_0();
            let layer = if hud < 1.0 { layer.opacity(hud) } else { layer };
            layer
                .child(self.hud(window, cx))
                .children(self.now_playing(window))
                .children(self.browser.then(|| self.browser_sheet(cx)))
        });
        div()
            .id("visualizer")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgba(0x000000FF))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
                this.last_input = Instant::now();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.last_input = Instant::now()),
            )
            .on_scroll_wheel(cx.listener(|this, _, _, _| this.last_input = Instant::now()))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    this.toggle_fullscreen(window, cx);
                }
            }))
            .children(self.viz.surface())
            .children(message.map(|m| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .px(dp(16.0))
                            .py(dp(10.0))
                            .rounded(dp(10.0))
                            .bg(rgba(0x0000008C))
                            .text_size(dp(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(white())
                            .child(SharedString::from(m)),
                    )
            }))
            .children(layer)
    }
}

/// Lets the user pick preset files and adds them, then shows them in the browser. The browser has
/// no preset folder, so this is how presets of one's own get in.
#[cfg(target_arch = "wasm32")]
pub fn import_presets(cx: &mut Context<AulosApp>) {
    use aulos_core::visualizer::source::import_from_picker;
    cx.spawn(async move |this, cx| {
        let result = import_from_picker().await;
        this.update(cx, |app, cx| match result {
            Ok(imported) => {
                if !imported.presets.is_empty() || imported.textures > 0 {
                    app.visualizer
                        .update(cx, |v, cx| v.rescan(crate::viz::scan(), cx));
                    app.toast(
                        aulos_core::fl!(
                            "viz-toast-imported",
                            presets = imported.presets.len(),
                            textures = imported.textures
                        ),
                        cx,
                    );
                }
                if let Some(reason) = imported.not_saved {
                    app.toast_error(
                        aulos_core::fl!("viz-toast-import-not-saved", reason = reason),
                        cx,
                    );
                }
                if imported.skipped > 0 {
                    app.toast_error(
                        aulos_core::fl!("viz-toast-import-skipped", count = imported.skipped),
                        cx,
                    );
                }
            }
            Err(reason) => {
                app.toast_error(
                    aulos_core::fl!("viz-toast-import-failed", reason = reason),
                    cx,
                );
            }
        })
        .ok();
    })
    .detach();
}

/// Drops the presets imported earlier, here and in the browser's storage, and takes the shorter
/// list.
#[cfg(target_arch = "wasm32")]
pub fn forget_presets(cx: &mut Context<AulosApp>) {
    use aulos_core::visualizer::source::forget_imported;
    cx.spawn(async move |this, cx| {
        let result = forget_imported().await;
        this.update(cx, |app, cx| {
            // The files are gone for this session even when the saved copy could not be cleared.
            app.visualizer
                .update(cx, |v, cx| v.rescan(crate::viz::scan(), cx));
            match result {
                Ok(()) => app.toast(aulos_core::fl!("viz-toast-forgotten"), cx),
                Err(reason) => app.toast_error(
                    aulos_core::fl!("viz-toast-forget-not-saved", reason = reason),
                    cx,
                ),
            }
        })
        .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(names: &[&str]) -> Vec<PresetEntry> {
        names
            .iter()
            .map(|n| PresetEntry::from_path(PathBuf::from(format!("/p/{n}.milk"))))
            .collect()
    }

    #[test]
    fn neighbour_wraps_and_starts_at_the_ends() {
        let list = entries(&["a", "b", "c"]);
        let path = |i: usize| Some(list[i].path.clone());
        assert_eq!(neighbour(&list, Some(&list[2].path), 1), path(0));
        assert_eq!(neighbour(&list, Some(&list[0].path), -1), path(2));
        assert_eq!(neighbour(&list, Some(&list[1].path), 1), path(2));
        assert_eq!(neighbour(&list, None, 1), path(0));
        assert_eq!(neighbour(&list, None, -1), path(2));
        assert_eq!(neighbour(&[], None, 1), None);
    }
}
