//! Single-line text input: a styled box around `gpui_ce_elements`' editable text element, which
//! brings selection (keyboard, mouse, double/triple click), clipboard, IME, undo and a blinking
//! caret.
//!
//! Two pieces, like the element itself:
//! * [`InputField`], the state handle a page keeps (in its `State`): read, set, focus, and
//!   subscribe to `TextChanged` through [`InputField::state`];
//! * [`TextField`] / [`search_field`], the element drawn from a handle, with `on_submit` (Enter)
//!   and `on_cancel` (Esc) callbacks.
//!
//! ```ignore
//! let field = InputField::new(cx); // once, e.g. in State::default or enter()
//! cx.subscribe(&field.state(), |app, _, _: &TextChanged, cx| { /* typed */ }).detach();
//! TextField::new(&field).placeholder("Name").on_submit(|window, cx| { /* Enter */ })
//! ```
//!
//! Not supported by the element yet: masked (password) text; `SecretField` builds it on top.

use gpui::ColorExt as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AnyElement, App, Bounds, ElementId, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, LongPressEvent, ParentElement, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, TouchPhase, Window, actions, canvas,
    context::AppContextEntity as _, div,
};
use gpui_ce_elements::editable_text::{
    EditableTextState, StringStorage,
    actions::{DEFAULT_INPUT_CONTEXT, Enter, Redo, Undo, default_bindings},
    text_input,
};

use super::badge::keycap;
use super::icon::{Icon, icon};
use crate::theme::{ThemeExt, dp, font};

actions!(
    aulos_input,
    [
        /// Escape inside a text field: the owner decides (clear, close, cancel).
        InputCancel,
        /// A long press in a text field (touch): the app opens its edit menu, see [`EditMenuRequest`].
        OpenEditMenu
    ]
);

/// The field a long press asks [`OpenEditMenu`] for, and where it is on screen.
#[derive(Clone)]
pub struct EditMenuRequest {
    pub field: InputField,
    pub bounds: Bounds<Pixels>,
}

type Callback = Box<dyn Fn(&mut Window, &mut App) + 'static>;

/// Registers the editing key bindings of every text field. Escape is rebound to
/// [`InputCancel`] so the field's owner (not the element) decides what it means.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(default_bindings().as_keybindings(Some(DEFAULT_INPUT_CONTEXT)));
    cx.bind_keys([gpui::KeyBinding::new(
        "escape",
        InputCancel,
        Some(DEFAULT_INPUT_CONTEXT),
    )]);
    // The browser's clipboard cannot be read synchronously, which is all the `Paste` action
    // does, and a handled key stops the browser's own `paste` event. Unbound, Ctrl+V reaches
    // the page, whose paste event gpui turns into text for the focused field.
    #[cfg(target_arch = "wasm32")]
    cx.bind_keys([gpui::KeyBinding::new(
        "secondary-v",
        gpui::NoAction,
        Some(DEFAULT_INPUT_CONTEXT),
    )]);
}

/// The state behind one text field. Cheap to clone; all clones are the same field.
#[derive(Clone)]
pub struct InputField {
    id: ElementId,
    state: Entity<EditableTextState>,
}

impl InputField {
    pub fn new(cx: &mut App) -> Self {
        Self::from_state(cx.new(|cx| EditableTextState::new(StringStorage::default(), cx)))
    }

    /// A field over an existing editable-text entity (a masked one, see `SecretField`).
    pub fn from_state(state: Entity<EditableTextState>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            id: ElementId::from(("aulos-input", n)),
            state,
        }
    }

    /// The editable-text entity; subscribe to its `TextChanged` event to follow typing.
    pub fn state(&self) -> Entity<EditableTextState> {
        self.state.clone()
    }

    pub fn text(&self, cx: &App) -> String {
        self.state.read(cx).as_str().to_owned()
    }

    pub fn is_empty(&self, cx: &App) -> bool {
        self.state.read(cx).as_str().is_empty()
    }

    /// Replaces the content (the caret goes to the end); emits `TextChanged`.
    pub fn set_text(&self, text: &str, cx: &mut App) {
        self.state.update(cx, |state, cx| state.emplace(text, cx));
    }

    pub fn clear(&self, cx: &mut App) {
        if !self.is_empty(cx) {
            self.set_text("", cx);
        }
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle(cx), cx);
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }
}

/// A bordered single-line field (settings, tag editor, dialogs): 32 dp high, 8 dp corners.
#[derive(IntoElement)]
pub struct TextField {
    field: InputField,
    placeholder: SharedString,
    leading: Option<Icon>,
    /// Show a `/` (idle) or `Esc` (focused) keycap on the right, as the search box does.
    key_hint: bool,
    height: f32,
    trailing: Option<AnyElement>,
    on_submit: Option<Callback>,
    on_cancel: Option<Callback>,
    /// Undo and Redo handled by the field's owner instead of the element.
    history: Option<(Callback, Callback)>,
}

impl TextField {
    pub fn new(field: &InputField) -> Self {
        Self {
            field: field.clone(),
            placeholder: SharedString::default(),
            leading: None,
            key_hint: false,
            height: 32.0,
            trailing: None,
            on_submit: None,
            on_cancel: None,
            history: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn leading(mut self, icon: Icon) -> Self {
        self.leading = Some(icon);
        self
    }

    pub fn key_hint(mut self) -> Self {
        self.key_hint = true;
        self
    }

    /// The box height in dp (48 for the phone search page).
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// An element drawn at the right end of the box (a mode switch).
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    /// Enter pressed in the field.
    pub fn on_submit(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Box::new(handler));
        self
    }

    /// Escape pressed in the field. Without a handler Escape blurs the field.
    pub fn on_cancel(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Box::new(handler));
        self
    }

    /// Undo and Redo run these instead of the element's own history (a masked field, whose
    /// element only knows the mask).
    pub fn edit_history(
        mut self,
        undo: impl Fn(&mut Window, &mut App) + 'static,
        redo: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.history = Some((Box::new(undo), Box::new(redo)));
        self
    }
}

/// The toolbar search box: magnifier, input, keycap hint.
pub fn search_field(field: &InputField, placeholder: impl Into<SharedString>) -> TextField {
    TextField::new(field)
        .placeholder(placeholder)
        .leading(Icon::MagnifyingGlass)
        .key_hint()
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (pal, accent) = (cx.pal(), cx.accent());
        let focused = self.field.is_focused(window, cx);
        let empty = self.field.is_empty(cx);
        let state = self.field.state();
        let field = self.field.clone();
        let on_cancel = self.on_cancel;
        let on_submit = self.on_submit;

        let input = text_input(self.field.id.clone())
            .state(state.downgrade())
            .placeholder(self.placeholder)
            .placeholder_color(gpui::rgb_to_hsla(pal.text_3))
            .caret_color(gpui::rgb_to_hsla(pal.text))
            .selection_color(gpui::rgb_to_hsla(accent.fill.opacity(0.35)))
            .caret_blink_interval_500ms()
            .flex_1()
            .min_w_0()
            .min_h_auto()
            .max_h_auto()
            .whitespace_nowrap()
            .overflow_x_scroll();

        let mut root = div()
            .id((self.field.id.clone(), "field"))
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(8.0))
            .w_full()
            .h(dp(self.height))
            .px(dp(if self.height > 32.0 { 14.0 } else { 10.0 }))
            .rounded(dp(if self.height > 32.0 {
                self.height / 2.0
            } else {
                8.0
            }))
            .bg(pal.surface_2)
            .border_1()
            .border_color(if focused { pal.text } else { pal.input_bd })
            .font_family(font())
            .text_size(dp(if self.height > 32.0 { 16.0 } else { 13.0 }))
            .text_color(pal.text)
            .cursor_text()
            .relative()
            .on_action(move |_: &InputCancel, window, cx| match &on_cancel {
                Some(handler) => handler(window, cx),
                // The open dialog closes, else the app blurs the field.
                None => cx.propagate(),
            })
            .on_action(move |_: &Enter, window, cx| {
                if let Some(handler) = &on_submit {
                    handler(window, cx);
                }
            })
            // A click on the padding focuses the field too.
            .on_click({
                let field = field.clone();
                move |_, window, cx| field.focus(window, cx)
            })
            // Touch has no right click: a long press opens Paste / Select all / Copy / Cut.
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, _| {
                        let field = field.clone();
                        window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                            if !phase.bubble()
                                || event.phase != TouchPhase::Started
                                || window.default_prevented()
                                || !bounds.contains(&event.start_position)
                            {
                                return;
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                            field.focus(window, cx);
                            crate::globals::set_global(
                                cx,
                                EditMenuRequest {
                                    field: field.clone(),
                                    bounds,
                                },
                            );
                            window.dispatch_action(Box::new(OpenEditMenu), cx);
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        if let Some(leading) = self.leading {
            root = root.child(icon(
                leading,
                if self.height > 32.0 { 20.0 } else { 15.0 },
                false,
                pal.text_2,
            ));
        }
        root = root.child(input);
        if self.key_hint
            && (focused || empty)
            && !(cfg!(target_os = "android") || super::gesture::touch_ui())
        {
            root = root.child(keycap(
                if focused {
                    aulos_core::fl!("key-esc")
                } else {
                    "/".to_owned()
                },
                pal,
            ));
        }
        if let Some(trailing) = self.trailing {
            root = root.child(trailing);
        }
        // Captured on the way down, so the element (a descendant) never sees them.
        if let Some((undo, redo)) = self.history {
            root = root
                .capture_action(move |_: &Undo, window, cx| {
                    cx.stop_propagation();
                    undo(window, cx);
                })
                .capture_action(move |_: &Redo, window, cx| {
                    cx.stop_propagation();
                    redo(window, cx);
                });
        }
        root
    }
}
