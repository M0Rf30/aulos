//! Everything that floats above the page: popup menus, modal dialogs, side sheets, toasts.
//!
//! This module holds the *state* and the `AulosApp` methods that pages call to open each of
//! them; drawing lives in `widgets/popup.rs` (menus), `views/overlays.rs` (dialogs),
//! `views/toasts.rs` and `views/chrome.rs` (sheets).

use std::rc::Rc;
use web_time::Instant;

use gpui::{
    AnyElement, Bounds, Context, FocusHandle, Pixels, Point, ScrollHandle, Subscription, Window,
};

use crate::app::AulosApp;
use crate::toast::{ACTION_LIFE, Toast, ToastAction, ToastKind};
use crate::views::zoom::ImageDialog;
use crate::widgets::{EditMenuRequest, Icon, InputField};

/// What a menu entry or dialog button does. Runs once, on the UI thread.
pub type Action = Box<dyn FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>)>;

/// What a prompt dialog does with the text the user entered (trimmed, never empty).
pub type OnSubmit = Box<dyn FnOnce(&mut AulosApp, String, &mut Window, &mut Context<AulosApp>)>;

/// The side sheet that is open, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    Queue,
    Properties,
}

// -- menus -------------------------------------------------------------------------------

/// What trails a menu row's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trailing {
    None,
    /// A shortcut hint such as `Alt ↵`.
    Key(String),
    /// A check mark (a toggled option).
    Check,
}

enum ItemKind {
    /// `None` once taken to run.
    Action(Option<Action>),
    Submenu(Vec<MenuEntry>),
}

/// One selectable row of a menu.
pub struct MenuItem {
    pub icon: Option<Icon>,
    pub label: String,
    pub trailing: Trailing,
    pub enabled: bool,
    pub danger: bool,
    kind: ItemKind,
}

impl MenuItem {
    pub fn new(icon: Option<Icon>, label: impl Into<String>) -> Self {
        Self {
            icon,
            label: label.into(),
            trailing: Trailing::None,
            enabled: true,
            danger: false,
            kind: ItemKind::Action(None),
        }
    }

    /// What picking the row does; the menu closes first.
    pub fn on_select(
        mut self,
        action: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        self.kind = ItemKind::Action(Some(Box::new(action)));
        self
    }

    /// Makes the row open `entries` beside it (hover) instead of acting.
    pub fn submenu(mut self, entries: Vec<MenuEntry>) -> Self {
        self.kind = ItemKind::Submenu(entries);
        self
    }

    pub fn trailing(mut self, trailing: Trailing) -> Self {
        self.trailing = trailing;
        self
    }

    pub fn key(self, hint: impl Into<String>) -> Self {
        self.trailing(Trailing::Key(hint.into()))
    }

    pub fn checked(self, on: bool) -> Self {
        if on {
            self.trailing(Trailing::Check)
        } else {
            self
        }
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn has_submenu(&self) -> bool {
        matches!(self.kind, ItemKind::Submenu(_))
    }

    pub fn submenu_entries(&self) -> Option<&[MenuEntry]> {
        match &self.kind {
            ItemKind::Submenu(entries) => Some(entries),
            ItemKind::Action(_) => None,
        }
    }
}

pub enum MenuEntry {
    Item(MenuItem),
    Separator,
    /// A small caps label over the rows below.
    Heading(String),
}

/// A popup menu under construction: build it, then `AulosApp::open_menu` it.
pub struct Menu {
    pub entries: Vec<MenuEntry>,
    /// Panel width in dp.
    pub width: f32,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            width: 224.0,
        }
    }
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(MenuEntry::Item(item));
        self
    }

    /// A row with an icon that runs `action` when picked.
    pub fn action(
        self,
        icon: Icon,
        label: impl Into<String>,
        action: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) + 'static,
    ) -> Self {
        self.item(MenuItem::new(Some(icon), label).on_select(action))
    }

    pub fn separator(mut self) -> Self {
        // A separator never starts a menu or doubles up.
        if !matches!(self.entries.last(), None | Some(MenuEntry::Separator)) {
            self.entries.push(MenuEntry::Separator);
        }
        self
    }

    pub fn is_empty(&self) -> bool {
        !self.entries.iter().any(|e| matches!(e, MenuEntry::Item(_)))
    }
}

/// Where a menu opens.
#[derive(Clone, Copy, Debug)]
pub enum MenuAnchor {
    /// At a point (a right click): the panel's corner sits there.
    At(Point<Pixels>),
    /// Under a trigger's bounds (a "…" button, a dropdown), left edges aligned.
    Below(Bounds<Pixels>),
}

/// A key that moves the keyboard cursor of an open menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    /// Leaves the submenu.
    Left,
    /// Enters the row's submenu.
    Right,
}

pub struct OpenMenu {
    pub menu: Menu,
    pub anchor: MenuAnchor,
    /// The row of the main panel whose submenu is showing.
    pub sub: Option<usize>,
    /// Which opening this is (a fresh bottom-sheet slide-in on compact layouts).
    pub serial: u64,
    /// The keyboard cursor in the main panel; the pointer moves it too.
    pub cursor: Option<usize>,
    /// The keyboard cursor in the open submenu; `None` while the main panel has it.
    pub sub_cursor: Option<usize>,
    /// Scrolls a long plain list to the cursor.
    pub scroll: ScrollHandle,
    /// The same for a long submenu.
    pub sub_scroll: ScrollHandle,
}

/// The enabled row next to `from` in `entries` (wrapping round), or the first (`forward`) or
/// last one without a `from`. `None` when no row can be picked.
pub fn step_item(entries: &[MenuEntry], from: Option<usize>, forward: bool) -> Option<usize> {
    let n = entries.len();
    let enabled = |ix: usize| matches!(&entries[ix], MenuEntry::Item(item) if item.enabled);
    (1..=n)
        .map(|k| match (from, forward) {
            (Some(from), true) => (from + k) % n,
            (Some(from), false) => (from + n - k % n) % n,
            (None, true) => k - 1,
            (None, false) => n - k,
        })
        .find(|&ix| enabled(ix))
}

impl OpenMenu {
    fn sub_entries(&self, row: usize) -> Option<&[MenuEntry]> {
        match self.menu.entries.get(row)? {
            MenuEntry::Item(item) => item.submenu_entries(),
            _ => None,
        }
    }

    /// Whether the keyboard cursor is in a submenu. On compact layouts the submenu replaces the
    /// list, so there it is whenever one is showing.
    fn in_sub(&self, compact: bool) -> bool {
        if compact {
            self.sub.is_some()
        } else {
            self.sub.is_some() && self.sub_cursor.is_some()
        }
    }

    /// Moves the cursor for an arrow key.
    pub fn navigate(&mut self, key: MenuKey, compact: bool) {
        let forward = key == MenuKey::Down;
        match key {
            MenuKey::Up | MenuKey::Down => {
                if self.in_sub(compact) {
                    let sub = self.sub.and_then(|row| self.sub_entries(row));
                    self.sub_cursor =
                        sub.and_then(|entries| step_item(entries, self.sub_cursor, forward));
                    if let Some(row) = self.sub_cursor {
                        self.sub_scroll.scroll_to_item(row);
                    }
                } else {
                    self.cursor = step_item(&self.menu.entries, self.cursor, forward);
                    if self.sub != self.cursor {
                        self.sub = None;
                    }
                    if let Some(row) = self.cursor {
                        self.scroll.scroll_to_item(row);
                    }
                }
            }
            MenuKey::Right => {
                if !self.in_sub(compact) {
                    self.open_sub();
                }
            }
            MenuKey::Left => {
                if self.in_sub(compact) || self.sub.is_some() {
                    self.sub_cursor = None;
                    self.sub = None;
                }
            }
        }
    }

    /// Opens the submenu of the cursor row, with its first row under the cursor.
    fn open_sub(&mut self) -> bool {
        let Some(row) = self.cursor else {
            return false;
        };
        let Some(entries) = self.sub_entries(row) else {
            return false;
        };
        self.sub_cursor = step_item(entries, None, true);
        if let Some(first) = self.sub_cursor {
            self.sub_scroll.scroll_to_item(first);
        }
        self.sub = Some(row);
        true
    }

    /// Enter: the path of the row to pick, or `None` when it opened a submenu instead.
    pub fn activate(&mut self, compact: bool) -> Option<Vec<usize>> {
        if self.in_sub(compact) {
            return Some(vec![self.sub?, self.sub_cursor?]);
        }
        let row = self.cursor?;
        if self.open_sub() {
            None
        } else {
            Some(vec![row])
        }
    }

    /// The entry at `path` (a row of the panel, then a row of its submenu).
    fn entry_mut(&mut self, path: &[usize]) -> Option<&mut MenuItem> {
        let mut entries = &mut self.menu.entries;
        let mut item = None;
        for (depth, &ix) in path.iter().enumerate() {
            let MenuEntry::Item(found) = entries.get_mut(ix)? else {
                return None;
            };
            if depth + 1 == path.len() {
                item = Some(found);
                break;
            }
            match &mut found.kind {
                ItemKind::Submenu(sub) => entries = sub,
                ItemKind::Action(_) => return None,
            }
        }
        item
    }
}

// -- dialogs -----------------------------------------------------------------------------

pub struct ConfirmDialog {
    pub title: String,
    pub body: String,
    pub confirm: String,
    pub danger: bool,
    pub on_confirm: Option<Action>,
}

pub struct PromptDialog {
    pub title: String,
    pub label: String,
    pub hint: String,
    pub submit: String,
    pub input: InputField,
    pub on_submit: Option<OnSubmit>,
    pub _subscription: Subscription,
}

/// A dialog whose body a page draws itself (`body` runs on every frame while it is open).
#[derive(Clone)]
pub struct CustomDialog {
    pub width: f32,
    pub body: DialogBody,
}

pub type DialogBody = Rc<dyn Fn(&mut AulosApp, &mut Window, &mut Context<AulosApp>) -> AnyElement>;

pub enum Dialog {
    Confirm(ConfirmDialog),
    Prompt(PromptDialog),
    Custom(CustomDialog),
    /// A picture enlarged over the window (see `views/zoom.rs`).
    Image(ImageDialog),
}

// -- state -------------------------------------------------------------------------------

#[derive(Default)]
pub struct Overlays {
    pub menu: Option<OpenMenu>,
    pub dialog: Option<Dialog>,
    /// Holds focus while a dialog is open: Tab cycles inside it.
    pub dialog_focus: Option<FocusHandle>,
    pub toasts: Vec<Toast>,
    next_toast: u64,
    menu_serial: u64,
}

impl AulosApp {
    // -- menus ---------------------------------------------------------------------------

    /// Opens `menu` at `anchor`, replacing any open one. An empty menu is not shown.
    pub fn open_menu(
        &mut self,
        menu: Menu,
        anchor: MenuAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if menu.is_empty() {
            return;
        }
        // Esc and the arrows reach the app, not a text field that had focus; over a dialog the
        // focus stays inside it.
        if self.dialog_open() {
            self.focus_dialog(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        self.overlays.menu_serial += 1;
        self.overlays.menu = Some(OpenMenu {
            menu,
            anchor,
            sub: None,
            serial: self.overlays.menu_serial,
            cursor: None,
            sub_cursor: None,
            scroll: ScrollHandle::new(),
            sub_scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    /// A long press in a text field: Paste / Select all / Copy / Cut under it. The rows refocus
    /// the field and run the editing action on it.
    pub fn open_edit_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_ce_elements::editable_text::actions::{Copy, Cut, Paste, SelectAll};

        let Some(EditMenuRequest { field, bounds }) =
            cx.try_read_global::<EditMenuRequest>().cloned()
        else {
            return;
        };
        let row = |label: String, action: Box<dyn gpui::Action>| {
            let field = field.clone();
            MenuItem::new(None, label).on_select(move |_, window, cx| {
                field.focus(window, cx);
                window.dispatch_action(action, cx);
            })
        };
        let menu = Menu::new()
            .width(176.0)
            .item(row(aulos_core::fl!("edit-paste"), Box::new(Paste)))
            .item(row(aulos_core::fl!("edit-select-all"), Box::new(SelectAll)))
            .item(row(aulos_core::fl!("edit-copy"), Box::new(Copy)))
            .item(row(aulos_core::fl!("edit-cut"), Box::new(Cut)));
        self.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.overlays.menu.take().is_some() {
            cx.notify();
        }
    }

    /// An arrow key in the open menu.
    pub fn menu_navigate(&mut self, key: MenuKey, cx: &mut Context<Self>) {
        let compact = self.compact();
        if let Some(open) = self.overlays.menu.as_mut() {
            open.navigate(key, compact);
            cx.notify();
        }
    }

    /// Enter in the open menu: picks the cursor row, or opens its submenu.
    pub fn menu_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let compact = self.compact();
        let Some(open) = self.overlays.menu.as_mut() else {
            return;
        };
        match open.activate(compact) {
            Some(path) => self.pick_menu_item(&path, window, cx),
            None => cx.notify(),
        }
    }

    /// Picks the row at `path` of the open menu: closes it and runs the row's action.
    pub fn pick_menu_item(&mut self, path: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.overlays.menu.as_mut() else {
            return;
        };
        let action = match open.entry_mut(path) {
            Some(item) if item.enabled => match &mut item.kind {
                ItemKind::Action(action) => action.take(),
                ItemKind::Submenu(_) => None,
            },
            _ => None,
        };
        if let Some(action) = action {
            self.overlays.menu = None;
            action(self, window, cx);
            cx.notify();
        }
    }

    // -- dialogs -------------------------------------------------------------------------

    /// Whether a dialog is open (it takes Esc and Enter first).
    pub fn dialog_open(&self) -> bool {
        self.overlays.dialog.is_some()
    }

    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.overlays.dialog.is_some() {
            self.set_dialog(None);
            cx.notify();
        }
    }

    /// Replaces the open dialog, freeing the texture of a picture that was open.
    fn set_dialog(&mut self, dialog: Option<Dialog>) {
        if let Some(Dialog::Image(old)) = std::mem::replace(&mut self.overlays.dialog, dialog) {
            self.art_stale.extend(old.full);
        }
    }

    /// Asks for confirmation; `on_confirm` runs when the user accepts.
    #[allow(clippy::too_many_arguments)]
    pub fn confirm(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        confirm: impl Into<String>,
        danger: bool,
        on_confirm: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.menu = None;
        self.set_dialog(Some(Dialog::Confirm(ConfirmDialog {
            title: title.into(),
            body: body.into(),
            confirm: confirm.into(),
            danger,
            on_confirm: Some(Box::new(on_confirm)),
        })));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Asks for a line of text; `on_submit` gets it trimmed and non-empty.
    #[allow(clippy::too_many_arguments)]
    pub fn prompt(
        &mut self,
        title: impl Into<String>,
        label: impl Into<String>,
        hint: impl Into<String>,
        submit: impl Into<String>,
        on_submit: impl FnOnce(&mut AulosApp, String, &mut Window, &mut Context<AulosApp>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.menu = None;
        let input = InputField::new(cx);
        self.dialog_focus_handle(cx);
        input.focus(window, cx);
        let subscription = cx.subscribe_in(
            &input.state(),
            window,
            |_, _, _: &gpui_ce_elements::editable_text::TextChanged, _, cx| cx.notify(),
        );
        self.set_dialog(Some(Dialog::Prompt(PromptDialog {
            title: title.into(),
            label: label.into(),
            hint: hint.into(),
            submit: submit.into(),
            input,
            on_submit: Some(Box::new(on_submit)),
            _subscription: subscription,
        })));
        cx.notify();
    }

    /// Opens a dialog whose body the caller draws (see [`CustomDialog`]).
    pub fn open_dialog(
        &mut self,
        dialog: CustomDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.menu = None;
        self.set_dialog(Some(Dialog::Custom(dialog)));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Opens the picture viewer (see `views/zoom.rs`).
    pub(crate) fn open_image_dialog(
        &mut self,
        dialog: ImageDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.menu = None;
        self.set_dialog(Some(Dialog::Image(dialog)));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// The dialog's focus scope, made on first use.
    pub(crate) fn dialog_focus_handle(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.overlays
            .dialog_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Puts focus into the dialog that just opened, so Tab cycles inside it and Esc / Enter
    /// still reach the app's key context.
    fn focus_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.dialog_focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// The open dialog's primary action (Enter, or its button): accepts a confirm, submits
    /// a prompt when it has text, closes a picture.
    pub fn accept_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlays.dialog.take() {
            Some(Dialog::Confirm(mut dialog)) => {
                if let Some(action) = dialog.on_confirm.take() {
                    action(self, window, cx);
                }
            }
            Some(Dialog::Prompt(mut dialog)) => {
                let text = dialog.input.text(cx).trim().to_owned();
                if text.is_empty() {
                    self.overlays.dialog = Some(Dialog::Prompt(dialog));
                } else if let Some(action) = dialog.on_submit.take() {
                    action(self, text, window, cx);
                }
            }
            Some(Dialog::Image(open)) => self.art_stale.extend(open.full),
            other => self.overlays.dialog = other,
        }
        // The action may have opened the next dialog, which took the focus itself.
        if self.overlays.dialog.is_none() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    // -- sheets --------------------------------------------------------------------------

    pub fn open_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        if self.sheet != Some(sheet) {
            self.sheet = Some(sheet);
            cx.notify();
        }
    }

    pub fn close_sheet(&mut self, cx: &mut Context<Self>) {
        if self.sheet.take().is_some() {
            cx.notify();
        }
    }

    /// Opens `sheet`, or closes it when it is the open one (the now bar's toggles).
    pub fn toggle_sheet(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        if self.sheet == Some(sheet) {
            self.close_sheet(cx);
        } else {
            self.open_sheet(sheet, cx);
        }
    }

    // -- toasts --------------------------------------------------------------------------

    pub fn toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.push_toast(text.into(), ToastKind::Info, cx);
    }

    pub fn toast_error(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.push_toast(text.into(), ToastKind::Error, cx);
    }

    /// A toast with an icon, a bold `subject` between `prefix` and `suffix`, and an optional
    /// action chip (e.g. Undo).
    pub fn toast_rich(
        &mut self,
        icon: Icon,
        prefix: impl Into<String>,
        subject: impl Into<String>,
        suffix: impl Into<String>,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) {
        let id = self.push_toast(prefix.into(), ToastKind::Info, cx);
        let has_action = action.is_some();
        if let Some(toast) = self.overlays.toasts.iter_mut().find(|t| t.id == id) {
            toast.icon = Some(icon);
            toast.subject = Some(subject.into());
            toast.suffix = suffix.into();
            if has_action {
                toast.life = ACTION_LIFE;
            }
            toast.action = action;
        }
        if has_action {
            self.schedule_toast_expiry(ACTION_LIFE, cx);
        }
    }

    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.overlays.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    fn push_toast(&mut self, text: String, kind: ToastKind, cx: &mut Context<Self>) -> u64 {
        let overlays = &mut self.overlays;
        overlays.next_toast += 1;
        let id = overlays.next_toast;
        let toast = Toast::new(id, text, kind, Instant::now());
        let life = toast.life;
        Toast::push_capped(&mut overlays.toasts, toast);
        self.schedule_toast_expiry(life, cx);
        cx.notify();
        id
    }

    /// Retires expired toasts once `after` has passed.
    fn schedule_toast_expiry(&self, after: std::time::Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            // Repaint through the fade-out at the end of the toast's life.
            let fade = crate::views::toasts::FADE_OUT;
            cx.background_executor()
                .timer(after.saturating_sub(fade))
                .await;
            let frame = std::time::Duration::from_millis(16);
            let mut left = fade + std::time::Duration::from_millis(50);
            while left > std::time::Duration::ZERO {
                this.update(cx, |app, cx| app.notify_toasts(cx)).ok();
                cx.background_executor().timer(frame).await;
                left = left.saturating_sub(frame);
            }
            this.update(cx, |app, cx| {
                if Toast::retire(&mut app.overlays.toasts, Instant::now()) {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> MenuEntry {
        MenuEntry::Item(MenuItem::new(None, label))
    }

    fn menu() -> OpenMenu {
        let sub = vec![
            MenuEntry::Heading("h".into()),
            item("s0"),
            MenuEntry::Item(MenuItem::new(None, "s1").enabled(false)),
            item("s2"),
        ];
        let entries = vec![
            MenuEntry::Heading("heading".into()),
            item("a"),
            MenuEntry::Separator,
            MenuEntry::Item(MenuItem::new(None, "more").submenu(sub)),
            MenuEntry::Item(MenuItem::new(None, "off").enabled(false)),
            item("z"),
        ];
        OpenMenu {
            menu: Menu {
                entries,
                width: 200.0,
            },
            anchor: MenuAnchor::At(Point::default()),
            sub: None,
            serial: 1,
            cursor: None,
            sub_cursor: None,
            scroll: ScrollHandle::new(),
            sub_scroll: ScrollHandle::new(),
        }
    }

    #[test]
    fn the_cursor_skips_what_cannot_be_picked_and_wraps() {
        let mut open = menu();
        let mut seen = Vec::new();
        for _ in 0..4 {
            open.navigate(MenuKey::Down, false);
            seen.push(open.cursor);
        }
        assert_eq!(seen, [Some(1), Some(3), Some(5), Some(1)]);
        open.navigate(MenuKey::Up, false);
        assert_eq!(open.cursor, Some(5));
        // From nothing, Up lands on the last row.
        let mut open = menu();
        open.navigate(MenuKey::Up, false);
        assert_eq!(open.cursor, Some(5));
    }

    #[test]
    fn right_enters_a_submenu_and_left_leaves_it() {
        let mut open = menu();
        open.cursor = Some(3);
        open.navigate(MenuKey::Right, false);
        assert_eq!((open.sub, open.sub_cursor), (Some(3), Some(1)));
        open.navigate(MenuKey::Down, false);
        assert_eq!(open.sub_cursor, Some(3), "the disabled row is skipped");
        open.navigate(MenuKey::Left, false);
        assert_eq!((open.sub, open.sub_cursor), (None, None));
        assert_eq!(open.cursor, Some(3));
    }

    #[test]
    fn enter_picks_a_row_or_opens_its_submenu() {
        let mut open = menu();
        assert_eq!(open.activate(false), None, "no cursor yet");
        open.cursor = Some(1);
        assert_eq!(open.activate(false), Some(vec![1]));
        open.cursor = Some(3);
        assert_eq!(open.activate(false), None);
        assert_eq!(open.sub, Some(3));
        assert_eq!(open.activate(false), Some(vec![3, 1]));
    }

    #[test]
    fn a_compact_submenu_takes_the_arrows_as_soon_as_it_shows() {
        let mut open = menu();
        open.cursor = Some(3);
        open.sub = Some(3);
        open.navigate(MenuKey::Down, true);
        assert_eq!(open.sub_cursor, Some(1));
        assert_eq!(open.activate(true), Some(vec![3, 1]));
    }
}
