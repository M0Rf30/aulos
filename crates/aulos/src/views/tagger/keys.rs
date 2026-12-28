//! The tag editor's keyboard flow: save, undo/redo, select all, and moving between the field
//! rows with Tab, Shift+Tab, Up/Down and Enter.
//!
//! The page root carries the key context `TaggerPage` and a focus handle (pages are otherwise
//! not on the focus path), so these bindings work whether a field or nothing is focused. The
//! ones that would steal editing keys (undo, select all, Tab) are off while a text field
//! is focused: the field's own undo and selection apply there. Tab also leaves a focused button
//! to the app's own focus order.

use aulos_core::tagger::TaggerMessage;
use gpui::{App, Context, Div, InteractiveElement, KeyBinding, Stateful, Window, actions};
use gpui_ce_elements::editable_text::actions::Tab;

use super::send;
use crate::app::AulosApp;

actions!(
    aulos_tagger,
    [
        /// Ctrl+S: writes the edited tags.
        TaggerSave,
        TaggerUndo,
        TaggerRedo,
        /// Ctrl+A: selects every file.
        TaggerSelectAll,
        /// Tab: focuses the next field row.
        TaggerNextField,
        /// Shift+Tab: focuses the previous field row.
        TaggerPrevField,
    ]
);

/// Key context of the page root.
const CONTEXT: &str = "TaggerPage";

pub fn bind(cx: &mut App) {
    let page = Some(CONTEXT);
    let typing = Some("TaggerPage && !EditableText");
    cx.bind_keys([
        KeyBinding::new("secondary-s", TaggerSave, page),
        KeyBinding::new("secondary-z", TaggerUndo, typing),
        KeyBinding::new("secondary-shift-z", TaggerRedo, typing),
        KeyBinding::new("secondary-y", TaggerRedo, typing),
        KeyBinding::new("secondary-a", TaggerSelectAll, typing),
        KeyBinding::new(
            "tab",
            TaggerNextField,
            Some("TaggerPage && !EditableText && !Control"),
        ),
        KeyBinding::new("shift-tab", TaggerPrevField, Some("TaggerPage && !Control")),
    ]);
}

/// Makes `page` the key context of the editor and routes its actions.
pub(super) fn install(page: Stateful<Div>, cx: &mut Context<AulosApp>) -> Stateful<Div> {
    page.key_context(CONTEXT)
        .on_action(cx.listener(|app, _: &TaggerSave, _, cx| send(app, TaggerMessage::Save, cx)))
        .on_action(cx.listener(|app, _: &TaggerUndo, _, cx| send(app, TaggerMessage::Undo, cx)))
        .on_action(cx.listener(|app, _: &TaggerRedo, _, cx| send(app, TaggerMessage::Redo, cx)))
        .on_action(
            cx.listener(|app, _: &TaggerSelectAll, _, cx| send(app, TaggerMessage::SelectAll, cx)),
        )
        .on_action(
            cx.listener(|app, _: &TaggerNextField, window, cx| {
                move_field(app, window, 1, true, cx)
            }),
        )
        .on_action(
            cx.listener(|app, _: &TaggerPrevField, window, cx| {
                move_field(app, window, -1, true, cx)
            }),
        )
        // A single-line field hands Tab to the page instead of typing it.
        .on_action(cx.listener(|app, _: &Tab, window, cx| move_field(app, window, 1, true, cx)))
        // Up and Down in a field move between fields; anywhere else they belong to the app
        // (the page's `on_key` steps through the files).
        .on_action(
            cx.listener(|app, _: &crate::shortcuts::SelectPrevious, window, cx| {
                if focused_row(app, window, cx).is_some() {
                    move_field(app, window, -1, false, cx);
                } else {
                    cx.propagate();
                }
            }),
        )
        .on_action(
            cx.listener(|app, _: &crate::shortcuts::SelectNext, window, cx| {
                if focused_row(app, window, cx).is_some() {
                    move_field(app, window, 1, false, cx);
                } else {
                    cx.propagate();
                }
            }),
        )
}

/// Puts the keyboard focus on the page itself.
pub(super) fn focus_page(app: &AulosApp, window: &mut Window, cx: &mut App) {
    if let Some(handle) = &app.views.tagger.page_focus {
        window.focus(handle, cx);
    }
}

/// The key of the field row whose input has the focus.
fn focused_row(app: &AulosApp, window: &Window, cx: &App) -> Option<String> {
    app.views.tagger.inputs.iter().find_map(|(id, entry)| {
        let key = id.strip_prefix("f:")?;
        entry.field.is_focused(window, cx).then(|| key.to_owned())
    })
}

/// Focuses the field row `delta` rows from the focused one (the first or last when none is).
/// Past either end it wraps when `wrap`, else the focus leaves the fields. With no field to go
/// to, the key is left to whoever else takes it.
pub(super) fn move_field(
    app: &mut AulosApp,
    window: &mut Window,
    delta: isize,
    wrap: bool,
    cx: &mut Context<AulosApp>,
) {
    let st = &app.session.tagger;
    if !st.selection_editable() {
        cx.propagate();
        return;
    }
    let keys: Vec<&str> = st
        .rows()
        .iter()
        .filter(|r| !r.multiline)
        .map(|r| r.key.as_str())
        .collect();
    if keys.is_empty() {
        cx.propagate();
        return;
    }
    let last = keys.len() as isize - 1;
    let current = focused_row(app, window, cx)
        .and_then(|key| keys.iter().position(|k| *k == key))
        .map(|ix| ix as isize);
    let target = match current {
        None if delta > 0 => Some(0),
        None => Some(last),
        Some(ix) => {
            let next = ix + delta;
            if (0..=last).contains(&next) {
                Some(next)
            } else if wrap {
                Some(next.rem_euclid(last + 1))
            } else {
                None
            }
        }
    };
    match target {
        Some(ix) => {
            let key = keys[ix as usize].to_owned();
            focus_row(app, &key, cx);
        }
        None => {
            window.blur(cx);
            focus_page(app, window, cx);
        }
    }
}

/// Asks the next frame to focus the input of field row `key`, scrolling it into view.
pub(super) fn focus_row(app: &mut AulosApp, key: &str, cx: &mut Context<AulosApp>) {
    let index = app.session.tagger.rows().iter().position(|r| r.key == key);
    if let Some(index) = index {
        app.views
            .tagger
            .rows_scroll
            .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
    }
    app.views.tagger.pending_focus = Some(format!("f:{key}"));
    cx.notify();
}

/// Enter in a field row: on to the next row, or out of the fields after the last.
pub(super) fn submit_row(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    move_field(app, window, 1, false, cx);
}

/// Escape in a field row: takes back what was typed in the open edit and leaves the field.
pub(super) fn cancel_row(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    app.session.tagger.cancel_typing();
    app.views.tagger.typing = None;
    window.blur(cx);
    focus_page(app, window, cx);
    cx.notify();
}
