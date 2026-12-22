//! Actions, key bindings and their handlers.
//!
//! Add a shortcut in three steps: declare the action in `actions!` below, bind it in
//! [`bind`] (context `"AulosApp"` unless it belongs to one page or overlay), handle it in
//! [`AulosApp::install_actions`]. Pages are not on the focus path, so keys a page cares about
//! (arrows, Enter) reach it through `views::on_key` (see `views/mod.rs`).

use gpui::{App, Context, InteractiveElement, KeyBinding, Window, actions};
use web_time::Duration;

use crate::app::AulosApp;
use crate::overlay::{MenuKey, Sheet};
use crate::route::Route;
use crate::views::{self, PageKey};
use crate::widgets::{InputCancel, OpenEditMenu};

actions!(
    aulos,
    [
        TogglePlay,
        /// Escape: closes the topmost thing (menu, dialog, visualizer, sheet, expanded view,
        /// search) or goes back in the history.
        Back,
        /// Enter: accepts the open dialog, else activates the page's selection.
        Confirm,
        SelectPrevious,
        SelectNext,
        /// Ctrl+A: every row of the page's list.
        SelectAllRows,
        PreviousPreset,
        NextPreset,
        ToggleLock,
        /// Visualizer: full screen on or off.
        ToggleFullscreen,
        /// Visualizer: the preset browser.
        TogglePresetBrowser,
        Quit,
        FocusSearch,
        HistoryBack,
        HistoryForward,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleSidebar,
        /// Ctrl+M: the mini player.
        ToggleMini,
        Go1,
        Go2,
        Go3,
        Go4,
        Go5,
        Go6,
        Go7,
        Go8,
        /// Left: seek back 5 seconds.
        SeekBackward,
        /// Right: seek forward 5 seconds.
        SeekForward,
        VolumeUp,
        VolumeDown,
        /// Ctrl+Right: the next track.
        NextTrack,
        /// Ctrl+Left: the previous track.
        PreviousTrack,
        ToggleMute,
        ToggleShuffle,
        CycleRepeat,
        /// Q: the queue sheet.
        ToggleQueue,
        /// N: the expanded now-playing view.
        ToggleNowPlaying,
        /// Tab: the next control.
        FocusNext,
        /// Shift+Tab: the previous control.
        FocusPrevious,
    ]
);

/// How far the arrow keys seek.
const SEEK_STEP: Duration = Duration::from_secs(5);
/// One volume step (of the 0..=1 range).
const VOLUME_STEP: f32 = 0.05;

/// Which layers are up, from the front: they decide who an arrow key or Enter is for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Layers {
    pub menu: bool,
    pub dialog: bool,
    pub mini: bool,
    pub visualizer: bool,
    /// The expanded now-playing view covers the page.
    pub expanded: bool,
}

/// Who gets a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    /// The open popup menu (its cursor).
    Menu,
    /// The open dialog (Enter accepts).
    Dialog,
    /// The page under the toolbar (its list cursor).
    Page,
    /// The player (seek, volume).
    Transport,
    /// Nobody: the key is dropped, so it never acts on something hidden behind.
    Nothing,
}

impl Layers {
    /// A menu or dialog is up: global shortcuts (play, digits, search…) stand down.
    pub fn modal(self) -> bool {
        self.menu || self.dialog
    }

    /// Up / Down.
    pub fn vertical(self) -> Dest {
        if self.menu {
            Dest::Menu
        } else if self.dialog || self.mini || self.visualizer || self.expanded {
            Dest::Nothing
        } else {
            Dest::Page
        }
    }

    /// Enter.
    pub fn enter(self) -> Dest {
        if self.menu {
            Dest::Menu
        } else if self.dialog {
            Dest::Dialog
        } else if self.mini || self.visualizer || self.expanded {
            Dest::Nothing
        } else {
            Dest::Page
        }
    }

    /// Left / Right: a submenu in a menu, else a seek.
    pub fn horizontal(self) -> Dest {
        if self.menu {
            Dest::Menu
        } else if self.dialog {
            Dest::Nothing
        } else {
            Dest::Transport
        }
    }

    /// Whether the player's own shortcuts (mute, shuffle, volume…) apply.
    pub fn transport(self) -> bool {
        !self.modal()
    }

    /// Whether page navigation (digits, history, search) applies.
    pub fn navigation(self) -> bool {
        !self.modal() && !self.mini
    }
}

/// The key bindings of the window.
pub fn bind(cx: &mut App) {
    let app = Some("AulosApp");
    let viz = Some("Visualizer && !EditableText");
    // Printable keys (and Alt+arrows, word moves on some platforms) must reach a focused text
    // field instead. `secondary` is Cmd on macOS and Ctrl elsewhere.
    let typing = Some("AulosApp && !EditableText");
    // A focused button (`Control`) turns Space and Enter into its own click, so those two keys
    // are left to it.
    let space = Some("AulosApp && !EditableText && !Control");
    let enter = Some("AulosApp && !Control");
    cx.bind_keys([
        KeyBinding::new("space", TogglePlay, space),
        KeyBinding::new("escape", Back, app),
        KeyBinding::new("enter", Confirm, enter),
        KeyBinding::new("up", SelectPrevious, app),
        KeyBinding::new("down", SelectNext, app),
        KeyBinding::new("secondary-a", SelectAllRows, typing),
        KeyBinding::new("tab", FocusNext, app),
        KeyBinding::new("shift-tab", FocusPrevious, app),
        KeyBinding::new("left", SeekBackward, typing),
        KeyBinding::new("right", SeekForward, typing),
        KeyBinding::new("secondary-up", VolumeUp, typing),
        KeyBinding::new("secondary-down", VolumeDown, typing),
        KeyBinding::new("secondary-right", NextTrack, typing),
        KeyBinding::new("secondary-left", PreviousTrack, typing),
        KeyBinding::new("m", ToggleMute, typing),
        KeyBinding::new("s", ToggleShuffle, typing),
        KeyBinding::new("r", CycleRepeat, typing),
        KeyBinding::new("q", ToggleQueue, typing),
        KeyBinding::new("n", ToggleNowPlaying, typing),
        KeyBinding::new("left", PreviousPreset, viz),
        KeyBinding::new("right", NextPreset, viz),
        KeyBinding::new("l", ToggleLock, viz),
        KeyBinding::new("f", ToggleFullscreen, viz),
        KeyBinding::new("p", TogglePresetBrowser, viz),
        KeyBinding::new("/", FocusSearch, typing),
        KeyBinding::new("secondary-f", FocusSearch, app),
        KeyBinding::new("alt-left", HistoryBack, typing),
        KeyBinding::new("alt-right", HistoryForward, typing),
        KeyBinding::new("secondary-=", ZoomIn, app),
        KeyBinding::new("secondary-+", ZoomIn, app),
        KeyBinding::new("secondary--", ZoomOut, app),
        KeyBinding::new("secondary-0", ZoomReset, app),
        KeyBinding::new("secondary-b", ToggleSidebar, app),
        KeyBinding::new("secondary-m", ToggleMini, app),
        KeyBinding::new("1", Go1, typing),
        KeyBinding::new("2", Go2, typing),
        KeyBinding::new("3", Go3, typing),
        KeyBinding::new("4", Go4, typing),
        KeyBinding::new("5", Go5, typing),
        KeyBinding::new("6", Go6, typing),
        KeyBinding::new("7", Go7, typing),
        KeyBinding::new("8", Go8, typing),
        KeyBinding::new("secondary-q", Quit, None),
    ]);
    views::tagger::bind_keys(cx);
}

impl AulosApp {
    /// Which layers are up right now.
    pub fn layers(&self) -> Layers {
        Layers {
            menu: self.overlays.menu.is_some(),
            dialog: self.dialog_open(),
            mini: self.views.mini.on,
            visualizer: self.visualizer_open,
            expanded: self.views.expanded.open,
        }
    }

    /// Escape: the topmost layer closes first. Returns `false` when there was nothing to close or
    /// go back to.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // A menu opened from a dialog sits above it, so the menu goes first.
        if self.overlays.menu.is_some() {
            self.close_menu(cx);
        } else if self.dialog_open() {
            self.close_dialog(cx);
        } else if self.views.mini.on {
            self.set_mini(false, window, cx);
        } else if self.visualizer_open {
            // The browser, then full screen, then the view itself.
            if self.visualizer.update(cx, |v, cx| v.escape(window, cx)) {
                self.set_visualizer(false, cx);
            }
        } else if self.sheet.is_some() {
            self.close_sheet(cx);
        } else if self.views.expanded.open {
            if !self.dismiss_expanded_layer(window, cx) {
                self.set_expanded(false, cx);
            }
        } else if self.views.chrome.volume_open && self.narrow() && !self.compact() {
            self.views.chrome.volume_open = false;
            cx.notify();
        } else if !self.search.is_empty(cx) {
            self.clear_search(window, cx);
        } else if !self.views.selection.is_empty() {
            self.views.selection.clear();
            cx.notify();
        } else if self.can_go_back() {
            self.go_back(cx);
        } else {
            return false;
        }
        true
    }

    /// Enter: the menu's cursor row, else the dialog, else the page.
    pub fn enter_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.layers().enter() {
            Dest::Menu => self.menu_activate(window, cx),
            Dest::Dialog => self.accept_dialog(window, cx),
            Dest::Page => views::on_key(self, PageKey::Confirm, cx),
            Dest::Transport | Dest::Nothing => {}
        }
    }

    /// Up / Down: the menu's cursor, else the page's list cursor.
    fn page_key(&mut self, key: PageKey, cx: &mut Context<Self>) {
        match self.layers().vertical() {
            Dest::Menu => self.menu_navigate(
                if key == PageKey::Up {
                    MenuKey::Up
                } else {
                    MenuKey::Down
                },
                cx,
            ),
            Dest::Page => views::on_key(self, key, cx),
            _ => {}
        }
    }

    /// Left / Right: a menu's submenus, else a seek.
    fn horizontal_key(&mut self, forward: bool, cx: &mut Context<Self>) {
        match self.layers().horizontal() {
            Dest::Menu => self.menu_navigate(
                if forward {
                    MenuKey::Right
                } else {
                    MenuKey::Left
                },
                cx,
            ),
            Dest::Transport => {
                let update = self.session.seek_by(forward, SEEK_STEP);
                self.run(update, cx);
            }
            _ => {}
        }
    }

    /// Steps the volume; the config is written once the key stops repeating, not per press.
    fn nudge_volume(&mut self, delta: f32, cx: &mut Context<Self>) {
        let target = (self.current_volume() + delta).clamp(0.0, 1.0);
        let update = self.session.set_volume(target);
        self.run(update, cx);
        self.volume_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            this.update(cx, |app, _| app.session.commit_volume()).ok();
        }));
    }

    /// Moves focus to the next or previous control; inside a dialog it stays in the dialog.
    fn move_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let trap = self
            .overlays
            .dialog_focus
            .clone()
            .filter(|_| self.dialog_open());
        let start = window.focused(cx);
        // The first stop landed on outside the dialog: seeing it again means a full cycle.
        let mut first = None;
        loop {
            if forward {
                window.focus_next(cx);
            } else {
                window.focus_prev(cx);
            }
            let Some(dialog) = &trap else { break };
            if dialog.contains_focused(window, cx) {
                break;
            }
            // Nothing takes the focus: there is no cycle to follow.
            let Some(now) = window.focused(cx) else { break };
            if first.is_none() {
                first = Some(now);
            } else if first == Some(now) {
                if let Some(start) = &start {
                    window.focus(start, cx);
                }
                break;
            }
        }
    }

    /// Wires every action to its handler on the root element.
    pub(crate) fn install_actions<E: InteractiveElement>(
        &self,
        root: E,
        cx: &mut Context<Self>,
    ) -> E {
        root.on_action(cx.listener(|app, _: &TogglePlay, _, cx| {
            if app.layers().transport() {
                app.toggle_play(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &SeekBackward, _, cx| app.horizontal_key(false, cx)))
        .on_action(cx.listener(|app, _: &SeekForward, _, cx| app.horizontal_key(true, cx)))
        .on_action(cx.listener(|app, _: &VolumeUp, _, cx| {
            if app.layers().transport() {
                app.nudge_volume(VOLUME_STEP, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &VolumeDown, _, cx| {
            if app.layers().transport() {
                app.nudge_volume(-VOLUME_STEP, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &NextTrack, _, cx| {
            if app.layers().transport() {
                app.next_track(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &PreviousTrack, _, cx| {
            if app.layers().transport() {
                app.previous_track(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &ToggleMute, _, cx| {
            if app.layers().transport() {
                app.toggle_mute(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &ToggleShuffle, _, cx| {
            if app.layers().transport() {
                app.toggle_shuffle(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &CycleRepeat, _, cx| {
            if app.layers().transport() {
                app.cycle_repeat(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &ToggleQueue, _, cx| {
            if !app.layers().navigation() {
                return;
            }
            // The sheet would open unseen under the visualizer.
            if app.visualizer_open {
                app.set_visualizer(false, cx);
                app.open_sheet(Sheet::Queue, cx);
            } else {
                app.toggle_sheet(Sheet::Queue, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &ToggleNowPlaying, _, cx| {
            let layers = app.layers();
            if layers.navigation() && !layers.visualizer {
                let on = !layers.expanded;
                app.set_expanded(on, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &FocusNext, window, cx| app.move_focus(true, window, cx)))
        .on_action(
            cx.listener(|app, _: &FocusPrevious, window, cx| app.move_focus(false, window, cx)),
        )
        .on_action(cx.listener(|app, _: &Back, window, cx| {
            // Unhandled, Android's back button leaves the app (to the home screen).
            if !app.escape(window, cx) {
                cx.propagate();
            }
        }))
        // Esc in a text field that has no cancel of its own.
        .on_action(|_: &InputCancel, window, cx| window.blur(cx))
        .on_action(cx.listener(|app, _: &Confirm, window, cx| app.enter_key(window, cx)))
        .on_action(cx.listener(|app, _: &SelectPrevious, _, cx| app.page_key(PageKey::Up, cx)))
        .on_action(cx.listener(|app, _: &SelectNext, _, cx| app.page_key(PageKey::Down, cx)))
        .on_action(cx.listener(|app, _: &SelectAllRows, _, cx| {
            if app.layers().vertical() == Dest::Page {
                views::select_all(app, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &PreviousPreset, _, cx| {
            app.visualizer.update(cx, |v, cx| v.previous(cx));
        }))
        .on_action(cx.listener(|app, _: &NextPreset, _, cx| {
            app.visualizer.update(cx, |v, cx| v.next(cx));
        }))
        .on_action(cx.listener(|app, _: &ToggleLock, _, cx| {
            app.visualizer.update(cx, |v, cx| v.toggle_lock(cx));
        }))
        .on_action(cx.listener(|app, _: &ToggleFullscreen, window, cx| {
            app.visualizer
                .update(cx, |v, cx| v.toggle_fullscreen(window, cx));
        }))
        .on_action(cx.listener(|app, _: &TogglePresetBrowser, _, cx| {
            app.visualizer.update(cx, |v, cx| v.toggle_browser(cx));
        }))
        .on_action(cx.listener(|app, _: &Quit, window, cx| app.quit_app(window, cx)))
        .on_action(cx.listener(|app, _: &OpenEditMenu, window, cx| {
            app.open_edit_menu(window, cx);
        }))
        .on_action(cx.listener(|app, _: &FocusSearch, window, cx| {
            if app.layers().navigation() {
                app.focus_search(window, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &HistoryBack, _, cx| {
            if app.layers().navigation() {
                app.go_back(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &HistoryForward, _, cx| {
            if app.layers().navigation() {
                app.go_forward(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &ToggleMini, window, cx| {
            let on = !app.views.mini.on;
            app.set_mini(on, window, cx);
        }))
        .on_action(cx.listener(|app, _: &ZoomIn, _, cx| app.step_ui_scale(1, cx)))
        .on_action(cx.listener(|app, _: &ZoomOut, _, cx| app.step_ui_scale(-1, cx)))
        .on_action(cx.listener(|app, _: &ZoomReset, _, cx| app.step_ui_scale(0, cx)))
        .on_action(cx.listener(|app, _: &ToggleSidebar, _, cx| app.toggle_sidebar(cx)))
        .on_action(cx.listener(|app, _: &Go1, _, cx| app.go_digit(1, cx)))
        .on_action(cx.listener(|app, _: &Go2, _, cx| app.go_digit(2, cx)))
        .on_action(cx.listener(|app, _: &Go3, _, cx| app.go_digit(3, cx)))
        .on_action(cx.listener(|app, _: &Go4, _, cx| app.go_digit(4, cx)))
        .on_action(cx.listener(|app, _: &Go5, _, cx| app.go_digit(5, cx)))
        .on_action(cx.listener(|app, _: &Go6, _, cx| app.go_digit(6, cx)))
        .on_action(cx.listener(|app, _: &Go7, _, cx| app.go_digit(7, cx)))
        .on_action(cx.listener(|app, _: &Go8, _, cx| app.go_digit(8, cx)))
    }

    fn go_digit(&mut self, n: u8, cx: &mut Context<Self>) {
        if !self.layers().navigation() {
            return;
        }
        if let Some(route) = Route::from_digit(n) {
            self.reveal_page(cx);
            self.navigate(route, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Dest, Layers};

    #[test]
    fn keys_go_to_the_front_layer() {
        let idle = Layers::default();
        assert_eq!(idle.vertical(), Dest::Page);
        assert_eq!(idle.enter(), Dest::Page);
        assert_eq!(idle.horizontal(), Dest::Transport);

        // A menu over a page: the arrows and Enter are the menu's, not the hidden page's.
        let menu = Layers { menu: true, ..idle };
        assert_eq!(menu.vertical(), Dest::Menu);
        assert_eq!(menu.enter(), Dest::Menu);
        assert_eq!(menu.horizontal(), Dest::Menu);
        assert!(!menu.transport() && !menu.navigation());

        // A menu over a dialog (a dropdown in it) still beats the dialog.
        let both = Layers {
            menu: true,
            dialog: true,
            ..idle
        };
        assert_eq!(both.enter(), Dest::Menu);

        let dialog = Layers {
            dialog: true,
            ..idle
        };
        assert_eq!(dialog.vertical(), Dest::Nothing);
        assert_eq!(dialog.enter(), Dest::Dialog);
        assert_eq!(dialog.horizontal(), Dest::Nothing);
    }

    #[test]
    fn hidden_pages_get_no_keys() {
        for layers in [
            Layers {
                visualizer: true,
                ..Layers::default()
            },
            Layers {
                mini: true,
                ..Layers::default()
            },
            Layers {
                expanded: true,
                ..Layers::default()
            },
        ] {
            assert_eq!(layers.vertical(), Dest::Nothing, "{layers:?}");
            assert_eq!(layers.enter(), Dest::Nothing, "{layers:?}");
            assert_eq!(layers.horizontal(), Dest::Transport, "{layers:?}");
            assert!(layers.transport());
        }
        assert!(
            !Layers {
                mini: true,
                ..Layers::default()
            }
            .navigation()
        );
    }
}
