// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! The metadata table over a selection of files, and the edits it makes.
//!
//! Picard's metadata box shows one row per field of the union of the
//! selected files' tags, with the value on disk next to the value being
//! built; where the selected files disagree the cell shows a "different
//! values" marker, and typing a value sets it on every selected file. The
//! functions here compute those rows and apply those edits to plain
//! [`Metadata`]; [`super::TaggerState`] drives them for the selection.

use super::file::TagFile;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tagcore::keys::{self, KNOWN_KEYS};
use tagcore::{CoverImage, ImageType, Metadata};

/// What separates the values of a multi-valued field in the editor's text
/// box (`Rock; Electronic`).
pub const SEPARATOR: &str = "; ";

/// Fields that hold a list of values. Every other field is one value, and
/// a `;` inside it is just text (`Title; Part 2`) — unless the file already
/// stores several values for it, in which case it is treated as a list too.
pub const MULTI_VALUED_KEYS: &[&str] = &[
    keys::ARTISTS,
    keys::GENRE,
    keys::COMPOSER,
    keys::LYRICIST,
    keys::CONDUCTOR,
    keys::ARRANGER,
    keys::PRODUCER,
    keys::ENGINEER,
    keys::MIXER,
    keys::REMIXER,
    keys::LABEL,
    keys::CATALOGNUMBER,
    keys::ISRC,
    keys::RELEASECOUNTRY,
    keys::RELEASETYPE,
    keys::MOOD,
    keys::LANGUAGE,
    keys::MUSICBRAINZ_ARTISTID,
    keys::MUSICBRAINZ_ALBUMARTISTID,
    keys::MUSICBRAINZ_LABELID,
    keys::MUSICBRAINZ_WORKID,
];

/// Whether `key` is stored as a list of values.
#[must_use]
pub fn is_multi_valued(key: &str) -> bool {
    MULTI_VALUED_KEYS.contains(&key)
}

/// `values` as the editor's text: joined with [`SEPARATOR`].
#[must_use]
pub fn join_values(values: &[String]) -> String {
    values.join(SEPARATOR)
}

/// The values a field takes from the text typed into its box. `as_list`
/// says the field holds a list already (see [`FieldRow::as_list`]): it stays
/// a list, and a `;` in a single-valued field is just text otherwise.
#[must_use]
pub fn parse_values(key: &str, text: &str, as_list: bool) -> Vec<String> {
    if is_multi_valued(key) || as_list {
        text.split(';')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        let value = text.trim();
        if value.is_empty() {
            Vec::new()
        } else {
            vec![value.to_owned()]
        }
    }
}

/// Normalises a field name typed by the user (trimmed, lowercase); `None`
/// when it can't be a tag name: empty, or containing anything but visible
/// ASCII, or `=` (not representable in Vorbis comments).
#[must_use]
pub fn normalize_key(raw: &str) -> Option<String> {
    let key = raw.trim().to_ascii_lowercase();
    let valid = !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic() && b != b'=');
    valid.then_some(key)
}

/// What a field holds across the selected files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    /// No selected file has the field.
    Empty,
    /// Every selected file has exactly these values.
    Same(Vec<String>),
    /// The selected files disagree.
    Mixed,
}

impl FieldValue {
    /// The editor text: the values joined, empty for `Empty` and `Mixed`.
    #[must_use]
    pub fn display(&self) -> String {
        match self {
            Self::Same(values) => join_values(values),
            Self::Empty | Self::Mixed => String::new(),
        }
    }

    #[must_use]
    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Mixed)
    }

    fn combine<'a>(mut values: impl Iterator<Item = &'a [String]>) -> Self {
        let Some(first) = values.next() else {
            return Self::Empty;
        };
        if values.any(|v| v != first) {
            return Self::Mixed;
        }
        if first.is_empty() {
            Self::Empty
        } else {
            Self::Same(first.to_vec())
        }
    }
}

/// One row of the metadata table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldRow {
    /// The Picard key.
    pub key: String,
    /// The value on disk.
    pub original: FieldValue,
    /// The value being built.
    pub new: FieldValue,
    /// At least one selected file's new value differs from its original.
    pub changed: bool,
    /// A value contains a line break; a one-line box can't edit it without
    /// flattening it, so the view shows it read-only.
    pub multiline: bool,
    /// Typed text is split on `;` into a list: the field is list-valued, or
    /// every selected file that has it already holds several values (one
    /// file's list must not make the others' `Title; Part 2` a list).
    pub as_list: bool,
}

/// The sort position of `key` in the table: well-known fields in
/// [`KNOWN_KEYS`] order, then the rest alphabetically.
fn key_order(key: &str) -> (usize, &str) {
    (
        KNOWN_KEYS
            .iter()
            .position(|k| *k == key)
            .unwrap_or(KNOWN_KEYS.len()),
        key,
    )
}

/// The rating (`0..=5`), a hidden variable the editor shows and edits.
pub const RATING: &str = "~rating";

/// The hidden variables the table lists.
pub const EDITABLE_HIDDEN_KEYS: [&str; 1] = [RATING];

/// Whether the table lists `key`: visible fields and the editable hidden ones.
fn is_listed(key: &str) -> bool {
    !key.starts_with('~') || EDITABLE_HIDDEN_KEYS.contains(&key)
}

/// The keys the table lists for one file, on disk or edited.
fn listed_keys(file: &TagFile) -> impl Iterator<Item = &str> {
    file.original
        .iter()
        .chain(file.edited.iter())
        .map(|(key, _)| key)
        .filter(|key| is_listed(key))
}

/// The table for `files` (the selection): one row per listed key any of
/// them has, on disk or edited, in display order (hidden `~` variables other
/// than the rating are never listed). Read-only files take part in the
/// table (their values show) but are never changed by edits.
#[must_use]
pub fn field_rows(files: &[&TagFile]) -> Vec<FieldRow> {
    let all_keys: BTreeSet<&str> = files.iter().flat_map(|f| listed_keys(f)).collect();
    let mut ordered: Vec<&str> = all_keys.into_iter().collect();
    ordered.sort_by_key(|k| key_order(k));
    ordered
        .into_iter()
        .filter_map(|key| field_row(files, key))
        .collect()
}

/// The row of `key` for `files`; `None` when no file has the key (on disk or
/// edited) or it is not listed.
#[must_use]
pub fn field_row(files: &[&TagFile], key: &str) -> Option<FieldRow> {
    if !is_listed(key)
        || !files
            .iter()
            .any(|f| f.original.contains(key) || f.edited.contains(key))
    {
        return None;
    }
    let holding: Vec<usize> = files
        .iter()
        .map(|f| f.edited.get_all(key).len())
        .filter(|n| *n > 0)
        .collect();
    Some(FieldRow {
        key: key.to_owned(),
        original: FieldValue::combine(files.iter().map(|f| f.original.get_all(key))),
        new: FieldValue::combine(files.iter().map(|f| f.edited.get_all(key))),
        changed: files
            .iter()
            .any(|f| f.edited.get_all(key) != f.original.get_all(key)),
        multiline: files
            .iter()
            .flat_map(|f| f.edited.get_all(key))
            .any(|v| v.contains('\n')),
        as_list: is_multi_valued(key) || (!holding.is_empty() && holding.iter().all(|n| *n > 1)),
    })
}

/// The position of `key` among `rows` (sorted by [`key_order`]), as
/// `Ok(index)` when it has a row, `Err(insertion point)` otherwise.
pub fn row_position(rows: &[FieldRow], key: &str) -> Result<usize, usize> {
    rows.binary_search_by(|row| key_order(&row.key).cmp(&key_order(key)))
}

/// Sets `key` on `edited` from the text typed into its box. The rating takes
/// a whole number `0..=5` and ignores anything else; for every other field an
/// empty text removes it.
pub fn apply_text(edited: &mut Metadata, key: &str, text: &str, as_list: bool) {
    if key == RATING {
        match text.trim() {
            "" => {
                edited.remove(key);
            }
            value => {
                if let Some(rating) = value
                    .parse::<u8>()
                    .ok()
                    .filter(|r| *r <= tagcore::file::MAX_RATING)
                {
                    edited.set(key, rating.to_string());
                }
            }
        }
        return;
    }
    edited.set_all(key, parse_values(key, text, as_list));
}

/// Puts `key` back to what is on disk.
pub fn revert_field(edited: &mut Metadata, original: &Metadata, key: &str) {
    edited.set_all(key, original.get_all(key).iter().cloned());
}

// --- Pictures ---------------------------------------------------------------

/// The picture types offered when adding an image: every Cover Art Archive
/// type, front cover first.
pub const PICTURE_KINDS: [ImageType; 18] = ImageType::ALL;

/// A content hash identifying a picture across files and edits (SipHash
/// of the image bytes).
#[must_use]
pub fn picture_hash(picture: &CoverImage) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    picture.data.hash(&mut hasher);
    hasher.finish()
}

/// Content hashes of pictures, computed once per image buffer.
///
/// Hashing a cover means reading every byte of it, and the table asks for the
/// hash of every picture of every selected file on each refresh. Pictures
/// are shared buffers (`Arc<[u8]>`), so the buffer's address identifies its
/// content for as long as the cache holds a reference to it.
#[derive(Debug, Default)]
pub struct PictureHashes {
    known: HashMap<BufferId, (Arc<[u8]>, u64)>,
}

/// A buffer's address and length.
type BufferId = (usize, usize);

impl PictureHashes {
    fn key(picture: &CoverImage) -> BufferId {
        (
            Arc::as_ptr(&picture.data).cast::<u8>() as usize,
            picture.data.len(),
        )
    }

    /// The hash of `picture` ([`picture_hash`]), computed on first use.
    pub fn hash(&mut self, picture: &CoverImage) -> u64 {
        let key = Self::key(picture);
        if let Some((_, hash)) = self.known.get(&key) {
            return *hash;
        }
        let hash = picture_hash(picture);
        self.known.insert(key, (Arc::clone(&picture.data), hash));
        hash
    }

    /// The hash of `picture` without remembering it.
    #[must_use]
    pub fn peek(&self, picture: &CoverImage) -> u64 {
        self.known
            .get(&Self::key(picture))
            .map_or_else(|| picture_hash(picture), |(_, hash)| *hash)
    }

    /// Forgets the buffers nothing else holds any more.
    pub fn prune(&mut self) {
        self.known
            .retain(|_, (data, _)| Arc::strong_count(data) > 1);
    }
}

/// One distinct picture of the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureRow {
    /// [`picture_hash`] of the image.
    pub hash: u64,
    pub kind: ImageType,
    pub mime: String,
    pub description: String,
    pub bytes: usize,
    /// How many selected files carry it …
    pub files: usize,
    /// … out of this many selected files.
    pub of: usize,
    /// Some file has it now that did not have it on disk.
    pub changed: bool,
}

/// The distinct pictures of the selection's *edited* tags: front cover
/// first, then by type.
#[must_use]
pub fn picture_rows(files: &[&TagFile], hashes: &mut PictureHashes) -> Vec<PictureRow> {
    let mut rows: Vec<PictureRow> = Vec::new();
    let mut index: HashMap<(u64, ImageType), usize> = HashMap::new();
    for file in files {
        // Which pictures are new is only worked out for files whose
        // pictures were touched.
        let touched = file.edited.images != file.original.images;
        let on_disk: Vec<(u64, ImageType)> = if touched {
            file.original
                .images
                .iter()
                .map(|p| (hashes.hash(p), p.kind))
                .collect()
        } else {
            Vec::new()
        };
        for picture in &file.edited.images {
            let hash = hashes.hash(picture);
            let new_here = touched && !on_disk.contains(&(hash, picture.kind));
            match index.get(&(hash, picture.kind)) {
                Some(&i) => {
                    rows[i].files += 1;
                    rows[i].changed |= new_here;
                }
                None => {
                    index.insert((hash, picture.kind), rows.len());
                    rows.push(PictureRow {
                        hash,
                        kind: picture.kind,
                        mime: picture.mime.clone(),
                        description: picture.description.clone(),
                        bytes: picture.data.len(),
                        files: 1,
                        of: files.len(),
                        changed: new_here,
                    });
                }
            }
        }
    }
    rows.sort_by_key(|r| (r.kind != ImageType::Front, r.kind, r.hash));
    rows
}

/// Wraps image bytes as a picture of `kind`; rejects anything that isn't a
/// recognisable image.
pub fn picture_from_bytes(data: Vec<u8>, kind: ImageType) -> Result<CoverImage, String> {
    let mime = tagcore::image::mime_of("", &data);
    if !mime.starts_with("image/") {
        return Err(crate::fl!("tagger-image-unsupported"));
    }
    Ok(CoverImage::new(data, mime, kind, ""))
}

/// Adds `picture`. A front or back cover replaces the existing one of the
/// same type; other types are appended (an identical image of the same type
/// is not added twice).
pub fn add_picture(tags: &mut Metadata, picture: CoverImage) {
    if matches!(picture.kind, ImageType::Front | ImageType::Back) {
        tags.images.retain(|p| p.kind != picture.kind);
    } else if tags.images.contains(&picture) {
        return;
    }
    tags.images.push(picture);
}

/// Removes the picture identified by `hash` and `kind`; whether one was.
pub fn remove_picture(
    tags: &mut Metadata,
    hashes: &mut PictureHashes,
    hash: u64,
    kind: ImageType,
) -> bool {
    let before = tags.images.len();
    tags.images
        .retain(|p| !(p.kind == kind && hashes.hash(p) == hash));
    tags.images.len() != before
}

/// Changes the type of the picture identified by `hash` and `kind`; whether
/// one changed. Like [`add_picture`], a picture that becomes the front or
/// back cover replaces the file's other picture of that type: a file never
/// ends up with two front covers.
pub fn set_picture_kind(
    tags: &mut Metadata,
    hashes: &mut PictureHashes,
    hash: u64,
    kind: ImageType,
    new_kind: ImageType,
) -> bool {
    if kind == new_kind {
        return false;
    }
    let is_target =
        |p: &CoverImage, hashes: &mut PictureHashes| p.kind == kind && hashes.hash(p) == hash;
    if !tags.images.iter().any(|p| is_target(p, hashes)) {
        return false;
    }
    if matches!(new_kind, ImageType::Front | ImageType::Back) {
        tags.images
            .retain(|p| p.kind != new_kind || is_target(p, hashes));
    }
    for p in &mut tags.images {
        if p.kind == kind && hashes.hash(p) == hash {
            p.kind = new_kind;
            p.is_front = new_kind == ImageType::Front;
        }
    }
    true
}

/// Makes `picture` the front cover, keeping every other picture.
pub fn set_front_cover(tags: &mut Metadata, picture: &CoverImage) {
    let mut front = picture.clone();
    front.kind = ImageType::Front;
    front.is_front = true;
    add_picture(tags, front);
    // Keep the front cover first, as players that read one picture expect.
    tags.images.sort_by_key(|p| p.kind != ImageType::Front);
}

/// Puts a downloaded `picture` on the tags: the front cover replaces the
/// front cover, any other type is added like [`add_picture`] does.
pub fn set_cover(tags: &mut Metadata, picture: &CoverImage) {
    if picture.kind == ImageType::Front {
        set_front_cover(tags, picture);
    } else {
        add_picture(tags, picture.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::super::file::testing::*;
    use super::*;

    fn pic(kind: ImageType, byte: u8) -> CoverImage {
        CoverImage::new(vec![0x89, b'P', b'N', b'G', byte], "image/png", kind, "")
    }

    #[test]
    fn a_semicolon_splits_only_list_fields() {
        assert_eq!(
            parse_values(keys::TITLE, "Hello; World", false),
            ["Hello; World"]
        );
        assert_eq!(parse_values(keys::TITLE, "a; b", true), ["a", "b"]);
    }

    #[test]
    fn a_list_in_one_file_does_not_turn_the_others_titles_into_lists() {
        let a = file(1, &[(keys::TITLE, "One")]);
        let mut b = file(2, &[]);
        b.original.add(keys::TITLE, "Two");
        b.original.add(keys::TITLE, "Three");
        b.edited = b.original.clone();
        let rows = field_rows(&[&a, &b]);
        assert!(!rows.iter().find(|r| r.key == keys::TITLE).unwrap().as_list);
        let rows = field_rows(&[&b]);
        assert!(rows.iter().find(|r| r.key == keys::TITLE).unwrap().as_list);
        let genre = file(3, &[(keys::GENRE, "Rock")]);
        assert!(field_rows(&[&genre])[0].as_list, "genre is always a list");
    }

    #[test]
    fn the_rating_is_listed_and_takes_only_zero_to_five() {
        let mut f = file(1, &[(keys::TITLE, "T")]);
        f.original.set(RATING, "3");
        f.edited = f.original.clone();
        let rows = field_rows(&[&f]);
        assert_eq!(rows.last().unwrap().key, RATING);
        // Other hidden variables stay hidden.
        f.original.set("~length", "1000");
        assert!(!field_rows(&[&f]).iter().any(|r| r.key == "~length"));

        let mut tags = f.edited.clone();
        apply_text(&mut tags, RATING, "5", false);
        assert_eq!(tags.get(RATING), Some("5"));
        apply_text(&mut tags, RATING, "9", false);
        assert_eq!(tags.get(RATING), Some("5"), "out of range is ignored");
        apply_text(&mut tags, RATING, "four", false);
        assert_eq!(tags.get(RATING), Some("5"));
        apply_text(&mut tags, RATING, "", false);
        assert_eq!(tags.get(RATING), None);
    }

    #[test]
    fn a_single_row_matches_the_full_table() {
        let mut a = file(1, &[(keys::TITLE, "Old"), (keys::GENRE, "Rock")]);
        a.edited.set(keys::TITLE, "New");
        let b = file(2, &[(keys::TITLE, "Other")]);
        let files = [&a, &b];
        for row in field_rows(&files) {
            assert_eq!(field_row(&files, &row.key), Some(row));
        }
        assert_eq!(field_row(&files, keys::ALBUM), None);
        assert_eq!(field_row(&files, "~length"), None);
    }

    #[test]
    fn picture_hashes_are_computed_once_per_buffer() {
        let p = pic(ImageType::Front, 1);
        let mut hashes = PictureHashes::default();
        let h = hashes.hash(&p);
        assert_eq!(h, picture_hash(&p));
        // A clone shares the buffer: same address, answered from the cache.
        assert_eq!(hashes.peek(&p.clone()), h);
        assert_eq!(hashes.known.len(), 1);
        drop(p);
        hashes.prune();
        assert!(
            hashes.known.is_empty(),
            "unreferenced buffers are forgotten"
        );
    }

    #[test]
    fn splits_multi_valued_fields_on_semicolons() {
        assert_eq!(
            parse_values(keys::GENRE, "Rock;  Electronic ;;Pop", false),
            ["Rock", "Electronic", "Pop"]
        );
        assert_eq!(parse_values(keys::GENRE, "  ", false), Vec::<String>::new());
        assert_eq!(join_values(&["a".into(), "b".into()]), "a; b");
    }

    #[test]
    fn single_valued_fields_keep_their_semicolons() {
        assert_eq!(
            parse_values(keys::TITLE, " Hello; World ", false),
            ["Hello; World"]
        );
        // A field that already holds a list stays a list.
        assert_eq!(parse_values(keys::TITLE, "a; b", true), ["a", "b"]);
    }

    #[test]
    fn typed_values_ignore_stray_separators_and_whitespace() {
        // Nothing but separators and blanks is no value at all.
        for text in ["", " ", ";", " ; ;; ", "\t;\u{a0}"] {
            assert!(
                parse_values(keys::GENRE, text, false).is_empty(),
                "{text:?}"
            );
            assert!(parse_values(keys::TITLE, text.trim_matches(';'), true).is_empty());
        }
        // A single-valued field that holds nothing but blanks is empty too.
        assert!(parse_values(keys::TITLE, " \u{a0} ", false).is_empty());
        // Commas and slashes are text; repeated values are kept as typed.
        assert_eq!(
            parse_values(keys::GENRE, "Drum & Bass, Jungle; AC/DC; Rock; Rock", false),
            ["Drum & Bass, Jungle", "AC/DC", "Rock", "Rock"]
        );
        // Inner spacing and non-ASCII text are untouched.
        assert_eq!(
            parse_values(keys::GENRE, "Música  popular ;日本", false),
            ["Música  popular", "日本"]
        );
    }

    #[test]
    fn rows_are_the_union_of_keys_in_display_order() {
        let a = file(1, &[(keys::ARTIST, "X"), (keys::TITLE, "T")]);
        let mut b = file(2, &[(keys::ALBUM, "A")]);
        b.edited.set("x-custom", "1");
        b.edited.set("~length", "1000");
        let rows = field_rows(&[&a, &b]);
        let order: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(order, ["title", "artist", "album", "x-custom"]);
    }

    #[test]
    fn differing_values_show_as_mixed_and_equal_ones_as_themselves() {
        let a = file(1, &[(keys::ALBUM, "Same"), (keys::TITLE, "One")]);
        let b = file(2, &[(keys::ALBUM, "Same"), (keys::TITLE, "Two")]);
        let rows = field_rows(&[&a, &b]);
        let row = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
        assert_eq!(row("album").new, FieldValue::Same(vec!["Same".into()]));
        assert!(row("title").new.is_mixed());
        assert!(row("title").original.is_mixed());
    }

    #[test]
    fn a_field_only_some_files_have_is_mixed() {
        let a = file(1, &[(keys::GENRE, "Rock")]);
        let b = file(2, &[]);
        let rows = field_rows(&[&a, &b]);
        assert!(rows[0].new.is_mixed());
        // …and a value that is the same absence everywhere is not shown.
        assert!(field_rows(&[&b]).is_empty());
    }

    #[test]
    fn changed_flags_edits_against_disk() {
        let mut a = file(1, &[(keys::TITLE, "Old")]);
        a.edited.set(keys::TITLE, "New");
        a.edited.set(keys::GENRE, "Jazz");
        let rows = field_rows(&[&a]);
        let row = |k: &str| rows.iter().find(|r| r.key == k).unwrap();
        assert!(row("title").changed);
        assert!(row("genre").changed);
        assert_eq!(row("genre").original, FieldValue::Empty);
        assert_eq!(row("title").original.display(), "Old");
        assert_eq!(row("title").new.display(), "New");
    }

    #[test]
    fn applying_text_sets_it_and_empty_text_removes_the_field() {
        let mut tags = Metadata::new();
        apply_text(&mut tags, keys::GENRE, "Rock; Pop", false);
        assert_eq!(tags.get_all(keys::GENRE), ["Rock", "Pop"]);
        apply_text(&mut tags, keys::GENRE, "", true);
        assert!(tags.get(keys::GENRE).is_none());
    }

    #[test]
    fn reverting_a_field_restores_or_removes_it() {
        let original = {
            let mut t = Metadata::new();
            t.set(keys::TITLE, "Old");
            t
        };
        let mut edited = original.clone();
        edited.set(keys::TITLE, "New");
        edited.set(keys::GENRE, "Jazz");
        revert_field(&mut edited, &original, keys::TITLE);
        revert_field(&mut edited, &original, keys::GENRE);
        assert_eq!(edited, original);
    }

    #[test]
    fn key_names_are_normalised_and_validated() {
        assert_eq!(normalize_key("  MyField "), Some("myfield".into()));
        assert_eq!(
            normalize_key("performer:guitar"),
            Some("performer:guitar".into())
        );
        assert_eq!(normalize_key(""), None);
        assert_eq!(normalize_key("a=b"), None);
        assert_eq!(normalize_key("a b"), None);
        assert_eq!(normalize_key("é"), None);
    }

    #[test]
    fn front_and_back_covers_replace_their_own_kind() {
        let mut tags = Metadata::new();
        add_picture(&mut tags, pic(ImageType::Front, 1));
        add_picture(&mut tags, pic(ImageType::Back, 2));
        add_picture(&mut tags, pic(ImageType::Front, 3));
        assert_eq!(tags.images.len(), 2);
        assert!(tags.images.iter().any(|p| p.data.last() == Some(&3)));
        assert!(!tags.images.iter().any(|p| p.data.last() == Some(&1)));
        // Other kinds accumulate but never duplicate.
        add_picture(&mut tags, pic(ImageType::Booklet, 4));
        add_picture(&mut tags, pic(ImageType::Booklet, 5));
        add_picture(&mut tags, pic(ImageType::Booklet, 5));
        assert_eq!(tags.images.len(), 4);
    }

    #[test]
    fn pictures_are_removed_and_retyped_by_content() {
        let mut tags = Metadata::new();
        let p = pic(ImageType::Front, 1);
        let hash = picture_hash(&p);
        let mut hashes = PictureHashes::default();
        tags.images.push(p);
        assert!(set_picture_kind(
            &mut tags,
            &mut hashes,
            hash,
            ImageType::Front,
            ImageType::Back
        ));
        assert_eq!(tags.images[0].kind, ImageType::Back);
        assert!(!remove_picture(
            &mut tags,
            &mut hashes,
            hash,
            ImageType::Front
        ));
        assert!(remove_picture(
            &mut tags,
            &mut hashes,
            hash,
            ImageType::Back
        ));
        assert!(tags.images.is_empty());
    }

    #[test]
    fn retyping_a_picture_to_front_replaces_the_existing_front() {
        let mut tags = Metadata::new();
        let front = pic(ImageType::Front, 1);
        let back = pic(ImageType::Back, 2);
        let back_hash = picture_hash(&back);
        tags.images.push(front);
        tags.images.push(back);
        let mut hashes = PictureHashes::default();
        assert!(set_picture_kind(
            &mut tags,
            &mut hashes,
            back_hash,
            ImageType::Back,
            ImageType::Front
        ));
        assert_eq!(tags.images.len(), 1, "one front cover, never two");
        assert_eq!(tags.images[0].kind, ImageType::Front);
        assert_eq!(tags.images[0].data.last(), Some(&2));
    }

    #[test]
    fn picture_rows_merge_identical_images_and_count_files() {
        let cover = pic(ImageType::Front, 7);
        let mut a = file(1, &[]);
        let mut b = file(2, &[]);
        a.original.images.push(cover.clone());
        a.edited = a.original.clone();
        b.original.images.push(cover);
        b.edited = b.original.clone();
        // File b gets a new back cover.
        b.edited.images.push(pic(ImageType::Back, 9));
        let rows = picture_rows(&[&a, &b], &mut PictureHashes::default());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, ImageType::Front);
        assert_eq!((rows[0].files, rows[0].of), (2, 2));
        assert!(!rows[0].changed);
        assert_eq!((rows[1].files, rows[1].of), (1, 2));
        assert!(rows[1].changed);
    }

    #[test]
    fn set_front_cover_keeps_other_pictures_and_puts_the_front_first() {
        let mut tags = Metadata::new();
        tags.images.push(pic(ImageType::Back, 1));
        set_front_cover(&mut tags, &pic(ImageType::Other, 2));
        assert_eq!(tags.images.len(), 2);
        assert_eq!(tags.images[0].kind, ImageType::Front);
    }

    #[test]
    fn non_images_are_rejected() {
        assert!(picture_from_bytes(b"not an image".to_vec(), ImageType::Front).is_err());
        let png = b"\x89PNG\r\n\x1a\nxxxx".to_vec();
        let p = picture_from_bytes(png, ImageType::Front).unwrap();
        assert_eq!(p.mime, "image/png");
    }
}
