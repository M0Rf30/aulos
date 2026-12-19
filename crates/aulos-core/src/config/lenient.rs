// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reading a settings file one field at a time.
//!
//! A settings file written by a newer Aulos can hold a value this version
//! cannot read (a variant that does not exist yet, a field whose type
//! changed). Rejecting the whole file for that would reset every other
//! setting to its default; instead the fields that read are kept and the
//! others are named, so the caller can keep a copy of the file.

/// The `name: value` entries of the struct body of RON `text` (the part
/// between the outermost parentheses), or `None` if `text` is not shaped like
/// one. Commas inside strings, comments and nested values do not split.
pub(super) fn split_fields(text: &str) -> Option<Vec<&str>> {
    let bytes = text.as_bytes();
    let mut i = skip_trivia(bytes, 0);
    // An optional struct name: `Config(...)`.
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    i = skip_trivia(bytes, i);
    if bytes.get(i) != Some(&b'(') {
        return None;
    }
    i += 1;
    let (mut depth, mut start) = (0usize, i);
    let mut fields = Vec::new();
    while i < bytes.len() {
        match bytes[i] {
            b'"' => i = skip_string(bytes, i),
            b'\'' => i = skip_char(bytes, i),
            b'r' if is_raw_string(bytes, i) => i = skip_raw_string(bytes, i),
            b'/' if matches!(bytes.get(i + 1), Some(b'/' | b'*')) => i = skip_trivia(bytes, i),
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' if depth > 0 => {
                depth -= 1;
                i += 1;
            }
            b')' => {
                push_field(&mut fields, &text[start..i]);
                // Nothing but trivia may follow the body.
                return (skip_trivia(bytes, i + 1) == bytes.len()).then_some(fields);
            }
            b',' if depth == 0 => {
                push_field(&mut fields, &text[start..i]);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    None
}

fn push_field<'a>(fields: &mut Vec<&'a str>, field: &'a str) {
    let field = field.trim();
    // A comment above the field belongs to the file, not to the field.
    let field = field[skip_trivia(field.as_bytes(), 0)..].trim();
    if !field.is_empty() {
        fields.push(field);
    }
}

/// The field name of an entry: `volume: 0.5` -> `volume`.
pub(super) fn field_name(field: &str) -> &str {
    field.split(':').next().unwrap_or(field).trim()
}

/// Past whitespace and `//`, `/* */` comments starting at `i`.
fn skip_trivia(bytes: &[u8], mut i: usize) -> usize {
    loop {
        match bytes.get(i) {
            Some(b) if b.is_ascii_whitespace() => i += 1,
            Some(b'/') if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            Some(b'/') if bytes.get(i + 1) == Some(&b'*') => {
                // RON block comments nest.
                let mut depth = 1;
                i += 2;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            _ => return i,
        }
    }
}

/// Past the quoted string starting at `i`.
fn skip_string(bytes: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Past the character literal starting at `i`.
fn skip_char(bytes: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\'' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Whether `r"`, `r#"`... starts a raw string at `i` (and the `r` is not the
/// end of an identifier).
fn is_raw_string(bytes: &[u8], i: usize) -> bool {
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return false;
    }
    let mut j = i + 1;
    while bytes.get(j) == Some(&b'#') {
        j += 1;
    }
    bytes.get(j) == Some(&b'"')
}

/// Past the raw string starting at `i`.
fn skip_raw_string(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    let mut hashes = 0;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    j += 1;
    while j < bytes.len() {
        if bytes[j] == b'"'
            && bytes.len() > j + hashes
            && bytes[j + 1..=j + hashes].iter().all(|b| *b == b'#')
        {
            return j + 1 + hashes;
        }
        j += 1;
    }
    bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_top_level_commas_only() {
        let text = r##"(
            // a, comment
            music_dirs: ["/a,b", "/c"],
            note: "x, (y",
            window: Some((size: (1.0, 2.0), maximized: false)),
            raw: r#"a,"b"#,
            ch: ',',
            /* nested /* , */ , */
            volume: 0.5,
        )"##;
        let fields = split_fields(text).unwrap();
        let names: Vec<&str> = fields.iter().map(|f| field_name(f)).collect();
        assert_eq!(
            names,
            ["music_dirs", "note", "window", "raw", "ch", "volume"]
        );
        assert_eq!(fields.len(), 6);
    }

    #[test]
    fn a_named_struct_and_trailing_trivia_are_accepted() {
        assert_eq!(split_fields("Config(a: 1, b: 2) // end").unwrap().len(), 2);
        assert!(split_fields("[1, 2]").is_none());
        assert!(split_fields("(a: 1").is_none());
        assert!(split_fields("(a: 1) trailing").is_none());
    }
}
