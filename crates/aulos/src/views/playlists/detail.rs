//! The right column: the playlist's header and its track list.

use super::super::zoom::zoomable;
use super::*;

pub(super) fn right_column(
    app: &mut AulosApp,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let new_editor = editor_is_new(app);

    if new_editor {
        let card = editor_card(app, cx);
        return div()
            .id("playlists-new-editor")
            .size_full()
            .overflow_y_scroll()
            .pr(dp(pad))
            .pb(dp(24.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(6.0))
                    .mb(dp(10.0))
                    .child(icon(Icon::Sparkle, 12.0, true, pal.text_3))
                    .child(
                        div()
                            .text_size(dp(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_3)
                            .child(aulos_core::fl!("new-smart-playlist").to_uppercase()),
                    ),
            )
            .child(card)
            .into_any_element();
    }

    let Some(shape) = shape(app) else {
        let none = app.session.playlists.playlists.is_empty()
            && app.session.playlists.smart_playlists.is_empty();
        let (title, body) = if none {
            (
                aulos_core::fl!("playlists-empty-title"),
                aulos_core::fl!("playlists-empty-body"),
            )
        } else {
            (
                aulos_core::fl!("playlists-pick-title"),
                aulos_core::fl!("playlists-pick-body"),
            )
        };
        let mut state = EmptyState::new(Icon::Playlist, title, body);
        if none {
            state = state.action(
                Pill::new(
                    "playlists-empty-new",
                    aulos_core::fl!("playlists-new"),
                    PillKind::Primary,
                )
                .icon(Icon::Plus)
                .height(32.0)
                .on_click(cx.listener(|app, _, window, cx| begin_create(app, window, cx))),
            );
        }
        return state.into_any_element();
    };

    // The list is virtualised; a change of its shape (rows added or removed, the editor opened
    // or resized) re-measures it, keeping the scroll position.
    let count = shape.items();
    let mut h = DefaultHasher::new();
    (
        app.views.playlists.sel.clone(),
        count,
        shape.editor,
        std::mem::discriminant(&shape.body),
    )
        .hash(&mut h);
    editor_signature(app).hash(&mut h);
    let sig = h.finish();
    let st = &mut app.views.playlists;
    if st.list_sig != sig || st.list.item_count() != count {
        st.list_sig = sig;
        st.list.splice(0..st.list.item_count(), count);
    }
    let shape = Rc::new(shape);
    let rows = {
        let shape = shape.clone();
        list(
            st.list.clone(),
            cx.processor(move |app, ix: usize, _window, cx| right_item(app, &shape, ix, cx)),
        )
        .size_full()
    };
    let scroller = st.list.clone();
    let reorder = st.reorder.clone();
    reorder.begin_frame();
    reorder.tick(window, |distance| scroller.scroll_by(distance));
    auto_scroll(
        div()
            .id("playlists-right")
            .relative()
            .size_full()
            .child(reorder.viewport_probe())
            .pr(dp(pad))
            .pb(dp(24.0)),
        DRAG_LIST,
        st.list.clone(),
        cx,
    )
    .child(rows)
    .into_any_element()
}

pub(super) fn right_item(
    app: &mut AulosApp,
    shape: &Shape,
    ix: usize,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    if ix == 0 {
        let header = detail_header(app, cx);
        return match selection_bar(app, cx) {
            Some(bar) => div().child(header).child(bar).into_any_element(),
            None => header,
        };
    }
    let mut ix = ix - 1;
    if shape.editor {
        if ix == 0 {
            return div()
                .pb(dp(18.0))
                .child(editor_card(app, cx))
                .into_any_element();
        }
        ix -= 1;
    }
    match shape.body {
        Body::Rows(_) => track_row(app, ix, cx),
        Body::Skeleton(_) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(dp(12.0))
            .h(dp(ROW_H))
            .pl(dp(44.0))
            .child(
                div()
                    .w(dp(32.0))
                    .child(skeleton(("pl-sk-cover", ix), None, 32.0, cx)),
            )
            .child(
                div()
                    .w(dp(180.0))
                    .child(skeleton(("pl-sk-title", ix), None, 12.0, cx)),
            )
            .into_any_element(),
        Body::Empty => {
            let smart = matches!(app.views.playlists.sel, Some(Sel::Smart(_)));
            div()
                .text_size(dp(13.5))
                .text_color(app.pal.text_2)
                .child(if smart {
                    aulos_core::fl!("playlists-no-songs-smart")
                } else {
                    aulos_core::fl!("playlists-no-songs")
                })
                .into_any_element()
        }
    }
}

pub(super) fn detail_header(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let Some(sel) = app.views.playlists.sel.clone() else {
        return div().into_any_element();
    };
    let Some(cur) = resolve(app, &sel) else {
        return div().into_any_element();
    };
    let tracks = tracks_of(app, &cur);
    let (kind, glyph, meta, has, smart_id, name) = match &cur {
        Cur::Plain(p) => {
            let secs = plain_secs(p);
            let n = p.tracks.len().max(p.track_count as usize);
            let meta = if secs > 0 {
                aulos_core::fl!(
                    "playlists-meta-duration",
                    songs = songs(n),
                    duration = duration_long(secs)
                )
            } else {
                songs(n)
            };
            (
                aulos_core::fl!("playlists-kind-playlist").to_uppercase(),
                Icon::Playlist,
                meta,
                !tracks.is_empty(),
                None,
                p.name.clone(),
            )
        }
        Cur::Smart(p) => {
            let secs: u64 = tracks.iter().map(|t| t.duration.as_secs()).sum();
            let n = if tracks.is_empty() {
                p.track_count
            } else {
                tracks.len()
            };
            // A limit that cuts the matches reads "50 of 118 matching songs".
            let total = app.session.playlists.smart_playlist_total;
            let count = if total > n && !tracks.is_empty() {
                aulos_core::fl!("playlists-matching-songs", count = n, total = total)
            } else {
                songs(n)
            };
            let meta = if secs > 0 {
                aulos_core::fl!(
                    "playlists-smart-meta-duration",
                    count = count,
                    duration = duration_long(secs)
                )
            } else {
                aulos_core::fl!("playlists-smart-meta", count = count)
            };
            (
                aulos_core::fl!("playlists-kind-smart").to_uppercase(),
                Icon::Sparkle,
                meta,
                !tracks.is_empty() || p.track_count > 0,
                Some(p.id),
                p.name.clone(),
            )
        }
    };
    let smart = smart_id.is_some();
    let editing = smart_id.is_some_and(|id| {
        app.session
            .playlists
            .smart_playlist_editor
            .as_ref()
            .is_some_and(|e| e.playlist.id == id)
    });
    let keys = app.views.playlists.mosaic.clone();
    let mosaic = mosaic(app, &keys, &name, cx);

    let mut buttons = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_x(dp(8.0))
        .gap_y(dp(6.0));
    let s = sel.clone();
    buttons = buttons.child(
        Pill::new("pl-play", aulos_core::fl!("play"), PillKind::Primary)
            .icon(Icon::Play)
            .height(32.0)
            .enabled(has)
            .on_click(cx.listener(move |app, _, _, cx| play(app, &s, false, None, cx))),
    );
    let s = sel.clone();
    buttons = buttons.child(
        Pill::new(
            "pl-shuffle",
            aulos_core::fl!("shuffle"),
            PillKind::Secondary,
        )
        .icon(Icon::Shuffle)
        .height(32.0)
        .enabled(has)
        .on_click(cx.listener(move |app, _, _, cx| play(app, &s, true, None, cx))),
    );
    if let Some(id) = smart_id {
        buttons = buttons.child(
            Pill::new(
                "pl-edit",
                aulos_core::fl!("playlists-edit-rules"),
                if editing {
                    PillKind::Active
                } else {
                    PillKind::Secondary
                },
            )
            .icon(Icon::SlidersHorizontal)
            .height(32.0)
            .on_click(cx.listener(move |app, _, _, cx| edit_rules(app, id, cx))),
        );
    } else {
        let s = sel.clone();
        buttons = buttons.child(
            Pill::new(
                "pl-rename",
                aulos_core::fl!("rename-playlist"),
                PillKind::Secondary,
            )
            .icon(Icon::PencilSimple)
            .height(32.0)
            .on_click(cx.listener(move |app, _, window, cx| open_rename(app, &s, window, cx))),
        );
    }
    let s = sel.clone();
    if !cfg!(target_arch = "wasm32") {
        buttons = buttons.child(
            Pill::new(
                "pl-export",
                aulos_core::fl!("playlists-export"),
                PillKind::Secondary,
            )
            .icon(Icon::UploadSimple)
            .height(32.0)
            .on_click(cx.listener(move |app, _, _, cx| export(app, &s, cx))),
        );
    }
    let s = sel;
    buttons = buttons.child(
        Pill::new(
            "pl-delete",
            aulos_core::fl!("delete-playlist"),
            PillKind::Danger,
        )
        .icon(Icon::Trash)
        .height(32.0)
        .on_click(cx.listener(move |app, _, window, cx| open_delete(app, &s, window, cx))),
    );

    let info = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(dp(6.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(6.0))
                .child(icon(glyph, 12.0, smart, pal.text_3))
                .child(
                    div()
                        .text_size(dp(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_3)
                        .child(kind),
                ),
        )
        .child(
            div()
                .truncate()
                .text_size(dp(30.0))
                .font_weight(FontWeight::BOLD)
                .text_color(pal.text)
                .child(name),
        )
        .child(
            div()
                .truncate()
                .text_size(dp(13.0))
                .text_color(pal.text_2)
                .child(meta),
        );
    let top = div()
        .flex()
        .flex_row()
        .items_end()
        .gap(dp(20.0))
        .child(mosaic);
    // In a narrow column the buttons wrap to several lines: they go under the cover and title,
    // and the height follows them.
    let header = if app.narrow() {
        div()
            .flex()
            .flex_col()
            .gap(dp(12.0))
            .child(top.child(info))
            .child(buttons)
    } else {
        top.h(dp(HEADER_H))
            .child(info.child(div().h(dp(2.0))).child(buttons))
    };

    div().pb(dp(18.0)).child(header).into_any_element()
}

/// The 120 dp header cover: a 2×2 mosaic of the playlist's albums (one cover when it has a
/// single album, a gradient when it has none).
pub(super) fn mosaic(
    app: &mut AulosApp,
    keys: &[String],
    seed: &str,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pal = app.pal;
    let frame = div()
        .flex_none()
        .size(dp(120.0))
        .rounded(dp(10.0))
        .shadow_lg();
    if keys.len() < 2 {
        let key = keys.first().map_or(seed, String::as_str);
        let image = keys
            .first()
            .and_then(|k| app.covers.thumb(k, &app.session.library.covers, cx));
        let mut frame = frame.id("playlist-cover");
        if image.is_some() {
            let (key, title) = (key.to_owned(), seed.to_owned());
            frame = zoomable(frame, &pal).on_click(cx.listener(move |app, _, window, cx| {
                let track = shown_tracks(app)
                    .and_then(|tracks| tracks.iter().find(|t| t.cover_key() == key))
                    .cloned();
                if let Some(track) = track {
                    app.zoom_cover(&key, &track, title.clone(), window, cx);
                }
            }));
        }
        return frame
            .child(cover(image, 120.0, 10.0, key, pal))
            .into_any_element();
    }
    let mut grid = frame.overflow_hidden().flex().flex_row().flex_wrap();
    for q in 0..4usize {
        let key = &keys[q % keys.len()];
        let image = app.covers.thumb(key, &app.session.library.covers, cx);
        grid = grid.child(cover(image, 60.0, 0.0, key, pal));
    }
    grid.into_any_element()
}

pub(super) fn track_row(app: &mut AulosApp, i: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let (pal, accent) = (app.pal, app.accent);
    let Some(sel) = app.views.playlists.sel.clone() else {
        return div().into_any_element();
    };
    let Some(track) = shown_tracks(app).and_then(|t| t.get(i)).cloned() else {
        return div().into_any_element();
    };
    let track = Arc::new(track);
    let plain_id = match &sel {
        Sel::Plain(id) => Some(id.clone()),
        Sel::Smart(_) => None,
    };
    let editing = if plain_id.is_some() {
        app.session.playlist_editing()
    } else {
        PlaylistEditing {
            remove: false,
            reorder: false,
        }
    };
    let current = app
        .session
        .playback
        .current_track
        .as_ref()
        .is_some_and(|c| c.id == track.id && c.source_uri == track.source_uri);
    let selected = picked(app, &track);
    let at: TrackAt = Rc::new(|app, i| {
        shown_tracks(app)
            .and_then(|t| t.get(i))
            .cloned()
            .map(Arc::new)
    });
    let cols = Columns::media(false, !app.narrow());
    let this = cx.entity();
    let touch = app.compact() || gesture::touch_ui();
    let reorder = app.views.playlists.reorder.clone();

    let remove = (editing.remove && plain_id.is_some()).then(|| {
        let id = plain_id.clone().unwrap_or_default();
        let remove_name = aulos_core::fl!("remove");
        div()
            .id(("pl-remove", i))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(dp(if touch { 36.0 } else { 24.0 }))
            .rounded(dp(radius::SM))
            .cursor_pointer()
            .tooltip(tip(remove_name.clone()))
            .role(Role::Button)
            .aria_label(remove_name)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(idx) = playlist_index(app, &id) {
                    app.views.selection.clear();
                    let effect = app.session.remove_track_from_playlist(idx, i);
                    app.run(effect, cx);
                }
            }))
            .child(
                div()
                    .when(!touch, |d| {
                        d.invisible().group_hover_style("trk", |s| s.visible())
                    })
                    .child(icon(Icon::X, 13.0, false, pal.text_3)),
            )
    });
    // Touch has no mouse drag: the grip is the handle of a reorder.
    let grip = editing.reorder.then(|| {
        let (id, this) = (plain_id.clone().unwrap_or_default(), this.clone());
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h_full()
            .w(dp(if touch { 28.0 } else { 14.0 }))
            .child(
                div()
                    .when(!touch, |d| {
                        d.invisible().group_hover_style("trk", |s| s.visible())
                    })
                    .child(icon(Icon::DotsSixVertical, 14.0, false, pal.text_3)),
            )
            .child(
                reorder.handle("playlist-grip", i, move |from, slot, _, cx| {
                    if let Some(to) = drop_target(from, slot) {
                        this.update(cx, |app, cx| {
                            if let Some(idx) = playlist_index(app, &id) {
                                let effect = app.session.move_playlist_track(idx, from, to);
                                app.run(effect, cx);
                            }
                        });
                    }
                }),
            )
    });

    let click_sel = sel.clone();
    let mut row = cover_track_row(
        app,
        cx,
        ("playlist-row", i),
        &track,
        (i + 1).to_string(),
        Subtitle::Artist,
        cols,
        current,
        selected,
        Some(i),
        row_click(i, track.clone(), at, move |app, cx| {
            play(app, &click_sel, false, Some(i), cx);
        }),
    )
    .height(ROW_H);
    if let Some(grip) = grip {
        row = row.leading(grip);
    }
    if let Some(remove) = remove {
        row = row.trailing(remove);
    }
    if !editing.reorder {
        return row.into_any_element();
    }
    let drop_id = plain_id.unwrap_or_default();
    let label = track.title.clone().into();
    row.decorate(move |row| {
        reorderable(
            row.child(reorder.row_probe(i)),
            DRAG_LIST,
            i,
            label,
            &reorder,
            accent,
            move |from, to, cx| {
                this.update(cx, |app, cx| {
                    if let Some(idx) = playlist_index(app, &drop_id) {
                        let effect = app.session.move_playlist_track(idx, from, to);
                        app.run(effect, cx);
                    }
                });
            },
        )
    })
    .into_any_element()
}
