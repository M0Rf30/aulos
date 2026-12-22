//! A text field whose content is masked (passwords, API secrets).
//!
//! The editable-text element has no masking, so the field keeps the real text on the side and
//! hands the element a storage that shows one [`MASK`] per byte of the real text: selecting,
//! copying and navigating work on the mask, and only [`SecretField::text`] returns the real text.
//! Draw it with [`SecretField::field`].
//!
//! The mask is one ASCII byte per real byte because the element places the caret after an edit at
//! `range.start + inserted.len()`, counting the bytes of the inserted (real) text: any other
//! length would leave the caret inside a mask character and the next edit would panic slicing it.
//!
//! The element's own undo history records the displayed text, so undoing there would put mask
//! characters into the real text. The field keeps its own history of real text instead, and its
//! [`TextField`] runs Undo/Redo on it before the element sees them.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{App, Entity, context::AppContextEntity as _};
use gpui_ce_elements::editable_text::{EditableTextState, UnicodeTextStorage};

use super::input::{InputField, TextField};

const MASK: &str = "*";

/// The real text and its undo history, shared by the storage and the field handle.
#[derive(Default)]
struct Secret {
    text: String,
    undo: Vec<String>,
    redo: Vec<String>,
    /// Where the last edit, a pure insert, ended: an insert there continues the same undo step,
    /// so a typed word undoes at once.
    typing_at: Option<usize>,
    /// Set while the field writes its own text (undo, `set_text`): such edits record no history.
    quiet: bool,
}

impl Secret {
    /// `range` is in mask bytes, which are real bytes; a bound inside a multi-byte real character
    /// (the caret walked into its mask) widens to cover the whole character; an insert there goes
    /// before the character.
    fn replace(&mut self, range: Range<usize>, text: &str) {
        let start = self.text.floor_char_boundary(range.start);
        let end = if range.is_empty() {
            start
        } else {
            self.text.ceil_char_boundary(range.end)
        };
        let insert = start == end;
        if !self.quiet {
            if !(insert && self.typing_at == Some(start)) {
                self.undo.push(self.text.clone());
            }
            self.redo.clear();
        }
        self.text.replace_range(start..end, text);
        self.typing_at = (insert && !self.quiet).then_some(start + text.len());
    }

    /// Moves one step back (`undo`) or forward; returns the text to show, if there was a step.
    fn step(&mut self, undo: bool) -> Option<String> {
        let (from, to) = if undo {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let text = from.pop()?;
        to.push(self.text.clone());
        self.typing_at = None;
        Some(text)
    }
}

struct MaskedStorage {
    secret: Rc<RefCell<Secret>>,
    masked: String,
    version: u16,
}

impl UnicodeTextStorage for MaskedStorage {
    fn version(&self) -> u16 {
        self.version
    }

    fn content_utf8(&self) -> &str {
        &self.masked
    }

    fn len_utf16(&self) -> usize {
        self.masked.len()
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str) {
        let mut secret = self.secret.borrow_mut();
        secret.replace(range, text);
        self.masked = MASK.repeat(secret.text.len());
        self.version = self.version.wrapping_add(1);
    }
}

/// The handle of a masked field; cheap to clone, all clones are the same field.
#[derive(Clone)]
pub struct SecretField {
    input: InputField,
    secret: Rc<RefCell<Secret>>,
}

impl SecretField {
    pub fn new(cx: &mut App) -> Self {
        let secret = Rc::new(RefCell::new(Secret::default()));
        let storage = MaskedStorage {
            secret: secret.clone(),
            masked: String::new(),
            version: 0,
        };
        let state = cx.new(|cx| EditableTextState::new(storage, cx));
        Self {
            input: InputField::from_state(state),
            secret,
        }
    }

    /// The element to draw, with Undo/Redo working on the real text.
    pub fn field(&self) -> TextField {
        let (undo, redo) = (self.clone(), self.clone());
        TextField::new(&self.input).edit_history(
            move |_, cx| undo.step(true, cx),
            move |_, cx| redo.step(false, cx),
        )
    }

    /// The real, unmasked text.
    pub fn text(&self) -> String {
        self.secret.borrow().text.clone()
    }

    /// The editing state, to redraw as the user types.
    pub fn state(&self) -> Entity<EditableTextState> {
        self.input.state()
    }

    pub fn is_empty(&self) -> bool {
        self.secret.borrow().text.is_empty()
    }

    /// Replaces the content and forgets the undo history; emits `TextChanged`.
    pub fn set_text(&self, text: &str, cx: &mut App) {
        self.write_quietly(text, cx);
        let mut secret = self.secret.borrow_mut();
        secret.undo.clear();
        secret.redo.clear();
    }

    pub fn clear(&self, cx: &mut App) {
        if !self.is_empty() {
            self.set_text("", cx);
        }
    }

    fn step(&self, undo: bool, cx: &mut App) {
        let text = self.secret.borrow_mut().step(undo);
        if let Some(text) = text {
            self.write_quietly(&text, cx);
        }
    }

    /// Shows `text` without recording an undo step.
    fn write_quietly(&self, text: &str, cx: &mut App) {
        self.secret.borrow_mut().quiet = true;
        self.input.set_text(text, cx);
        self.secret.borrow_mut().quiet = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Types `text` one character at a time the way the element does: each insert lands at the
    /// caret, which then moves to `start + inserted.len()` (issue #66 crashed on the second key).
    fn type_chars(s: &mut MaskedStorage, caret: &mut usize, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            assert!(s.content_utf8().is_char_boundary(*caret));
            s.replace_range(*caret..*caret, &c);
            *caret += c.len();
        }
    }

    fn storage() -> MaskedStorage {
        MaskedStorage {
            secret: Rc::default(),
            masked: String::new(),
            version: 0,
        }
    }

    fn real(s: &MaskedStorage) -> String {
        s.secret.borrow().text.clone()
    }

    #[test]
    fn typed_characters_keep_the_caret_on_a_mask_boundary() {
        let mut s = storage();
        let mut caret = 0;
        type_chars(&mut s, &mut caret, "pañ😀w");
        assert_eq!(real(&s), "pañ😀w");
        assert_eq!(s.content_utf8(), "*".repeat("pañ😀w".len()));
        assert_eq!(s.len_utf16(), s.content_utf8().len());
        assert_eq!(caret, s.content_utf8().len());
        // Insert in the middle, after "pa".
        let mut caret = 2;
        type_chars(&mut s, &mut caret, "X");
        assert_eq!(real(&s), "paXñ😀w");
    }

    #[test]
    fn a_range_inside_a_multi_byte_character_covers_all_of_it() {
        let mut s = storage();
        s.replace_range(0..0, "añb");
        // Backspace with the caret between the two mask bytes of "ñ".
        s.replace_range(1..2, "");
        assert_eq!(real(&s), "ab");
        // Typing there inserts before the character.
        s.replace_range(0..0, "ñ");
        s.replace_range(1..1, "z");
        assert_eq!(real(&s), "zñab");
        // Replace everything, as `set_text` does.
        let all = s.masked.len();
        s.replace_range(0..all, "x");
        assert_eq!(real(&s), "x");
    }

    #[test]
    fn undo_restores_the_real_text_and_typing_undoes_as_one_step() {
        let mut s = storage();
        let mut caret = 0;
        type_chars(&mut s, &mut caret, "s3cr*t");
        s.replace_range(5..6, ""); // backspace
        // A step, then the quiet write-back `SecretField::step` does.
        let step = |s: &mut MaskedStorage, undo| {
            let text = s.secret.borrow_mut().step(undo)?;
            s.secret.borrow_mut().quiet = true;
            let all = s.masked.len();
            s.replace_range(0..all, &text);
            s.secret.borrow_mut().quiet = false;
            Some(text)
        };
        assert_eq!(step(&mut s, true).as_deref(), Some("s3cr*t"));
        assert_eq!(step(&mut s, true).as_deref(), Some(""));
        assert_eq!(step(&mut s, true), None);
        assert_eq!(step(&mut s, false).as_deref(), Some("s3cr*t"));
        assert_eq!(step(&mut s, false).as_deref(), Some("s3cr*"));
        assert_eq!(real(&s), "s3cr*");
        // A new edit drops the redo steps.
        assert_eq!(step(&mut s, true).as_deref(), Some("s3cr*t"));
        s.replace_range(0..0, "!");
        assert_eq!(step(&mut s, false), None);
        assert_eq!(step(&mut s, true).as_deref(), Some("s3cr*t"));
    }

    #[test]
    fn quiet_writes_record_no_undo_step() {
        let mut s = storage();
        s.secret.borrow_mut().quiet = true;
        s.replace_range(0..0, "saved");
        s.secret.borrow_mut().quiet = false;
        assert_eq!(s.secret.borrow_mut().step(true), None);
        // Typing after a quiet write starts a new step.
        s.replace_range(5..5, "!");
        assert_eq!(s.secret.borrow_mut().step(true).as_deref(), Some("saved"));
    }
}
