//! Everything that floats above the page: popup menus, modal dialogs, side sheets, toasts.
//!
//! This module holds the *state* and the `AulosApp` methods that pages call to open each of
//! them; drawing lives in `widgets/popup.rs` (menus), `views/overlays.rs` (dialogs),
//! `views/toasts.rs` and `views/chrome.rs` (sheets).

use std::rc::Rc;
use web_time::Instant;

use gpui::{AnyElement, Bounds, Context, Pixels, Point, Subscription, Window};

use crate::app::AulosApp;
use crate::toast::{ACTION_LIFE, Toast, ToastAction, ToastKind};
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

pub struct OpenMenu {
    pub menu: Menu,
    pub anchor: MenuAnchor,
    /// The row of the main panel whose submenu is showing.
    pub sub: Option<usize>,
    /// Which opening this is (a fresh bottom-sheet slide-in on compact layouts).
    pub serial: u64,
}

impl OpenMenu {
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
}

// -- state -------------------------------------------------------------------------------

#[derive(Default)]
pub struct Overlays {
    pub menu: Option<OpenMenu>,
    pub dialog: Option<Dialog>,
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
        // Esc and the arrows reach the app, not a text field that had focus.
        window.focus(&self.focus, cx);
        self.overlays.menu_serial += 1;
        self.overlays.menu = Some(OpenMenu {
            menu,
            anchor,
            sub: None,
            serial: self.overlays.menu_serial,
        });
        cx.notify();
    }

    /// A long press in a text field: Paste / Select all / Copy / Cut under it. The rows refocus
    /// the field and run the editing action on it.
    pub fn open_edit_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_ce_elements::editable_text::actions::{Copy, Cut, Paste, SelectAll};

        let Some(EditMenuRequest { field, bounds }) = cx.try_global::<EditMenuRequest>().cloned()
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
        if self.overlays.dialog.take().is_some() {
            cx.notify();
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
        self.overlays.dialog = Some(Dialog::Confirm(ConfirmDialog {
            title: title.into(),
            body: body.into(),
            confirm: confirm.into(),
            danger,
            on_confirm: Some(Box::new(on_confirm)),
        }));
        window.focus(&self.focus, cx);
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
        input.focus(window, cx);
        let subscription = cx.subscribe_in(
            &input.state(),
            window,
            |_, _, _: &gpui_ce_elements::editable_text::TextChanged, _, cx| cx.notify(),
        );
        self.overlays.dialog = Some(Dialog::Prompt(PromptDialog {
            title: title.into(),
            label: label.into(),
            hint: hint.into(),
            submit: submit.into(),
            input,
            on_submit: Some(Box::new(on_submit)),
            _subscription: subscription,
        }));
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
        self.overlays.dialog = Some(Dialog::Custom(dialog));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The open dialog's primary action (Enter, or its button): accepts a confirm, submits
    /// a prompt when it has text.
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
                this.update(cx, |_, cx| cx.notify()).ok();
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
