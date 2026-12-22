//! The Tag editor section: the AcoustID keys, how files are written, which MusicBrainz release is
//! preferred and which cover art is fetched.

use aulos_core::session::{ConfigEvent, ConfigState};
use aulos_core::tagger::ImageType;
use aulos_core::tagger::labels::picture_kind_label;
use aulos_core::tagger::settings::{CoverSize, Id3Version, Id3v1, TaggerSettings};
use aulos_core::task::Effect;
use futures::StreamExt;
use futures::channel::mpsc::unbounded;
use gpui::{Context, Div, FontWeight, ParentElement, Styled, div};

use super::controls::{Env, heading, row, section, seg_row, toggle_row};
use crate::app::AulosApp;
use crate::theme::dp;
use crate::widgets::{Pill, PillKind, SecretField, TextField};

const ID3V2: [Id3Version; 3] = [Id3Version::Preserve, Id3Version::V23, Id3Version::V24];
const ID3V1: [Id3v1; 3] = [Id3v1::Preserve, Id3v1::Write, Id3v1::Remove];
const SIZES: [CoverSize; 4] = [
    CoverSize::Small,
    CoverSize::Medium,
    CoverSize::Large,
    CoverSize::Original,
];

/// The picture types a release's extra images can be embedded as: what the Cover Art Archive
/// has besides the front cover.
fn extra_kinds() -> impl Iterator<Item = ImageType> {
    ImageType::ALL
        .into_iter()
        .filter(|kind| !matches!(kind, ImageType::Front | ImageType::Unknown))
}

/// The items of a comma separated list the user typed, trimmed and without empty ones.
pub(super) fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

type SaveSecret = fn(&mut ConfigState, String) -> Effect<ConfigEvent>;

/// Stores a keyring secret, or removes it when `value` is empty. Core only logs a failure, so
/// it is reported here, and what was typed stays in the field.
fn store_secret(
    app: &mut AulosApp,
    field: &SecretField,
    value: String,
    save: SaveSecret,
    cx: &mut Context<AulosApp>,
) {
    let config = &mut app.session.config;
    let before = (config.acoustid_key_stored, config.discogs_token_stored);
    let effect = save(config, value);
    let (tx, mut rx) = unbounded();
    let _ = effect.spawn(&app.spawner, move |event| {
        let _ = tx.unbounded_send(event);
    });
    let field = field.clone();
    cx.spawn(async move |this, cx| {
        let Some(event) = rx.next().await else {
            return;
        };
        let _ = this.update(cx, |app, cx| {
            let error = match &event {
                ConfigEvent::AcoustidKeyStored(Err(error))
                | ConfigEvent::DiscogsTokenStored(Err(error)) => Some(error.clone()),
                _ => None,
            };
            let acoustid = matches!(event, ConfigEvent::AcoustidKeyStored(_));
            app.session.config.apply_event(event);
            match error {
                // The failed call left the keyring as it was.
                Some(error) => {
                    if acoustid {
                        app.session.config.acoustid_key_stored = before.0;
                    } else {
                        app.session.config.discogs_token_stored = before.1;
                    }
                    app.toast_error(error, cx);
                }
                None => field.clear(cx),
            }
            cx.notify();
        });
    })
    .detach();
}

/// The button that removes a stored secret, once confirmed.
fn remove_secret(
    id: &'static str,
    title: String,
    field: &SecretField,
    save: SaveSecret,
    cx: &mut Context<AulosApp>,
) -> Pill {
    let field = field.clone();
    Pill::new(id, aulos_core::fl!("remove"), PillKind::Secondary)
        .height(28.0)
        .on_click(cx.listener(move |app, _, window, cx| {
            let field = field.clone();
            app.confirm(
                aulos_core::fl!("remove"),
                aulos_core::fl!("settings-secret-remove-confirm", name = title.as_str()),
                aulos_core::fl!("remove"),
                true,
                move |app, _, cx| store_secret(app, &field, String::new(), save, cx),
                window,
                cx,
            );
        }))
}

/// Changes the tag editor's settings and persists them.
fn update(app: &mut AulosApp, change: impl FnOnce(&mut TaggerSettings)) {
    change(&mut app.session.config.config.tagger);
    app.session.config.save();
}

fn subhead(env: &Env, text: String) -> Div {
    div()
        .pt(dp(16.0))
        .pb(dp(2.0))
        .text_size(dp(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(env.pal.text_2)
        .child(text.to_uppercase())
}

/// A row with a comma separated list the user types.
fn list_row(
    env: &Env,
    title: String,
    desc: String,
    field: &crate::widgets::InputField,
    example: &'static str,
) -> Div {
    row(
        env,
        title,
        desc,
        true,
        260.0,
        div()
            .w(dp(240.0))
            .child(TextField::new(field).placeholder(example)),
    )
}

pub fn tagger(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let stored = app.session.config.acoustid_key_stored;
    let desc = match stored {
        Some(true) => aulos_core::fl!("settings-acoustid-user-desc-stored"),
        Some(false) => aulos_core::fl!("settings-acoustid-user-desc-optional"),
        None => aulos_core::fl!("settings-acoustid-user-desc-checking"),
    };
    let user_hint = if stored == Some(true) {
        "\u{2022}".repeat(8)
    } else {
        aulos_core::fl!("settings-acoustid-user-hint")
    };
    let user_key = env.f.acoustid_user.clone();
    let save = Pill::new(
        "acoustid-save",
        aulos_core::fl!("save"),
        PillKind::Secondary,
    )
    .height(28.0)
    .enabled(!env.f.acoustid_user.is_empty())
    .on_click(cx.listener(move |app, _, _, cx| {
        let key = user_key.text().trim().to_owned();
        store_secret(app, &user_key, key, ConfigState::save_acoustid_user_key, cx);
    }));
    let remove = (stored == Some(true)).then(|| {
        remove_secret(
            "acoustid-remove",
            aulos_core::fl!("settings-acoustid-user-title"),
            &env.f.acoustid_user,
            ConfigState::save_acoustid_user_key,
            cx,
        )
    });
    let discogs = app.session.config.discogs_token_stored;
    let discogs_desc = match discogs {
        Some(true) => aulos_core::fl!("settings-discogs-desc-stored"),
        Some(false) => aulos_core::fl!("settings-discogs-desc-missing"),
        None => aulos_core::fl!("settings-acoustid-user-desc-checking"),
    };
    let discogs_hint = if discogs == Some(true) {
        "\u{2022}".repeat(8)
    } else {
        aulos_core::fl!("settings-discogs-hint")
    };
    let discogs_token = env.f.discogs_token.clone();
    let discogs_save = Pill::new("discogs-save", aulos_core::fl!("save"), PillKind::Secondary)
        .height(28.0)
        .enabled(!env.f.discogs_token.is_empty())
        .on_click(cx.listener(move |app, _, _, cx| {
            let token = discogs_token.text().trim().to_owned();
            store_secret(
                app,
                &discogs_token,
                token,
                ConfigState::save_discogs_token,
                cx,
            );
        }));
    let discogs_remove = (discogs == Some(true)).then(|| {
        remove_secret(
            "discogs-remove",
            aulos_core::fl!("settings-discogs-title"),
            &env.f.discogs_token,
            ConfigState::save_discogs_token,
            cx,
        )
    });
    let caa = app.session.config.config.tagger_use_caa_cover;
    let settings = app.session.config.config.tagger.clone();
    let id3v2_at = ID3V2
        .iter()
        .position(|v| *v == settings.write.id3v2_version)
        .unwrap_or(0);
    let id3v1_at = ID3V1
        .iter()
        .position(|v| *v == settings.write.id3v1)
        .unwrap_or(0);
    let size_at = SIZES
        .iter()
        .position(|s| *s == settings.cover.size)
        .unwrap_or(1);

    let mut extras = div().flex().flex_row().flex_wrap().gap(dp(6.0));
    for (i, kind) in extra_kinds().enumerate() {
        let wanted = settings.cover.extra_types.iter().any(|n| n == kind.name());
        extras = extras.child(
            Pill::new(
                ("tagger-extra", i),
                picture_kind_label(kind),
                if wanted {
                    PillKind::Primary
                } else {
                    PillKind::Outline
                },
            )
            .height(26.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                update(app, |s| {
                    let types = &mut s.cover.extra_types;
                    match types.iter().position(|n| n == kind.name()) {
                        Some(at) => {
                            types.remove(at);
                        }
                        None => types.push(kind.name().to_owned()),
                    }
                });
                cx.notify();
            })),
        );
    }

    section(heading(env, aulos_core::fl!("settings-tagger"), "").mb(dp(4.0)))
        .child(row(
            env,
            aulos_core::fl!("settings-acoustid-app-title"),
            aulos_core::fl!("settings-acoustid-app-desc"),
            true,
            260.0,
            div().w(dp(240.0)).child(
                TextField::new(&env.f.acoustid_app)
                    .placeholder(aulos_core::fl!("settings-acoustid-app-hint")),
            ),
        ))
        .child(row(
            env,
            aulos_core::fl!("settings-acoustid-user-title"),
            desc,
            true,
            330.0,
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(dp(10.0))
                .child(
                    div()
                        .w(dp(240.0))
                        .child(env.f.acoustid_user.field().placeholder(user_hint)),
                )
                .child(save)
                .children(remove),
        ))
        .child(row(
            env,
            aulos_core::fl!("settings-discogs-title"),
            discogs_desc,
            true,
            330.0,
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(dp(10.0))
                .child(
                    div()
                        .w(dp(240.0))
                        .child(env.f.discogs_token.field().placeholder(discogs_hint)),
                )
                .child(discogs_save)
                .children(discogs_remove),
        ))
        .child(subhead(env, aulos_core::fl!("settings-tagger-writing")))
        .child(seg_row(
            env,
            "tagger-id3v2",
            aulos_core::fl!("settings-tagger-id3v2-title"),
            aulos_core::fl!("settings-tagger-id3v2-desc"),
            vec![
                aulos_core::fl!("settings-tagger-keep"),
                "2.3".to_owned(),
                "2.4".to_owned(),
            ],
            id3v2_at,
            |app, i, _, _| update(app, |s| s.write.id3v2_version = ID3V2[i]),
        ))
        .child(seg_row(
            env,
            "tagger-id3v1",
            aulos_core::fl!("settings-tagger-id3v1-title"),
            aulos_core::fl!("settings-tagger-id3v1-desc"),
            vec![
                aulos_core::fl!("settings-tagger-keep"),
                aulos_core::fl!("settings-tagger-write"),
                aulos_core::fl!("tagger-remove"),
            ],
            id3v1_at,
            |app, i, _, _| update(app, |s| s.write.id3v1 = ID3V1[i]),
        ))
        .child(toggle_row(
            env,
            "tagger-timestamps",
            aulos_core::fl!("settings-tagger-timestamps-title"),
            aulos_core::fl!("settings-tagger-timestamps-desc"),
            false,
            settings.preserve_timestamps,
            |app, on, _, _| update(app, |s| s.preserve_timestamps = on),
        ))
        .child(toggle_row(
            env,
            "tagger-verify",
            aulos_core::fl!("settings-tagger-verify-title"),
            aulos_core::fl!("settings-tagger-verify-desc"),
            false,
            settings.verify_after_save,
            |app, on, _, _| update(app, |s| s.verify_after_save = on),
        ))
        .child(subhead(env, aulos_core::fl!("settings-tagger-releases")))
        .child(list_row(
            env,
            aulos_core::fl!("settings-tagger-countries-title"),
            aulos_core::fl!("settings-tagger-countries-desc"),
            &env.f.pref_countries,
            "IT, GB, XW",
        ))
        .child(list_row(
            env,
            aulos_core::fl!("settings-tagger-formats-title"),
            aulos_core::fl!("settings-tagger-formats-desc"),
            &env.f.pref_formats,
            "CD, Digital Media",
        ))
        .child(list_row(
            env,
            aulos_core::fl!("settings-tagger-types-title"),
            aulos_core::fl!("settings-tagger-types-desc"),
            &env.f.pref_types,
            "Album, EP",
        ))
        .child(list_row(
            env,
            aulos_core::fl!("settings-tagger-discouraged-title"),
            aulos_core::fl!("settings-tagger-discouraged-desc"),
            &env.f.discouraged_types,
            "Compilation, Bootleg",
        ))
        .child(subhead(env, aulos_core::fl!("settings-tagger-cover")))
        .child(toggle_row(
            env,
            "set-caa",
            aulos_core::fl!("settings-caa-title"),
            aulos_core::fl!("settings-caa-desc"),
            true,
            caa,
            |app, on, _, _| {
                app.session.config.config.tagger_use_caa_cover = on;
                app.session.config.save();
            },
        ))
        .child(seg_row(
            env,
            "tagger-cover-size",
            aulos_core::fl!("settings-tagger-cover-size-title"),
            aulos_core::fl!("settings-tagger-cover-size-desc"),
            vec![
                "250 px".to_owned(),
                "500 px".to_owned(),
                "1200 px".to_owned(),
                aulos_core::fl!("settings-stream-original"),
            ],
            size_at,
            |app, i, _, _| update(app, |s| s.cover.size = SIZES[i]),
        ))
        .child(toggle_row(
            env,
            "tagger-cover-group",
            aulos_core::fl!("settings-tagger-cover-fallback-title"),
            aulos_core::fl!("settings-tagger-cover-fallback-desc"),
            true,
            settings.cover.release_group_fallback,
            |app, on, _, _| update(app, |s| s.cover.release_group_fallback = on),
        ))
        .child(row(
            env,
            aulos_core::fl!("settings-tagger-cover-extras-title"),
            aulos_core::fl!("settings-tagger-cover-extras-desc"),
            true,
            if env.compact { 320.0 } else { 300.0 },
            div().w(dp(300.0)).child(extras),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_lists_are_trimmed_and_lose_empty_items() {
        assert_eq!(split_list(" IT , GB,, XW ,"), ["IT", "GB", "XW"]);
        assert!(split_list("  ").is_empty());
        assert_eq!(split_list("12\" Vinyl"), ["12\" Vinyl"]);
    }

    #[test]
    fn every_extra_kind_is_a_cover_archive_type_the_fetcher_accepts() {
        for kind in extra_kinds() {
            assert_eq!(ImageType::from_name(kind.name()), Some(kind));
        }
        assert!(!extra_kinds().any(|k| k == ImageType::Front));
    }
}
