//! A text field whose content is masked (passwords, API secrets).
//!
//! The editable-text element has no masking, so the field keeps the real text on the side and
//! hands the element a storage that shows one [`MASK`] per byte of the real text: selecting,
//! copying and navigating work on the mask, and only [`SecretField::text`] returns the real text.
//! Draw it with `TextField::new(secret.input())`.
//!
//! The mask is one ASCII byte per real byte because the element places the caret after an edit at
//! `range.start + inserted.len()`, counting the bytes of the inserted (real) text: any other
//! length would leave the caret inside a mask character and the next edit would panic slicing it.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{App, AppContext as _};
use gpui_ce_elements::editable_text::{EditableTextState, UnicodeTextStorage};

use super::input::InputField;

const MASK: &str = "*";

struct MaskedStorage {
    real: Rc<RefCell<String>>,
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

    /// `range` is in mask bytes, which are real bytes; a bound inside a multi-byte real character
    /// (the caret walked into its mask) widens to cover the whole character; an insert there goes
    /// before the character.
    fn replace_range(&mut self, range: Range<usize>, text: &str) {
        let mut real = self.real.borrow_mut();
        let start = real.floor_char_boundary(range.start);
        let end = if range.is_empty() {
            start
        } else {
            real.ceil_char_boundary(range.end)
        };
        real.replace_range(start..end, text);
        self.masked = MASK.repeat(real.len());
        self.version = self.version.wrapping_add(1);
    }
}

/// The handle of a masked field; cheap to clone, all clones are the same field.
#[derive(Clone)]
pub struct SecretField {
    input: InputField,
    real: Rc<RefCell<String>>,
}

impl SecretField {
    pub fn new(cx: &mut App) -> Self {
        let real = Rc::new(RefCell::new(String::new()));
        let storage = MaskedStorage {
            real: real.clone(),
            masked: String::new(),
            version: 0,
        };
        let state = cx.new(|cx| EditableTextState::new(storage, cx));
        Self {
            input: InputField::from_state(state),
            real,
        }
    }

    /// The field to draw (`TextField::new`), to focus and to subscribe to.
    pub fn input(&self) -> &InputField {
        &self.input
    }

    /// The real, unmasked text.
    pub fn text(&self) -> String {
        self.real.borrow().clone()
    }

    pub fn is_empty(&self) -> bool {
        self.real.borrow().is_empty()
    }

    /// Replaces the content; emits `TextChanged`.
    pub fn set_text(&self, text: &str, cx: &mut App) {
        self.input.set_text(text, cx);
    }

    pub fn clear(&self, cx: &mut App) {
        if !self.is_empty() {
            self.set_text("", cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> MaskedStorage {
        MaskedStorage {
            real: Rc::default(),
            masked: String::new(),
            version: 0,
        }
    }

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

    #[test]
    fn typed_characters_keep_the_caret_on_a_mask_boundary() {
        let mut s = storage();
        let mut caret = 0;
        type_chars(&mut s, &mut caret, "pañ😀w");
        assert_eq!(*s.real.borrow(), "pañ😀w");
        assert_eq!(s.content_utf8(), "*".repeat("pañ😀w".len()));
        assert_eq!(s.len_utf16(), s.content_utf8().len());
        assert_eq!(caret, s.content_utf8().len());
        // Insert in the middle, after "pa".
        let mut caret = 2;
        type_chars(&mut s, &mut caret, "X");
        assert_eq!(*s.real.borrow(), "paXñ😀w");
    }

    #[test]
    fn a_range_inside_a_multi_byte_character_covers_all_of_it() {
        let mut s = storage();
        s.replace_range(0..0, "añb");
        // Backspace with the caret between the two mask bytes of "ñ".
        s.replace_range(1..2, "");
        assert_eq!(*s.real.borrow(), "ab");
        // Typing there inserts before the character.
        s.replace_range(0..0, "ñ");
        s.replace_range(1..1, "z");
        assert_eq!(*s.real.borrow(), "zñab");
        // Replace everything, as `set_text` does.
        let all = s.masked.len();
        s.replace_range(0..all, "x");
        assert_eq!(*s.real.borrow(), "x");
    }
}
