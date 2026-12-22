//! The window's place in the desktop: system tray, close/minimize to the tray, the media
//! session's window commands, and the window geometry kept across launches.
//!
//! gpui-ce can unmap a window (`Window::set_visible`), so the window, the app entity and the
//! event loop never go away: "hiding to the tray" only unmaps the window, and showing it maps
//! it again.

use std::time::Duration;

use aulos_core::config::Config;
use aulos_core::mpris::{MprisCommand, MprisEvent};
use gpui::{
    Bounds, Context, Subscription, Task, Window, WindowBounds, WindowVisibility, point, px, size,
};

use crate::app::{AulosApp, Incoming};
use crate::route::Route;
use crate::tray::{self, TrayCommand, TrayEvent, TrayIcon};

/// Whether the Tag editor exists: it writes to files a browser cannot reach. Every entry to it is
/// hidden when not. (The Converter has its own way to files there.)
pub const TAG_EDITOR: bool = cfg!(not(target_arch = "wasm32"));

/// Smallest window restored from the settings (the window's own minimum size).
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))] // the OS sizes it
pub const MIN_WINDOW_SIZE: [f32; 2] = [480.0, 400.0];

/// Window size of a first launch.
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
const DEFAULT_SIZE: [f32; 2] = [1180.0, 760.0];

/// How long the window geometry must stay unchanged before it is saved: a drag-resize costs
/// one save, not one per frame.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// The system tray icon of "close/minimize to tray".
#[derive(Default)]
pub enum TrayState {
    /// No option wants it.
    #[default]
    Off,
    /// Registering with the desktop.
    Starting,
    /// Registered. `online`: a tray host is displaying it.
    Active { icon: TrayIcon, online: bool },
    /// Registering failed: closing quits as usual until an option is switched off and on again.
    Failed,
}

/// What a close request of the window turns into.
#[derive(Debug, PartialEq, Eq)]
pub enum CloseOutcome {
    /// The window closes, and with it the app.
    Close,
    /// The window is hidden in the tray and the app stays.
    HideToTray,
}

impl CloseOutcome {
    /// `quitting`: the user chose to quit (tray menu, MPRIS). `tray_holds`: a tray icon is
    /// showing, so a hidden window cannot be lost.
    pub fn of(quitting: bool, close_to_tray: bool, tray_holds: bool) -> Self {
        if !quitting && close_to_tray && tray_holds {
            Self::HideToTray
        } else {
            Self::Close
        }
    }
}

/// Everything the host logic keeps on the app.
#[derive(Default)]
pub struct HostState {
    tray: TrayState,
    /// The "stop after current song" state last pushed to the tray menu.
    tray_stop_after: bool,
    /// The window is hidden in the tray.
    pub window_hidden: bool,
    /// The user chose to quit: a close request is not turned into "hide to the tray".
    quitting: bool,
    /// The visualizer was open when the window was hidden.
    viz_resume: bool,
    /// The geometry in the settings changed and is not saved yet.
    geometry_dirty: bool,
    save_task: Option<Task<()>>,
    subscriptions: Vec<Subscription>,
}

/// Where and how big the first window opens: the saved geometry, else a centred default.
#[cfg_attr(any(target_arch = "wasm32", target_os = "android"), allow(dead_code))]
pub fn initial_bounds(cx: &gpui::App) -> WindowBounds {
    let saved = Config::load()
        .window
        .and_then(|window| window.clamped(MIN_WINDOW_SIZE));
    let Some(saved) = saved else {
        return WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(DEFAULT_SIZE[0]), px(DEFAULT_SIZE[1])),
            cx,
        ));
    };
    let [width, height] = saved.size;
    let size = size(px(width), px(height));
    let bounds = match saved.position {
        Some([x, y]) => Bounds::new(point(px(x), px(y)), size),
        None => Bounds::centered(None, size, cx),
    };
    if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

/// A Wayland client can neither read nor set its position.
fn wayland() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

impl AulosApp {
    /// Binds the host logic to the window: the media session, the close request, focus,
    /// minimize and geometry tracking. Runs once, when the window opens.
    pub(crate) fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::media_session::start(&self.spawner, self.tx.clone(), window);
        self.session.set_window_focused(window.is_window_active());
        #[cfg(target_os = "android")]
        {
            // The system's transport controls feed the same queue as a desktop media key.
            crate::android::media::attach(self.tx.clone());
            crate::android::sync_clipboard(window.is_window_active(), cx);
        }

        let this = cx.entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |app, cx| app.close_requested(window, cx))
        });
        let weak = cx.weak_entity();
        self.host.subscriptions = vec![
            // Every way out (quit action, tray, MPRIS, the last window closing) ends in
            // `cx.quit()`: write the geometry and the debounced settings before the process goes.
            cx.on_app_quit(|app, cx| {
                app.flush_geometry();
                app.session.save_queue_now();
                app.session.config.flush();
                // Running conversions stop at their next checkpoint and delete their partial
                // files; give them a moment to do so before the process goes.
                let converting = app
                    .session
                    .convert
                    .jobs
                    .iter()
                    .any(|j| j.state == aulos_core::convert::JobState::Running);
                app.session.convert.cancel_all();
                let grace =
                    converting.then(|| cx.background_executor().timer(Duration::from_millis(600)));
                async move {
                    if let Some(grace) = grace {
                        grace.await;
                    }
                }
            }),
            cx.observe_window_bounds(window, |app, window, cx| {
                app.track_window_geometry(window, cx);
            }),
            cx.observe_window_activation(window, |app, window, cx| {
                app.session.set_window_focused(window.is_window_active());
                #[cfg(target_os = "android")]
                crate::android::sync_clipboard(window.is_window_active(), cx);
                #[cfg(not(target_os = "android"))]
                let _ = cx;
            }),
            window.observe_window_visibility(move |visibility, window, cx| {
                weak.update(cx, |app, cx| {
                    app.clock_visibility(visibility, cx);
                    if visibility == WindowVisibility::Hidden {
                        app.window_minimized(window, cx);
                    }
                })
                .ok();
            }),
        ];
    }

    // -- window commands -----------------------------------------------------------------

    /// Quits for real, whatever the close setting says.
    pub(crate) fn quit_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ask_about_unsaved_tags(window, cx) {
            self.quit_now(window, cx);
        }
    }

    fn quit_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.quitting = true;
        self.track_window_geometry(window, cx);
        cx.quit();
    }

    /// The window's close button: hides the app in the tray when the setting says so and a tray
    /// icon is showing; otherwise the window closes and the app quits with it. Returns whether
    /// the window may close.
    fn close_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let outcome = CloseOutcome::of(
            self.host.quitting,
            self.session.config.config.close_to_tray,
            self.tray_can_hold_window(),
        );
        match outcome {
            CloseOutcome::HideToTray => {
                self.hide_window(window, cx);
                false
            }
            CloseOutcome::Close if self.ask_about_unsaved_tags(window, cx) => false,
            CloseOutcome::Close => {
                self.track_window_geometry(window, cx);
                true
            }
        }
    }

    /// Quitting would lose tag edits that are not saved: shows the tag editor and asks first.
    /// Accepting quits without coming back here; refusing leaves the app open.
    fn ask_about_unsaved_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.session.tagger.unsaved_count();
        if unsaved == 0 {
            return false;
        }
        // Quit can come from the tray or the media controls while the window is away.
        self.show_window(window, cx);
        self.navigate(Route::Tagger, cx);
        self.confirm(
            aulos_core::fl!("tray-quit"),
            aulos_core::fl!("tagger-ui-discard-banner", count = unsaved),
            aulos_core::fl!("tagger-discard"),
            true,
            Self::quit_now,
            window,
            cx,
        );
        true
    }

    /// The window stopped being presented: with "minimize to tray" on and a tray icon showing,
    /// that is the app hiding in the tray. Wayland has no minimize signal (a window that is
    /// merely off-screen is reported the same way), so it is left alone there.
    fn window_minimized(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.host.window_hidden
            && !wayland()
            && self.session.config.config.minimize_to_tray
            && self.tray_can_hold_window()
        {
            self.hide_window(window, cx);
        }
    }

    /// Hides the app in the tray: the window is unmapped while the session, the media controls
    /// and the tray icon keep running.
    fn hide_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.track_window_geometry(window, cx);
        self.flush_geometry();
        self.host.window_hidden = true;
        // Nothing draws while hidden: stop the visualizer's capture and bring it back on show.
        if self.visualizer_open {
            self.host.viz_resume = true;
            self.set_visualizer(false, cx);
        }
        window.set_visible(false);
        self.tray_window_changed();
    }

    /// Shows, un-minimizes and focuses the window.
    pub(crate) fn show_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host.window_hidden = false;
        window.set_visible(true);
        window.activate();
        if std::mem::take(&mut self.host.viz_resume) {
            self.set_visualizer(true, cx);
        }
        self.tray_window_changed();
        cx.notify();
    }

    /// Carries out a command from the media session: window commands here, playback ones in the
    /// session.
    pub(crate) fn media_command(
        &mut self,
        command: MprisCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            MprisCommand::Raise => self.show_window(window, cx),
            MprisCommand::Quit => self.quit_app(window, cx),
            MprisCommand::OpenUri(uri) => self.open_uris(std::slice::from_ref(&uri), cx),
            command => {
                let update = self.session.apply_mpris_command(command);
                self.run(update, cx);
            }
        }
    }

    /// What the media session and the tray report to the app.
    pub(crate) fn host_event(
        &mut self,
        event: Incoming,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            Incoming::Media(MprisEvent::Ready(handle)) => {
                let update = self.session.connect_media_session(handle);
                self.run(update, cx);
            }
            Incoming::Media(MprisEvent::Command(command)) => {
                self.media_command(command, window, cx)
            }
            Incoming::TrayStarted(Ok(icon)) => {
                icon.set_window_visible(&self.spawner, !self.host.window_hidden);
                self.host.tray = TrayState::Active { icon, online: true };
                // The new menu starts unchecked; the next sync pushes the flag.
                self.host.tray_stop_after = false;
            }
            Incoming::TrayStarted(Err(error)) => {
                log::warn!("system tray unavailable, closing quits as usual: {error}");
                self.host.tray = TrayState::Failed;
            }
            Incoming::Tray(TrayEvent::Command(command)) => self.tray_command(command, window, cx),
            Incoming::Tray(TrayEvent::Offline) => {
                log::warn!("the system tray host went away; showing the window");
                if let TrayState::Active { online, .. } = &mut self.host.tray {
                    *online = false;
                }
                self.show_window(window, cx);
            }
            Incoming::Tray(TrayEvent::Online) => {
                if let TrayState::Active { online, .. } = &mut self.host.tray {
                    *online = true;
                }
            }
            Incoming::Session(_) | Incoming::App(_) => {}
            #[cfg(target_os = "linux")]
            Incoming::Look(_) => {}
        }
    }

    // -- tray ----------------------------------------------------------------------------

    /// Tells the tray menu whether its Show/Hide entry reads "Show".
    fn tray_window_changed(&self) {
        if let TrayState::Active { icon, .. } = &self.host.tray {
            icon.set_window_visible(&self.spawner, !self.host.window_hidden);
        }
    }

    /// A tray icon shown by a desktop's tray host: the only case where hiding the window cannot
    /// lose it.
    fn tray_can_hold_window(&self) -> bool {
        matches!(self.host.tray, TrayState::Active { online: true, .. })
    }

    /// Carries out a tray click or menu entry.
    fn tray_command(&mut self, command: TrayCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            TrayCommand::Toggle => {
                // Hidden in the tray, minimized or covered: bring it up; shown: hide it.
                if self.host.window_hidden || !window.is_visible() {
                    self.show_window(window, cx);
                } else {
                    self.hide_window(window, cx);
                }
            }
            TrayCommand::Quit => self.quit_app(window, cx),
            TrayCommand::PlayPause => self.media_command(MprisCommand::PlayPause, window, cx),
            TrayCommand::Next => self.media_command(MprisCommand::Next, window, cx),
            TrayCommand::Previous => self.media_command(MprisCommand::Previous, window, cx),
            TrayCommand::StopAfter => {
                let effect = self.session.toggle_stop_after();
                self.run(effect, cx);
                self.sync_tray_stop_after();
            }
        }
    }

    /// Keeps the tray menu's "Stop after current song" checkmark in step with the player (it
    /// clears itself when the track ends).
    pub(crate) fn sync_tray_stop_after(&mut self) {
        let on = self.session.stop_after_armed();
        if on != self.host.tray_stop_after
            && let TrayState::Active { icon, .. } = &self.host.tray
        {
            icon.set_stop_after(&self.spawner, on);
            self.host.tray_stop_after = on;
        }
    }

    /// Keeps the tray icon in step with the settings: created when either option is on,
    /// removed when both are off. Without a working tray the window is never hidden, so it
    /// cannot be lost.
    pub(crate) fn sync_tray_icon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = &self.session.config.config;
        let wanted = cfg.close_to_tray || cfg.minimize_to_tray;
        match &self.host.tray {
            TrayState::Off if wanted && tray::SUPPORTED => self.start_tray(),
            TrayState::Active { icon, .. } if !wanted || icon.is_closed() => {
                if wanted {
                    log::warn!("the system tray stopped; closing quits as usual");
                }
                self.stop_tray(if wanted {
                    TrayState::Failed
                } else {
                    TrayState::Off
                });
                if self.host.window_hidden {
                    self.show_window(window, cx);
                }
            }
            TrayState::Failed if !wanted => self.host.tray = TrayState::Off,
            _ => {}
        }
    }

    /// Registers the tray icon with the desktop; the result comes back as
    /// [`Incoming::TrayStarted`]. Smoke runs skip it so they never claim a name on the user's
    /// session bus.
    fn start_tray(&mut self) {
        if std::env::var_os("AULOS_SMOKE").is_some() {
            self.host.tray = TrayState::Failed;
            return;
        }
        self.host.tray = TrayState::Starting;
        let tx = self.tx.clone();
        self.spawner.spawn(async move {
            let events = tx.clone();
            let started = TrayIcon::start(move |event| {
                let _ = events.unbounded_send(Incoming::Tray(event));
            })
            .await;
            let _ = tx.unbounded_send(Incoming::TrayStarted(started));
        });
    }

    /// Removes the tray icon, if it is up, and leaves the tray in state `next`.
    fn stop_tray(&mut self, next: TrayState) {
        if let TrayState::Active { icon, .. } = std::mem::replace(&mut self.host.tray, next) {
            icon.shutdown(&self.spawner);
        }
    }

    // -- window geometry -----------------------------------------------------------------

    /// Keeps `config.window` at the window's size and place, so the next launch opens it there;
    /// saved once the window has settled. A hidden, minimized or full-screen window changes
    /// nothing, and a maximized one only the flag (its size is not the one to come back to).
    pub(crate) fn track_window_geometry(&mut self, window: &Window, cx: &mut Context<Self>) {
        // A phone's window is always the screen, and the browser's is the page: nothing to
        // come back to.
        if cfg!(any(target_os = "android", target_arch = "wasm32")) {
            return;
        }
        // The mini player's size is not the window's: the size to come back to is `mini.saved`.
        if self.views.mini.on
            || self.host.window_hidden
            || !window.is_visible()
            || window.is_fullscreen()
        {
            return;
        }
        let (bounds, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds, false),
            WindowBounds::Maximized(bounds) => (bounds, true),
            WindowBounds::Fullscreen(_) => return,
        };
        let stored = self.session.config.config.window.clone();
        let mut geometry = stored.clone().unwrap_or_default();
        geometry.maximized = maximized;
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        if width > 0.0 && height > 0.0 && (!maximized || stored.is_none()) {
            geometry.size = [width.round(), height.round()];
            geometry.position = (!wayland()).then(|| {
                [
                    f32::from(bounds.origin.x).round(),
                    f32::from(bounds.origin.y).round(),
                ]
            });
        }
        if width > 0.0 && height > 0.0 && stored.as_ref() != Some(&geometry) {
            self.session.config.config.window = Some(geometry);
            self.host.geometry_dirty = true;
            self.host.save_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_DELAY).await;
                this.update(cx, |app, _| app.flush_geometry()).ok();
            }));
        }
    }

    /// Saves the geometry now if it changed since the last save.
    fn flush_geometry(&mut self) {
        self.host.save_task = None;
        if std::mem::take(&mut self.host.geometry_dirty) {
            self.session.config.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_hides_only_with_the_option_and_a_visible_tray() {
        assert_eq!(
            CloseOutcome::of(false, true, true),
            CloseOutcome::HideToTray
        );
        assert_eq!(CloseOutcome::of(false, false, true), CloseOutcome::Close);
        assert_eq!(CloseOutcome::of(false, true, false), CloseOutcome::Close);
        // Quit from the tray or MPRIS must not turn back into a hide.
        assert_eq!(CloseOutcome::of(true, true, true), CloseOutcome::Close);
    }
}
