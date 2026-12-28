//! The left column: the list of playlists and its rows.

use super::*;

// ---------------------------------------------------------------------------
// Left: the list
// ---------------------------------------------------------------------------

pub(super) fn square_button(
    app: &AulosApp,
    id: &'static str,
    glyph: Icon,
    text: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let pal = app.pal;
    div()
        .id(id)
        .control(&pal, Role::Button)
        .aria_label(text.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(dp(30.0))
        .rounded(dp(8.0))
        .bg(pal.surface_hi)
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.stroke_strong))
        .tooltip(tip(text))
        .on_click(on_click)
        .child(icon(glyph, 15.0, false, pal.text))
}

pub(super) fn left_column(
    app: &mut AulosApp,
    new_editor: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let header = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(8.0))
        .mb(dp(8.0))
        .child(
            // On a phone the toolbar carries the title.
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .children((!app.compact()).then(|| aulos_core::fl!("playlists"))),
        )
        // A browser hands out no paths, so there the import and export pickers cannot work.
        .children((!cfg!(target_arch = "wasm32")).then(|| {
            square_button(
                app,
                "playlists-import",
                Icon::DownloadSimple,
                aulos_core::fl!("playlists-import-tooltip"),
                cx.listener(|app, _, _, cx| import(app, cx)),
            )
        }))
        .child(square_button(
            app,
            "playlists-new",
            Icon::Plus,
            aulos_core::fl!("playlists-new"),
            cx.listener(|app, _, window, cx| begin_create(app, window, cx)),
        ));

    let query = app.session.library.search_query().trim().to_owned();
    let selected = if new_editor {
        None
    } else {
        app.views.playlists.sel.clone()
    };
    let mut column = div()
        .id("playlists-left")
        .flex()
        .flex_col()
        .gap(dp(4.0))
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();

    let plain: Vec<(usize, String, String, String)> = {
        let playlists = &app.session.playlists;
        let visible = app.session.library.visible_playlists(&playlists.playlists);
        visible
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let n = p.tracks.len().max(p.track_count as usize);
                let secs = plain_secs(p);
                let meta = if secs > 0 {
                    aulos_core::fl!(
                        "playlists-meta-duration",
                        songs = songs(n),
                        duration = duration_long(secs)
                    )
                } else {
                    songs(n)
                };
                (i, p.id.clone(), p.name.clone(), meta)
            })
            .collect()
    };
    let smart: Vec<(usize, i64, String, String)> = {
        let st = &app.views.playlists;
        app.session
            .playlists
            .smart_playlists
            .iter()
            .enumerate()
            .filter(|(_, p)| name_matches(&p.name, &query))
            .map(|(i, p)| {
                let rules = st.smart_meta.get(i).map_or("", |s| s.trim());
                let meta = if rules.is_empty() {
                    songs(p.track_count)
                } else {
                    aulos_core::fl!(
                        "playlists-meta-rules",
                        rules = rules,
                        songs = songs(p.track_count)
                    )
                };
                (i, p.id, p.name.clone(), meta)
            })
            .collect()
    };
    let no_match = !query.is_empty() && plain.is_empty() && smart.is_empty();
    let column_is_empty = plain.is_empty() && smart.is_empty();

    if !plain.is_empty() {
        column = column.child(section_label(
            aulos_core::fl!("playlists").to_uppercase(),
            app,
        ));
        for (i, id, name, meta) in plain {
            let sel = Sel::Plain(id);
            let on = selected.as_ref() == Some(&sel);
            column = column.child(list_item(
                app,
                ("playlist-item", i),
                name,
                meta,
                Icon::Playlist,
                false,
                on,
                sel,
                true,
                cx,
            ));
        }
    }
    if !smart.is_empty() {
        column = column.child(section_label(
            aulos_core::fl!("playlists-section-smart").to_uppercase(),
            app,
        ));
        for (i, id, name, meta) in smart {
            let sel = Sel::Smart(id);
            let on = selected.as_ref() == Some(&sel);
            column = column.child(list_item(
                app,
                ("smart-item", i),
                name,
                meta,
                Icon::Sparkle,
                true,
                on,
                sel,
                false,
                cx,
            ));
        }
    }
    if app.compact() && !no_match && column_is_empty && query.is_empty() {
        // Desktop shows this in the right pane; a phone has only the list.
        column = column.child(
            div().h(dp(360.0)).child(
                EmptyState::new(
                    Icon::Playlist,
                    aulos_core::fl!("playlists-empty-title"),
                    aulos_core::fl!("playlists-empty-body"),
                )
                .action(
                    Pill::new(
                        "playlists-empty-new",
                        aulos_core::fl!("playlists-new"),
                        PillKind::Primary,
                    )
                    .icon(Icon::Plus)
                    .height(40.0)
                    .on_click(cx.listener(|app, _, window, cx| begin_create(app, window, cx))),
                ),
            ),
        );
    }
    if no_match {
        column = column.child(
            div().h(dp(300.0)).child(
                EmptyState::new(
                    Icon::MagnifyingGlass,
                    aulos_core::fl!("songs-no-search-matches-title"),
                    aulos_core::fl!("songs-no-search-matches-body", query = query.as_str()),
                )
                .action(
                    Pill::new(
                        "playlists-clear-search",
                        aulos_core::fl!("albums-no-match-search-clear"),
                        PillKind::Secondary,
                    )
                    .height(30.0)
                    .on_click(cx.listener(|app, _, window, cx| app.clear_search(window, cx))),
                ),
            ),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .child(column)
        .into_any_element()
}

pub(super) fn section_label(text: String, app: &AulosApp) -> AnyElement {
    div()
        .px(dp(8.0))
        .pt(dp(8.0))
        .pb(dp(2.0))
        .child(caps_label(text, app.pal.text_3))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn list_item(
    app: &AulosApp,
    id: (&'static str, usize),
    title: String,
    meta: String,
    glyph: Icon,
    filled: bool,
    selected: bool,
    sel: Sel,
    renamable: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let click_sel = sel.clone();
    let mut row = div()
        .id(id)
        .control(&pal, Role::Link)
        .aria_label(title.clone())
        .aria_selected(selected)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(dp(10.0))
        .h(dp(if app.compact() { 64.0 } else { ITEM_H }))
        .px(dp(8.0))
        .rounded(dp(8.0))
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            select_with(app, click_sel.clone(), cx);
            app.views.playlists.detail = true;
        }))
        .on_context_menu(cx.entity(), move |_, _| item_menu(&sel, renamable));
    row = if selected {
        row.bg(pal.surface_sel)
    } else {
        row.hover_style(move |s| s.bg(pal.hover))
    };
    row.child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(36.0))
            .rounded(dp(5.0))
            .bg(placeholder(&title))
            .child(icon(glyph, 16.0, filled, gpui::rgba(0xFFFF_FFEB))),
    )
    .child(
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(dp(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(title),
            )
            .child(
                div()
                    .truncate()
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .child(meta),
            ),
    )
    .into_any_element()
}

/// The right-click menu of a list row.
pub(super) fn item_menu(sel: &Sel, renamable: bool) -> Menu {
    let (a, b, c, d) = (sel.clone(), sel.clone(), sel.clone(), sel.clone());
    let mut menu = Menu::new()
        .action(Icon::Play, aulos_core::fl!("play"), move |app, _, cx| {
            play(app, &a, false, None, cx);
        })
        .action(
            Icon::Shuffle,
            aulos_core::fl!("shuffle"),
            move |app, _, cx| play(app, &b, true, None, cx),
        );
    if renamable {
        let r = sel.clone();
        menu = menu.action(
            Icon::PencilSimple,
            aulos_core::fl!("playlists-menu-rename"),
            move |app, window, cx| open_rename(app, &r, window, cx),
        );
    }
    if !cfg!(target_arch = "wasm32") {
        menu = menu.action(
            Icon::UploadSimple,
            aulos_core::fl!("playlists-menu-export"),
            move |app, _, cx| export(app, &c, cx),
        );
    }
    menu.item(
        crate::overlay::MenuItem::new(Some(Icon::Trash), aulos_core::fl!("playlists-menu-delete"))
            .danger()
            .on_select(move |app, window, cx| open_delete(app, &d, window, cx)),
    )
}
