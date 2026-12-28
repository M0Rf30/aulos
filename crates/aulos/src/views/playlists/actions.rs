//! Playing, deleting, importing and exporting playlists.

use super::*;

// ---------------------------------------------------------------------------
// What the controls do
// ---------------------------------------------------------------------------

pub(super) fn playlist_index(app: &AulosApp, id: &str) -> Option<usize> {
    app.session
        .playlists
        .playlists
        .iter()
        .position(|p| p.id == id)
}

pub(super) fn edit_rules(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    if let Some(idx) = app
        .session
        .playlists
        .smart_playlists
        .iter()
        .position(|p| p.id == id)
    {
        app.session.playlists.edit_smart_playlist(idx);
        cx.notify();
    }
}

pub(super) fn save_rules(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let info = app
        .session
        .playlists
        .smart_playlist_editor
        .as_ref()
        .map(|e| {
            (
                e.playlist.id == 0,
                e.playlist.name.clone(),
                e.errors.is_empty(),
            )
        });
    let effect = app.session.playlists.save_smart_editor();
    app.run(effect, cx);
    if let Some((true, name, true)) = info {
        let known = named(app, true, &name);
        app.views.playlists.select_new = Some((true, name, known, Instant::now()));
    }
}

pub(super) enum Source {
    Tracks(Vec<Track>),
    /// A smart playlist not currently shown: resolve it by index.
    Resolve(usize),
}

pub(super) fn play(
    app: &mut AulosApp,
    sel: &Sel,
    shuffle: bool,
    from: Option<usize>,
    cx: &mut Context<AulosApp>,
) {
    let source = match resolve(app, sel) {
        Some(Cur::Plain(p)) => Some(Source::Tracks(p.tracks.clone())),
        Some(Cur::Smart(p)) => {
            let shown = app.views.playlists.sel.as_ref() == Some(sel);
            let loaded = &app.session.playlists.smart_playlist_tracks;
            if shown && !loaded.is_empty() {
                Some(Source::Tracks(loaded.clone()))
            } else {
                app.session
                    .playlists
                    .smart_playlists
                    .iter()
                    .position(|s| s.id == p.id)
                    .map(Source::Resolve)
            }
        }
        None => None,
    };
    match source {
        Some(Source::Tracks(tracks)) => {
            if tracks.is_empty() {
                return;
            }
            if shuffle {
                home::play_shuffled(app, tracks, cx);
            } else {
                let update = app.session.play_tracks(tracks, from.unwrap_or(0));
                app.run(update, cx);
            }
        }
        Some(Source::Resolve(idx)) => {
            if shuffle && !app.session.config.config.shuffle {
                app.toggle_shuffle(cx);
            }
            let effect = app.session.playlists.resolve_smart_playlist(idx);
            app.run(effect, cx);
        }
        None => {}
    }
}

pub(super) fn delete(app: &mut AulosApp, sel: &Sel, cx: &mut Context<AulosApp>) {
    match sel {
        Sel::Plain(id) => {
            if let Some(idx) = playlist_index(app, id) {
                let effect = app.session.delete_playlist(idx);
                app.run(effect, cx);
            }
        }
        Sel::Smart(id) => {
            // Its rules editor goes with it.
            let playlists = &mut app.session.playlists;
            if playlists
                .smart_playlist_editor
                .as_ref()
                .is_some_and(|e| e.playlist.id == *id)
            {
                playlists.cancel_smart_editor();
            }
            let effect = app
                .session
                .playlists
                .smart_playlists
                .iter()
                .position(|p| p.id == *id)
                .and_then(|idx| app.session.playlists.delete_smart_playlist(idx));
            if let Some(effect) = effect {
                app.run(effect, cx);
            }
        }
    }
    let st = &mut app.views.playlists;
    if st.sel.as_ref() == Some(sel) {
        st.sel = None;
        app.views.selection.clear();
    }
    cx.notify();
}

// ---------------------------------------------------------------------------
// Playlist files
// ---------------------------------------------------------------------------

/// "Import": picks playlist files and imports them.
pub(super) fn import(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = Filter::new(
        aulos_core::fl!("playlists-filter-import"),
        aulos_core::library::m3u::PLAYLIST_EXTENSIONS
            .iter()
            .copied(),
    );
    app.pick_files(
        aulos_core::fl!("playlists-import-dialog-title"),
        Some(filter),
        cx,
        |app, paths, cx| {
            let effect = aulos_core::session::import_playlist_files(paths);
            app.run(effect, cx);
        },
    );
}

/// "Export": asks where to save, then writes the playlist as an M3U file.
pub(super) fn export(app: &mut AulosApp, sel: &Sel, cx: &mut Context<AulosApp>) {
    let found: Option<Option<(String, ExportSource)>> = match sel {
        Sel::Plain(id) => playlist_index(app, id).map(|idx| {
            if app.session.playlists.playlist_tracks(idx).is_none() {
                None
            } else {
                app.session.playlists.export_tracks(idx)
            }
        }),
        Sel::Smart(id) => app
            .session
            .playlists
            .smart_playlists
            .iter()
            .position(|p| p.id == *id)
            .map(|idx| app.session.playlists.export_smart(idx)),
    };
    let Some(found) = found else { return };
    let Some((name, source)) = found else {
        app.toast(aulos_core::fl!("playlists-export-empty"), cx);
        return;
    };
    // A staged file (Android) is written away from where it ends up: entries relative to it
    // would point nowhere.
    let relative =
        app.session.config.config.m3u_relative_paths && !crate::dialogs::SAVES_ARE_STAGED;
    let default_name = format!(
        "{}.m3u8",
        aulos_core::library::playlist_io::sanitize_file_name(&name)
    );
    let filter = Filter::new(aulos_core::fl!("playlists-filter-m3u"), ["m3u8", "m3u"]);
    app.save_file(
        aulos_core::fl!("playlists-export-dialog-title"),
        default_name,
        Some(filter),
        cx,
        move |_, mut path, cx| {
            if path.extension().is_none() {
                path.set_extension("m3u8");
            }
            cx.spawn(async move |this, cx| {
                let result =
                    aulos_core::session::export_playlist(source, path.clone(), relative).await;
                // The file may be a staged copy of the document the user chose.
                let result = match result {
                    Ok(outcome) => crate::dialogs::commit_save(&path).await.map(|()| outcome),
                    Err(reason) => Err(reason),
                };
                this.update(cx, |app, cx| match result {
                    Ok(outcome) => {
                        let file = outcome
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let text = if outcome.skipped > 0 {
                            aulos_core::fl!(
                                "playlists-export-done-skipped",
                                count = outcome.written,
                                file = file.as_str(),
                                skipped = outcome.skipped
                            )
                        } else {
                            aulos_core::fl!(
                                "playlists-export-done",
                                count = outcome.written,
                                file = file.as_str()
                            )
                        };
                        app.toast(text, cx);
                    }
                    Err(reason) => app.toast_error(
                        aulos_core::fl!("playlists-export-failed", reason = reason.as_str()),
                        cx,
                    ),
                })
                .ok();
            })
            .detach();
        },
    );
}
