//! A text field whose content is masked (passwords, API secrets).
//!
//! The editable-text element has no masking, so the field keeps the real text on the side and
//! hands the element a storage that shows one bullet per character: selecting, copying and
//! navigating work on the bullets, and only [`SecretField::text`] returns the real text.
//! Draw it with `TextField::new(secret.input())`.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{App, AppContext as _};
use gpui_ce_elements::editable_text::{EditableTextState, UnicodeTextStorage};

use super::input::InputField;

const BULLET: char = '\u{2022}';
/// The bullet's length in UTF-8: bullet offsets are always multiples of it.
const BULLET_LEN: usize = BULLET.len_utf8();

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
        self.masked.len() / BULLET_LEN
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str) {
        let mut real = self.real.borrow_mut();
        let byte_of = |chars: usize| {
            real.char_indices()
                .nth(chars)
                .map_or(real.len(), |(at, _)| at)
        };
        let (start, end) = (
            byte_of(range.start / BULLET_LEN),
            byte_of(range.end / BULLET_LEN),
        );
        real.replace_range(start..end, text);
        self.masked = BULLET.to_string().repeat(real.chars().count());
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

    #[test]
    fn edits_map_bullet_offsets_to_real_characters() {
        let mut s = storage();
        s.replace_range(0..0, "añb");
        assert_eq!(s.content_utf8(), "\u{2022}".repeat(3));
        assert_eq!(s.len_utf16(), 3);
        // Delete the middle (multi-byte) character: bullet 1.
        s.replace_range(BULLET_LEN..2 * BULLET_LEN, "");
        assert_eq!(*s.real.borrow(), "ab");
        // Insert at the end.
        let end = s.masked.len();
        s.replace_range(end..end, "z!");
        assert_eq!(*s.real.borrow(), "abz!");
        assert_eq!(s.len_utf16(), 4);
        // Replace everything, as `set_text` does.
        let all = s.masked.len();
        s.replace_range(0..all, "x");
        assert_eq!(*s.real.borrow(), "x");
    }
}
