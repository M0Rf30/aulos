//! Actions, key bindings and their handlers.
//!
//! Add a shortcut in three steps: declare the action in `actions!` below, bind it in
//! [`bind`] (context `"AulosApp"` unless it belongs to one page or overlay), handle it in
//! [`AulosApp::install_actions`]. Pages are not on the focus path, so keys a page cares about
//! (arrows, Enter) reach it through `views::on_key` (see `views/mod.rs`).

use gpui::{App, Context, InteractiveElement, KeyBinding, Window, actions};

use crate::app::AulosApp;
use crate::route::Route;
use crate::views::{self, PageKey};
use crate::widgets::OpenEditMenu;

actions!(
    aulos,
    [
        TogglePlay,
        /// Escape: closes the topmost thing (dialog, menu, search, sheet, visualizer) or goes
        /// back in the history.
        Back,
        /// Enter: accepts the open dialog, else activates the page's selection.
        Confirm,
        SelectPrevious,
        SelectNext,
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
    ]
);

/// The key bindings of the window.
pub fn bind(cx: &mut App) {
    let app = Some("AulosApp");
    let viz = Some("Visualizer && !EditableText");
    // Printable keys (and Alt+arrows, word moves on some platforms) must reach a focused text
    // field instead. `secondary` is Cmd on macOS and Ctrl elsewhere.
    let typing = Some("AulosApp && !EditableText");
    cx.bind_keys([
        KeyBinding::new("space", TogglePlay, typing),
        KeyBinding::new("escape", Back, app),
        KeyBinding::new("enter", Confirm, app),
        KeyBinding::new("up", SelectPrevious, app),
        KeyBinding::new("down", SelectNext, app),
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
    /// Escape: the topmost layer closes first. Returns `false` when there was nothing to close or
    /// go back to.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.views.mini.on {
            self.set_mini(false, window, cx);
        } else if self.dialog_open() {
            self.close_dialog(cx);
        } else if self.overlays.menu.is_some() {
            self.close_menu(cx);
        } else if !self.search.is_empty(cx) {
            self.clear_search(window, cx);
        } else if self.sheet.is_some() {
            self.close_sheet(cx);
        } else if self.visualizer_open {
            // The browser, then full screen, then the view itself.
            if self.visualizer.update(cx, |v, cx| v.escape(window, cx)) {
                self.set_visualizer(false, cx);
            }
        } else if self.views.expanded.open {
            self.set_expanded(false, cx);
        } else if self.can_go_back() {
            self.go_back(cx);
        } else {
            return false;
        }
        true
    }

    /// Enter: the dialog first, else the page.
    pub fn enter_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_open() {
            self.accept_dialog(window, cx);
        } else {
            views::on_key(self, PageKey::Confirm, cx);
        }
    }

    fn page_key(&mut self, key: PageKey, cx: &mut Context<Self>) {
        if !self.dialog_open() && !self.visualizer_open && !self.views.mini.on {
            views::on_key(self, key, cx);
        }
    }

    /// Wires every action to its handler on the root element.
    pub(crate) fn install_actions<E: InteractiveElement>(
        &self,
        root: E,
        cx: &mut Context<Self>,
    ) -> E {
        root.on_action(cx.listener(|app, _: &TogglePlay, _, cx| {
            if !app.views.mini.on {
                app.toggle_play(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &Back, window, cx| {
            // Unhandled, Android's back button leaves the app (to the home screen).
            if !app.escape(window, cx) {
                cx.propagate();
            }
        }))
        .on_action(cx.listener(|app, _: &Confirm, window, cx| app.enter_key(window, cx)))
        .on_action(cx.listener(|app, _: &SelectPrevious, _, cx| app.page_key(PageKey::Up, cx)))
        .on_action(cx.listener(|app, _: &SelectNext, _, cx| app.page_key(PageKey::Down, cx)))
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
        .on_action(|_: &Quit, _, cx| cx.quit())
        .on_action(cx.listener(|app, _: &OpenEditMenu, window, cx| {
            app.open_edit_menu(window, cx);
        }))
        .on_action(cx.listener(|app, _: &FocusSearch, window, cx| {
            if !app.views.mini.on {
                app.focus_search(window, cx);
            }
        }))
        .on_action(cx.listener(|app, _: &HistoryBack, _, cx| {
            if !app.views.mini.on {
                app.go_back(cx);
            }
        }))
        .on_action(cx.listener(|app, _: &HistoryForward, _, cx| {
            if !app.views.mini.on {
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
        if self.views.mini.on {
            return;
        }
        if let Some(route) = Route::from_digit(n) {
            self.navigate(route, cx);
        }
    }
}
