// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Provides localization support for this crate.

pub use i18n_embed::unic_langid::LanguageIdentifier;
use i18n_embed::{
    DefaultLocalizer, LanguageLoader, Localizer,
    fluent::{FluentLanguageLoader, fluent_language_loader},
};
use rust_embed::RustEmbed;
use std::sync::LazyLock;

/// Applies the requested language(s) to requested translations from the `fl!()` macro.
pub fn init(requested_languages: &[LanguageIdentifier]) {
    if let Err(why) = localizer().select(requested_languages) {
        tracing::error!("error while loading fluent localizations: {why}");
    }
    // Newly loaded bundles start with isolation marks; see `LANGUAGE_LOADER`.
    LANGUAGE_LOADER.set_use_isolating(false);
}

/// Where Android's language preferences come from: the host app reads them from the system
/// (Android sets no locale environment variables, which is all the desktop requester knows).
#[cfg(target_os = "android")]
static SYSTEM_LANGUAGES: std::sync::OnceLock<fn() -> Vec<LanguageIdentifier>> =
    std::sync::OnceLock::new();

/// Registers how [`init_from_system`] reads the user's languages on Android, most preferred
/// first. Called once at startup by the host app.
#[cfg(target_os = "android")]
pub fn set_system_languages(source: fn() -> Vec<LanguageIdentifier>) {
    let _ = SYSTEM_LANGUAGES.set(source);
}

/// [`init`] with the desktop's preferred languages (locale environment
/// variables, or the settings portal where there is one), the system's
/// language list on Android, or the browser's `navigator.languages`.
pub fn init_from_system() {
    #[cfg(target_os = "android")]
    let requested = SYSTEM_LANGUAGES.get().map_or_else(
        i18n_embed::DesktopLanguageRequester::requested_languages,
        |source| source(),
    );
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    let requested = i18n_embed::DesktopLanguageRequester::requested_languages();
    #[cfg(target_arch = "wasm32")]
    let requested = i18n_embed::WebLanguageRequester::requested_languages();
    init(&requested);
}

/// [`init`] with `language` (a BCP 47 tag), or the system languages when it
/// is empty or unparsable. Also the way to switch language at runtime.
pub fn init_for(language: &str) {
    match language.parse::<LanguageIdentifier>() {
        Ok(id) if !language.is_empty() => init(&[id]),
        _ => init_from_system(),
    }
}

/// Languages that ship translations, as BCP 47 tags, sorted by tag.
#[must_use]
pub fn available_languages() -> Vec<String> {
    let mut tags: Vec<String> = LANGUAGE_LOADER
        .available_languages(&Localizations)
        .unwrap_or_default()
        .iter()
        .map(ToString::to_string)
        .collect();
    tags.sort();
    tags
}

/// A language's name in that language, for a language picker; the tag itself
/// when unknown.
#[must_use]
pub fn native_name(tag: &str) -> String {
    match tag {
        "en" => "English",
        "it" => "Italiano",
        "nap" => "Napulitano",
        "de" => "Deutsch",
        "fr" => "Français",
        "es" => "Español",
        "pt-BR" => "Português (Brasil)",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "cs" => "Čeština",
        "ro" => "Română",
        "sv" => "Svenska",
        "tr" => "Türkçe",
        "el" => "Ελληνικά",
        "ru" => "Русский",
        "uk" => "Українська",
        "zh-CN" => "简体中文",
        "ja" => "日本語",
        "ko" => "한국어",
        other => other,
    }
    .to_owned()
}

// Get the `Localizer` to be used for localizing this library.
#[must_use]
pub fn localizer() -> Box<dyn Localizer> {
    Box::from(DefaultLocalizer::new(&*LANGUAGE_LOADER, &Localizations))
}

#[derive(RustEmbed)]
#[folder = "../../i18n/"]
struct Localizations;

pub static LANGUAGE_LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let loader: FluentLanguageLoader = fluent_language_loader!();

    loader
        .load_fallback_language(&Localizations)
        .expect("Error while loading fallback language");
    // Interpolated values (counts, names, paths) go straight into labels
    // that are painted as plain text, where Unicode isolation marks would
    // show up as stray glyphs.
    loader.set_use_isolating(false);

    loader
});

/// Request a localized string by ID from the i18n/ directory.
#[macro_export]
macro_rules! fl {
    ($message_id:literal) => {{
        i18n_embed_fl::fl!($crate::i18n::LANGUAGE_LOADER, $message_id)
    }};

    ($message_id:literal, $($args:expr),*) => {{
        i18n_embed_fl::fl!($crate::i18n::LANGUAGE_LOADER, $message_id, $($args), *)
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use fluent_syntax::{ast, parser};
    use std::collections::BTreeMap;

    /// Message id -> its `$variables`, panicking on any syntax error (the
    /// loader would skip a bad entry silently and show English instead).
    fn messages(tag: &str) -> BTreeMap<String, Vec<String>> {
        fn vars(pattern: &ast::Pattern<&str>, out: &mut Vec<String>) {
            for el in &pattern.elements {
                if let ast::PatternElement::Placeable { expression } = el {
                    expr(expression, out);
                }
            }
        }
        fn expr(e: &ast::Expression<&str>, out: &mut Vec<String>) {
            match e {
                ast::Expression::Inline(ast::InlineExpression::VariableReference { id }) => {
                    out.push(id.name.to_owned());
                }
                ast::Expression::Inline(ast::InlineExpression::Placeable { expression }) => {
                    expr(expression, out);
                }
                ast::Expression::Select { selector, variants } => {
                    expr(&ast::Expression::Inline(selector.clone()), out);
                    for v in variants {
                        vars(&v.value, out);
                    }
                }
                ast::Expression::Inline(_) => {}
            }
        }
        let file = Localizations::get(&format!("{tag}/aulos.ftl")).unwrap();
        let text = std::str::from_utf8(&file.data).unwrap();
        let resource = parser::parse(text).unwrap_or_else(|(_, e)| panic!("{tag}: {e:?}"));
        resource
            .body
            .iter()
            .filter_map(|entry| match entry {
                ast::Entry::Message(m) => {
                    let mut v = Vec::new();
                    if let Some(p) = &m.value {
                        vars(p, &mut v);
                    }
                    v.sort();
                    v.dedup();
                    Some((m.id.name.to_owned(), v))
                }
                _ => None,
            })
            .collect()
    }

    /// A translation that drops a message or a placeholder shows English (or
    /// a missing value) to the user; a malformed one fails to parse.
    #[test]
    fn every_translation_has_the_english_messages_and_placeholders() {
        let en = messages("en");
        let langs = available_languages();
        assert!(langs.len() > 1, "only {langs:?}");
        for tag in langs.iter().filter(|t| *t != "en") {
            let tr = messages(tag);
            for (id, vars) in &en {
                assert_eq!(tr.get(id), Some(vars), "{tag}: `{id}`");
            }
            assert_eq!(tr.len(), en.len(), "{tag} has extra messages");
        }
    }

    /// Message ids that are not written as a quoted literal in any `.rs`
    /// file because the code builds them at run time. Each needs a reason.
    const DYNAMIC_IDS: &[&str] = &[];

    fn rust_sources(dir: &std::path::Path, out: &mut String) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !matches!(name, "target" | "dist" | ".git") {
                    rust_sources(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push_str(&std::fs::read_to_string(&path).unwrap());
                out.push('\n');
            }
        }
    }

    /// A message nothing references is dead translation work in every locale.
    #[test]
    fn every_english_message_is_referenced_from_rust() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut src = String::new();
        rust_sources(&crates, &mut src);
        let unused: Vec<String> = messages("en")
            .into_keys()
            .filter(|id| !DYNAMIC_IDS.contains(&id.as_str()) && !src.contains(&format!("\"{id}\"")))
            .collect();
        assert!(unused.is_empty(), "unreferenced ftl ids: {unused:?}");
    }
}
