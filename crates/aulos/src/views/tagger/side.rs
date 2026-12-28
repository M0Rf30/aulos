//! The cards of the right column: cover art, MusicBrainz lookup, AcoustID.

use std::sync::Arc;

use aulos_core::tagger::edit::PICTURE_KINDS;
use aulos_core::tagger::labels::{self, Tone};
use aulos_core::tagger::{
    LookupSource, LookupState, PictureRow, Remote, Source, SubmissionState, TagFile, TaggerMessage,
    keys,
};
use gpui::ColorExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use super::super::zoom::zoomable;
use super::ui::{FieldDropdown, TagInput, busy_line, caps, card, hint, mono_text, tone_hint};
use super::{act, input, send};
use crate::app::AulosApp;
use crate::theme::{dp, font_mono, radius};
use crate::widgets::{
    ControlExt as _, Icon, IconButton, Pill, PillKind, Seg, Segmented, cover, icon,
};

const CANDIDATE_H: f32 = 44.0;
const CANDIDATE_STEP: f32 = CANDIDATE_H + 4.0;
/// Rows of the release list in view before it scrolls (all candidates are in it).
const CANDIDATES_VISIBLE: usize = 6;

/// All side cards, `width` dp wide each.
pub(super) fn cards(
    app: &mut AulosApp,
    window: &mut Window,
    selection_editable: bool,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> Vec<AnyElement> {
    let mut out = vec![cover_card(app, window, selection_editable, width, cx)];
    if app.session.tagger.lookup().is_some() {
        out.push(lookup_card(app, window, cx));
    }
    if let Some(acoustid) = acoustid_card(app, cx) {
        out.push(acoustid);
    }
    out
}

fn cover_card(
    app: &mut AulosApp,
    window: &mut Window,
    editable: bool,
    width: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let st = &app.session.tagger;
    let mut body = card(&pal).child(caps(aulos_core::fl!("tagger-ui-cover-caps"), &pal));
    if st.selected_count() == 0 {
        return body
            .child(hint(aulos_core::fl!("tagger-ui-cover-select"), &pal))
            .into_any_element();
    }
    let pictures: Vec<PictureRow> = st.pictures().to_vec();
    let new_kind = st.new_picture_kind();
    let release_loaded = st.lookup().is_some_and(|l| l.release.ready().is_some());
    if pictures.is_empty() {
        body = body.child(hint(aulos_core::fl!("tagger-cover-empty"), &pal));
    } else {
        let any_changed = pictures.iter().any(|p| p.changed);
        let cell_w = ((width - 22.0 - 8.0) / 2.0).floor();
        for (pair_ix, pair) in pictures.chunks(2).enumerate() {
            let mut row = div().flex().flex_row().items_start().gap(dp(8.0));
            for (i, picture) in pair.iter().enumerate() {
                row = row.child(picture_cell(
                    app,
                    picture,
                    cell_w,
                    any_changed,
                    editable,
                    pair_ix * 2 + i,
                    cx,
                ));
            }
            body = body.child(row);
        }
    }
    let selected = PICTURE_KINDS.iter().position(|k| *k == new_kind);
    let entity = cx.entity();
    let url_want = app.views.tagger.tools.text("t:cover-url").to_owned();
    let url_field = input(app, window, "t:cover-url", url_want.clone(), cx);
    let url_entity = entity.clone();
    let add_url = move |_: &mut Window, cx: &mut gpui::App| {
        url_entity.update(cx, add_picture_url);
    };
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(6.0))
            .child(
                Pill::new(
                    "tagger-add-picture",
                    aulos_core::fl!("tagger-ui-cover-add-picture"),
                    PillKind::Secondary,
                )
                .icon(Icon::Image)
                .height(28.0)
                .enabled(editable)
                .on_click(act(cx, TaggerMessage::AddPicture)),
            )
            .child(
                div().flex_1().min_w_0().child(
                    FieldDropdown::new(
                        "tag-new-picture-kind",
                        labels::picture_kind_label(new_kind),
                        selected,
                        || {
                            PICTURE_KINDS
                                .iter()
                                .map(|k| labels::picture_kind_label(*k))
                                .collect()
                        },
                        entity,
                        |app, i, _, cx| send(app, TaggerMessage::NewPictureKind(i), cx),
                    )
                    .enabled(editable),
                ),
            ),
    );
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(6.0))
            .child(
                div().flex_1().min_w_0().child(
                    TagInput::new("t:cover-url", &url_field)
                        .placeholder(aulos_core::fl!("tagger-cover-url-placeholder"))
                        .leading(Icon::Link)
                        .on_submit(add_url),
                ),
            )
            .child(
                Pill::new(
                    "tagger-add-picture-url",
                    aulos_core::fl!("tagger-cover-url-add"),
                    PillKind::Secondary,
                )
                .height(28.0)
                .enabled(editable && !url_want.trim().is_empty())
                .on_click(cx.listener(|app, _, _, cx| add_picture_url(app, cx))),
            ),
    );
    body = body.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(dp(6.0))
            .child(
                Pill::new(
                    "tagger-revert-pictures",
                    aulos_core::fl!("tagger-cover-revert"),
                    PillKind::Ghost,
                )
                .icon(Icon::ArrowCounterClockwise)
                .height(28.0)
                .enabled(editable)
                .on_click(act(cx, TaggerMessage::RevertPictures)),
            )
            .child(
                Pill::new(
                    "tagger-fetch-cover",
                    aulos_core::fl!("tagger-ui-cover-fetch"),
                    PillKind::Secondary,
                )
                .icon(Icon::DownloadSimple)
                .height(28.0)
                .enabled(editable && release_loaded)
                .on_click(act(cx, TaggerMessage::FetchCover)),
            ),
    );
    if !release_loaded {
        body = body.child(hint(aulos_core::fl!("tagger-ui-cover-fetch-hint"), &pal));
    }
    body.into_any_element()
}

/// Adds the picture at the address in the cover card's address box.
fn add_picture_url(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let url = app.views.tagger.tools.text("t:cover-url").trim().to_owned();
    if !url.is_empty() {
        send(app, TaggerMessage::AddPictureUrl(url), cx);
    }
}

fn picture_cell(
    app: &AulosApp,
    picture: &PictureRow,
    width: f32,
    any_changed: bool,
    editable: bool,
    ix: usize,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = app.pal;
    let (hash, kind) = (picture.hash, picture.kind);
    let thumb = app.views.tagger.thumbs.get(hash).cloned();
    let size = width - 8.0;
    let mut image = div()
        .relative()
        .rounded(dp(9.0))
        .p(dp(1.0))
        .border_2()
        .border_color(if picture.changed {
            pal.text
        } else {
            gpui::rgba(0)
        });
    let decoding = thumb.is_none();
    let preview = thumb.clone();
    image = image.child(cover(
        thumb,
        size - 6.0,
        radius::SM,
        &format!("picture-{hash}"),
        pal,
    ));
    if decoding {
        image = image.child(
            div()
                .id(("tag-pic-thumb", ix))
                .absolute()
                .inset_0()
                .tooltip(crate::widgets::tip(aulos_core::fl!(
                    "tagger-cover-placeholder"
                ))),
        );
    }
    if !picture.changed && any_changed {
        image = image.child(
            div()
                .absolute()
                .top(dp(3.0))
                .left(dp(3.0))
                .size(dp(size - 6.0))
                .rounded(dp(radius::SM))
                .bg(pal.surface_1.opacity(0.4)),
        );
    }
    let mut image = image.id(("tag-pic", ix));
    if let Some(preview) = preview {
        let title = labels::picture_kind_label(kind);
        image = zoomable(image, &pal).on_click(cx.listener(move |app, _, window, cx| {
            if let Some(bytes) = app.session.tagger.picture_data(hash) {
                app.zoom_bytes(title.clone(), Arc::clone(&preview), bytes, window, cx);
            }
        }));
    }
    let kind_row = if editable {
        let (names, selected) = labels::picture_kind_choices(kind);
        let value = selected
            .and_then(|i| names.get(i))
            .cloned()
            .unwrap_or_default();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(2.0))
            .child(
                div().flex_1().min_w_0().child(
                    FieldDropdown::new(
                        SharedString::from(format!("tag-pic-kind-{ix}")),
                        value,
                        selected,
                        move || names.clone(),
                        cx.entity(),
                        move |app, i, _, cx| {
                            if let Some(&new_kind) = PICTURE_KINDS.get(i) {
                                send(
                                    app,
                                    TaggerMessage::SetPictureKind {
                                        hash,
                                        kind,
                                        new_kind,
                                    },
                                    cx,
                                );
                            }
                        },
                    )
                    .height(24.0)
                    .menu_width(200.0),
                ),
            )
            .child(
                IconButton::ghost(
                    SharedString::from(format!("tag-pic-remove-{ix}")),
                    Icon::Trash,
                    cx,
                )
                .size(24.0, 14.0)
                .tip(aulos_core::fl!("tagger-cover-remove"))
                .on_click(act(cx, TaggerMessage::RemovePicture { hash, kind })),
            )
    } else {
        div()
            .h(dp(24.0))
            .flex()
            .items_center()
            .text_size(dp(11.5))
            .text_color(pal.text)
            .when(picture.changed, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(labels::picture_kind_label(kind))
    };
    let details = aulos_core::fl!(
        "tagger-cover-details",
        mime = picture.mime.as_str(),
        size = labels::format_size(picture.bytes)
    );
    div()
        .w(dp(width))
        .flex_none()
        .flex()
        .flex_col()
        .gap(dp(5.0))
        .child(
            div()
                .w(dp(width))
                .h(dp(width))
                .flex()
                .items_center()
                .justify_center()
                .child(image),
        )
        .child(kind_row)
        .child(mono_text(details, 10.5, pal.text_3))
        .when(picture.files < picture.of, |d| {
            d.child(
                div()
                    .text_size(dp(11.0))
                    .text_color(pal.warn)
                    .child(aulos_core::fl!(
                        "tagger-cover-in-files",
                        count = picture.files,
                        total = picture.of
                    )),
            )
        })
}

fn lookup_card(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(lookup) = app.session.tagger.lookup() else {
        return div().into_any_element();
    };
    let provider = lookup.provider;
    let discogs = provider == Source::Discogs;
    let title = match (lookup.source, provider) {
        (LookupSource::AcoustId, _) => aulos_core::fl!("tagger-ui-lookup-caps-acoustid"),
        (LookupSource::Search, Source::MusicBrainz) => {
            aulos_core::fl!("tagger-ui-lookup-caps-musicbrainz")
        }
        (LookupSource::Search, Source::Discogs) => {
            aulos_core::fl!("tagger-ui-lookup-caps-discogs")
        }
    };
    let no_token = discogs && app.session.config.discogs_token_stored == Some(false);
    let files_hint = aulos_core::fl!("tagger-lookup-files", count = lookup.targets.len());
    let summary = match (&lookup.source, &lookup.acoustid_choice) {
        (LookupSource::AcoustId, Some(choice)) => Some(aulos_core::fl!(
            "tagger-lookup-acoustid-summary",
            matched = choice.covered.len(),
            total = lookup.targets.len(),
            release = choice.title.as_str()
        )),
        _ => None,
    };
    let searching = lookup.candidates.is_loading();
    let (artist, album) = (lookup.artist.clone(), lookup.album.clone());
    let (barcode, catno, relid) = (
        lookup.barcode.clone(),
        lookup.catalog_number.clone(),
        lookup.release_id.clone(),
    );
    let candidates = candidates_body(lookup, &pal, cx);
    let release = release_state(app, lookup, cx);
    let artist_field = input(app, window, "q-artist", artist, cx);
    let album_field = input(app, window, "q-album", album, cx);
    let barcode_field = input(app, window, "q-barcode", barcode, cx);
    let catno_field = input(app, window, "q-catno", catno, cx);
    let relid_field = input(app, window, "q-relid", relid, cx);
    let entity = cx.entity();
    let submit = move |_: &mut Window, cx: &mut gpui::App| {
        entity.update(cx, |app, cx| {
            if !app
                .session
                .tagger
                .lookup()
                .is_some_and(|l| l.candidates.is_loading())
            {
                send(app, TaggerMessage::SearchAgain, cx);
            }
        });
    };
    let entity_switch = cx.entity();
    let provider_switch = Segmented::new(
        "tagger-provider",
        [Seg::from("MusicBrainz"), Seg::from("Discogs")],
        usize::from(discogs),
    )
    .height(26.0)
    .on_change(move |ix, _, cx| {
        let provider = if ix == 0 {
            Source::MusicBrainz
        } else {
            Source::Discogs
        };
        entity_switch.update(cx, |app, cx| {
            send(app, TaggerMessage::SetProvider(provider), cx)
        });
    });
    card(&pal)
        .child(
            div()
                .flex()
                .items_center()
                .h(dp(18.0))
                .child(div().flex_1().min_w_0().child(caps(title, &pal)))
                .child(
                    IconButton::ghost("tag-lookup-close", Icon::X, cx)
                        .size(20.0, 12.0)
                        .tip(aulos_core::fl!("tagger-lookup-close"))
                        .on_click(act(cx, TaggerMessage::CloseLookup)),
                ),
        )
        .child(hint(files_hint, &pal))
        .when_some(summary, |d, text| {
            d.child(tone_hint(text, Tone::Accent, &pal))
        })
        .child(div().flex().child(provider_switch))
        .when(no_token, |d| {
            d.child(tone_hint(
                aulos_core::fl!("tagger-discogs-no-token"),
                Tone::Warning,
                &pal,
            ))
        })
        .child(
            TagInput::new("q-artist", &artist_field)
                .placeholder(aulos_core::fl!("tagger-lookup-artist"))
                .on_submit(submit.clone()),
        )
        .child(
            TagInput::new("q-album", &album_field)
                .placeholder(aulos_core::fl!("tagger-lookup-album"))
                .on_submit(submit.clone()),
        )
        .when(!discogs, |d| {
            d.child(
                TagInput::new("q-barcode", &barcode_field)
                    .placeholder(aulos_core::fl!("tagger-lookup-barcode"))
                    .on_submit(submit.clone()),
            )
            .child(
                TagInput::new("q-catno", &catno_field)
                    .placeholder(aulos_core::fl!("tagger-lookup-catalog-number"))
                    .on_submit(submit.clone()),
            )
        })
        .child(
            TagInput::new("q-relid", &relid_field)
                .placeholder(aulos_core::fl!("tagger-lookup-release-id"))
                .on_submit(submit),
        )
        .child(
            div().flex().child(
                Pill::new(
                    "tagger-search",
                    aulos_core::fl!("tagger-lookup-search"),
                    PillKind::Secondary,
                )
                .icon(Icon::MagnifyingGlass)
                .height(28.0)
                .enabled(!searching)
                .on_click(act(cx, TaggerMessage::SearchAgain)),
            ),
        )
        .child(candidates)
        .child(release)
        .into_any_element()
}

/// A busy line with a button that stops the lookup's search, release or
/// cover download.
fn cancellable(line: Div, id: &'static str, cx: &mut Context<AulosApp>) -> AnyElement {
    line.child(
        IconButton::ghost(id, Icon::X, cx)
            .size(20.0, 12.0)
            .tip(aulos_core::fl!("tagger-cancel"))
            .on_click(act(cx, TaggerMessage::CancelLookup)),
    )
    .into_any_element()
}

fn candidates_body(
    lookup: &LookupState,
    pal: &crate::theme::Palette,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    match &lookup.candidates {
        Remote::Idle => hint(aulos_core::fl!("tagger-lookup-idle"), pal).into_any_element(),
        Remote::Loading => cancellable(
            busy_line(
                "tag-searching",
                aulos_core::fl!("tagger-lookup-searching"),
                pal,
            ),
            "tag-search-cancel",
            cx,
        ),
        Remote::Failed(error) => tone_hint(
            aulos_core::fl!("tagger-lookup-failed", error = error.to_string()),
            Tone::Danger,
            pal,
        )
        .into_any_element(),
        Remote::Ready(items) if items.is_empty() => {
            hint(aulos_core::fl!("tagger-lookup-none"), pal).into_any_element()
        }
        Remote::Ready(items) => {
            let shown = items.len().min(CANDIDATES_VISIBLE);
            let mut list = div()
                .id("tag-candidates")
                .flex()
                .flex_col()
                .max_h(dp(shown as f32 * CANDIDATE_STEP - 4.0))
                .overflow_y_scroll();
            let found = hint(
                aulos_core::fl!("tagger-lookup-found", count = items.len()),
                pal,
            );
            for (ix, candidate) in items.iter().enumerate() {
                let chosen = lookup.chosen.as_deref() == Some(candidate.id.id.as_str());
                let id = candidate.id.id.clone();
                let title_text = labels::candidate_title(candidate);
                let disambiguation = labels::candidate_disambiguation(candidate);
                let title = if disambiguation.trim().is_empty() {
                    title_text
                } else {
                    format!("{title_text} ({disambiguation})")
                };
                let (pal, score) = (*pal, candidate.search_score);
                list = list.child(
                    div()
                        .id(("tag-candidate", ix))
                        .control(&pal, Role::Button)
                        .aria_label(title.clone())
                        .aria_selected(chosen)
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_none()
                        .gap(dp(8.0))
                        .h(dp(CANDIDATE_H))
                        .mb(dp(4.0))
                        .p(dp(6.0))
                        .rounded(dp(radius::SM))
                        .cursor_pointer()
                        .border_1()
                        .border_color(if chosen { pal.text_5 } else { gpui::rgba(0) })
                        .when(chosen, |d| d.bg(pal.surface_sel))
                        .when(!chosen, |d| d.hover_style(move |s| s.bg(pal.hover)))
                        .on_click(act(cx, TaggerMessage::ChooseRelease(id)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .h(dp(18.0))
                                        .text_size(dp(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .h(dp(14.0))
                                        .text_size(dp(11.0))
                                        .text_color(pal.text_2)
                                        .child(labels::candidate_details(candidate)),
                                ),
                        )
                        .when(score > 0, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .font_family(font_mono())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(dp(11.0))
                                    .text_color(if chosen { pal.ok } else { pal.text_2 })
                                    .child(format!("{score}%")),
                            )
                        }),
                );
            }
            div()
                .flex()
                .flex_col()
                .gap(dp(6.0))
                .child(found)
                .child(list)
                .into_any_element()
        }
    }
}

fn release_state(app: &AulosApp, lookup: &LookupState, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let st = &app.session.tagger;
    let mut col = div().flex().flex_col().gap(dp(8.0));
    match &lookup.release {
        Remote::Idle => return col.into_any_element(),
        Remote::Loading => {
            return cancellable(
                busy_line(
                    "tag-release-loading",
                    aulos_core::fl!("tagger-lookup-loading-release"),
                    &pal,
                ),
                "tag-release-cancel",
                cx,
            );
        }
        Remote::Failed(error) => {
            return tone_hint(
                aulos_core::fl!("tagger-lookup-release-failed", error = error.to_string()),
                Tone::Danger,
                &pal,
            )
            .into_any_element();
        }
        Remote::Ready(release) => {
            if let Some(plan) = &lookup.plan {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(dp(6.0))
                        .text_size(dp(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(icon(Icon::CheckCircle, 14.0, true, pal.ok))
                        .child(aulos_core::fl!(
                            "tagger-lookup-matched",
                            matched = plan.matched(),
                            total = plan.entries.len()
                        )),
                );
                let unused = plan.unused_tracks();
                if unused > 0 {
                    col = col.child(hint(
                        aulos_core::fl!("tagger-lookup-unused", count = unused),
                        &pal,
                    ));
                }
                let names: Vec<String> = plan
                    .unmatched()
                    .into_iter()
                    .filter_map(|id| st.file(id))
                    .map(TagFile::file_name)
                    .collect();
                if !names.is_empty() {
                    let (shown, more) = labels::name_list(&names, 5);
                    let text = if more == 0 {
                        aulos_core::fl!("tagger-lookup-unmatched", files = shown)
                    } else {
                        aulos_core::fl!("tagger-lookup-unmatched-more", files = shown, more = more)
                    };
                    col = col.child(tone_hint(text, Tone::Warning, &pal));
                }
                col = col.child(match &lookup.cover {
                    Remote::Idle if !app.session.config.config.tagger_use_caa_cover => {
                        hint(aulos_core::fl!("tagger-ui-lookup-cover-off"), &pal).into_any_element()
                    }
                    Remote::Idle => div().into_any_element(),
                    Remote::Loading => cancellable(
                        busy_line(
                            "tag-cover-loading",
                            aulos_core::fl!("tagger-lookup-cover-loading"),
                            &pal,
                        ),
                        "tag-cover-cancel",
                        cx,
                    ),
                    Remote::Failed(error) => tone_hint(
                        aulos_core::fl!("tagger-lookup-cover-failed", error = error.to_string()),
                        Tone::Warning,
                        &pal,
                    )
                    .into_any_element(),
                    Remote::Ready(None) => {
                        hint(aulos_core::fl!("tagger-lookup-cover-none"), &pal).into_any_element()
                    }
                    Remote::Ready(Some(_)) => tone_hint(
                        aulos_core::fl!("tagger-lookup-cover-found"),
                        Tone::Success,
                        &pal,
                    )
                    .into_any_element(),
                });
            }
            let release_id = release.id.id.clone();
            let open_label = match release.id.source {
                Source::MusicBrainz => aulos_core::fl!("tagger-lookup-open"),
                Source::Discogs => aulos_core::fl!("tagger-lookup-open-discogs"),
            };
            col = col.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(dp(6.0))
                    .child(
                        Pill::new("tagger-open-release", open_label, PillKind::Secondary)
                            .icon(Icon::ArrowSquareOut)
                            .height(28.0)
                            .on_click(act(cx, TaggerMessage::OpenReleasePage(release_id))),
                    )
                    .when(lookup.applied(), |d| {
                        d.child(
                            Pill::new(
                                "tagger-discard-release",
                                aulos_core::fl!("tagger-lookup-discard"),
                                PillKind::Ghost,
                            )
                            .icon(Icon::ArrowCounterClockwise)
                            .height(28.0)
                            .on_click(act(cx, TaggerMessage::DiscardRelease)),
                        )
                    }),
            );
        }
    }
    col.into_any_element()
}

/// The file has something the AcoustID card can show.
fn acoustid_relevant(file: &TagFile) -> bool {
    file.acoustid.is_some()
        || file.fingerprint.is_some()
        || !matches!(file.submission, SubmissionState::NotSubmitted)
}

fn acoustid_card(app: &AulosApp, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    let pal = app.pal;
    let st = &app.session.tagger;
    let selected = st.selected_files();
    if st.scan().is_none() && !selected.iter().any(|f| acoustid_relevant(f)) {
        return None;
    }
    let mut title = String::from("AcoustID");
    if let [only] = selected.as_slice() {
        let name = only
            .edited
            .get(keys::TITLE)
            .filter(|t| !t.trim().is_empty())
            .map_or_else(|| only.file_name(), str::to_owned);
        title.push_str(&format!(" · {name}"));
    }
    let mut body = card(&pal).child(caps(title, &pal));
    if let Some(scan) = st.scan() {
        body = body.child(
            div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!(
                    "tagger-ui-identified",
                    identified = scan.identified,
                    total = scan.files.len()
                )),
        );
    }
    let files: Vec<&TagFile> = selected
        .iter()
        .copied()
        .filter(|f| acoustid_relevant(f))
        .collect();
    for file in files.iter().take(8) {
        let hit = file.acoustid.is_some();
        let ink = if hit { pal.text } else { pal.text_2 };
        body = body.child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(dp(6.0))
                        .h(dp(20.0))
                        .child(if hit {
                            icon(Icon::CheckCircle, 14.0, true, pal.ok)
                        } else {
                            icon(Icon::Circle, 14.0, false, pal.text_4)
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(dp(12.5))
                                .text_color(ink)
                                .child(file.file_name()),
                        )
                        .when_some(file.assignment.as_ref(), |d, a| {
                            d.child(
                                div()
                                    .flex_none()
                                    .font_family(font_mono())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(dp(11.0))
                                    .text_color(pal.text)
                                    .child(format!("{}%", labels::percent(a.score))),
                            )
                        }),
                )
                .when_some(
                    labels::submission_text(&file.submission),
                    |d, (text, tone)| d.child(tone_hint(text, tone, &pal)),
                ),
        );
    }
    if files.len() > 8 {
        body = body.child(hint(
            aulos_core::fl!("tagger-ui-and-more", count = (files.len() - 8)),
            &pal,
        ));
    }
    if let [only] = selected.as_slice() {
        let mut links = div().flex().flex_row().flex_wrap().gap(dp(6.0));
        if let Some(hit) = &only.acoustid {
            links = links.child(
                Pill::new("tagger-open-acoustid", "AcoustID", PillKind::Ghost)
                    .icon(Icon::ArrowSquareOut)
                    .height(26.0)
                    .tip(aulos_core::fl!("tagger-acoustid-open"))
                    .on_click(act(
                        cx,
                        TaggerMessage::OpenAcoustIdPage(hit.acoustid.clone()),
                    )),
            );
        }
        if let Some(recording) = only.known_recording_id() {
            links = links.child(
                Pill::new(
                    "tagger-open-recording",
                    aulos_core::fl!("tagger-ui-recording-link"),
                    PillKind::Ghost,
                )
                .icon(Icon::ArrowSquareOut)
                .height(26.0)
                .tip(aulos_core::fl!("tagger-recording-open"))
                .on_click(act(cx, TaggerMessage::OpenRecordingPage(recording))),
            );
        }
        body = body.child(links);
    }
    Some(body.into_any_element())
}
