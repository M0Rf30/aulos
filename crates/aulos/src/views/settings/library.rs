//! The Library section: music folders, folder watching, artist-tag splitting, compilations.

use std::path::PathBuf;

use aulos_core::library::artist_tags::{DEFAULT_DELIMITERS, parse_delimiters_input};
use aulos_core::library::scan_progress::{RootReport, RootStatus};
use gpui::{Context, Div, ParentElement, Styled, div};

use super::controls::{Env, heading, note, row, section, toggle_row};
use super::{Access, access_of};
use crate::app::AulosApp;
#[cfg(not(target_arch = "wasm32"))]
use crate::dialogs::Filter;
use crate::theme::dp;
use crate::widgets::{Icon, IconButton, Pill, PillKind, TextField, icon};

/// Per music folder: tracks under it, and whether it exists on disk; recomputed when the
/// library or the folder list changes.
#[derive(Default)]
pub struct FolderCache {
    generation: Option<u64>,
    dirs: Vec<PathBuf>,
    info: Vec<(usize, bool)>,
}

fn refresh_folder_cache(app: &mut AulosApp) {
    let generation = app.session.library.generation();
    let dirs = &app.session.config.config.music_dirs;
    let cache = &app.views.settings.folders;
    if cache.generation == Some(generation) && cache.dirs == *dirs {
        return;
    }
    let info = dirs
        .iter()
        .map(|d| {
            (
                app.session
                    .library
                    .tracks
                    .iter()
                    .filter(|t| t.path.starts_with(d))
                    .count(),
                aulos_core::library::music_dir_exists(d),
            )
        })
        .collect();
    app.views.settings.folders = FolderCache {
        generation: Some(generation),
        dirs: dirs.clone(),
        info,
    };
}

pub(super) fn rescan(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let reload = app.session.scan_library();
    app.run(reload, cx);
}

/// Opens the native folder chooser (the browser's, which grants access instead of handing out a
/// path); the folder picked is added and scanned.
pub fn pick_folder(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.settings.picking_folder {
        return;
    }
    app.views.settings.picking_folder = true;
    cx.spawn(async move |this, cx| {
        let picked =
            crate::dialogs::pick_music_folder(&aulos_core::fl!("settings-pick-folder-title")).await;
        // Reading the folder can hang on a stalled network mount: probe it off the UI thread.
        let probed = match picked {
            Ok(Some(path)) => {
                let probe = path.clone();
                let readable = cx
                    .background_executor()
                    .spawn(async move { std::fs::read_dir(probe).map(drop) })
                    .await;
                Ok(Some((path, readable)))
            }
            Ok(None) => Ok(None),
            Err(reason) => Err(reason),
        };
        this.update(cx, |app, cx| {
            app.views.settings.picking_folder = false;
            match probed {
                // A folder the portal handed back but that cannot be read is no library folder
                // (a browser folder is a virtual path, readable only through `web_fs`).
                Ok(Some((path, readable))) => match readable {
                    Ok(()) => add_folder(app, path, cx),
                    Err(_) if cfg!(target_arch = "wasm32") => add_folder(app, path, cx),
                    Err(e) => app.toast_error(
                        aulos_core::fl!("settings-add-folder-failed", reason = e.to_string()),
                        cx,
                    ),
                },
                // Dismissing the dialog is not worth a toast.
                Ok(None) => {}
                Err(reason) => app.toast_error(
                    aulos_core::fl!("settings-add-folder-failed", reason = reason),
                    cx,
                ),
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

fn add_folder(app: &mut AulosApp, path: PathBuf, cx: &mut Context<AulosApp>) {
    let added = app.session.add_music_dir(path);
    // In the browser a folder picked again (to hand its files back after a reload) is already
    // listed, but still has to be read.
    if added || cfg!(target_arch = "wasm32") {
        rescan(app, cx);
    }
}

pub fn view(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let pal = env.pal;
    refresh_folder_cache(app);
    let scanning = app.session.library.scanning;
    let picking = app.views.settings.picking_folder;
    let mut sec = section(
        heading(
            env,
            aulos_core::fl!("settings-library"),
            if scanning {
                aulos_core::fl!("settings-library-scanning")
            } else {
                aulos_core::fl!("settings-library-note")
            },
        )
        .mb(dp(4.0)),
    );

    let report = app.session.library.scan_progress.last_report();
    let folders: Vec<FolderRow> = app
        .views
        .settings
        .folders
        .dirs
        .iter()
        .zip(&app.views.settings.folders.info)
        .map(|(d, (n, ok))| {
            let result = report
                .as_ref()
                .and_then(|r| r.root(d))
                .and_then(scan_result_line);
            (d.display().to_string(), *n, *ok, access_of(d), result)
        })
        .collect();
    if folders.is_empty() {
        sec = sec.child(
            note(env, aulos_core::fl!("settings-folders-empty"))
                .text_color(pal.text_2)
                .pb(dp(8.0)),
        );
    }
    for (i, (path, tracks, exists, access, result)) in folders.into_iter().enumerate() {
        let (meta, color) = match access {
            Access::NeedsPermission => (
                aulos_core::fl!("settings-folder-tracks-allow", count = tracks),
                pal.warn,
            ),
            Access::NeedsRepick => (
                aulos_core::fl!("settings-folder-tracks-repick", count = tracks),
                pal.warn,
            ),
            Access::Granted if exists => (
                aulos_core::fl!("settings-folder-tracks", count = tracks),
                pal.text_2,
            ),
            Access::Granted => (aulos_core::fl!("settings-folder-unavailable"), pal.warn),
        };
        // What the folder needs before it can be read again: a rescan once it can be.
        let (label, glyph, enabled) = match access {
            Access::Granted => (
                aulos_core::fl!("settings-folder-rescan"),
                Icon::ArrowClockwise,
                !scanning,
            ),
            Access::NeedsPermission => (
                aulos_core::fl!("settings-folder-allow"),
                Icon::LockKeyOpen,
                true,
            ),
            Access::NeedsRepick => (
                aulos_core::fl!("settings-folder-pick-again"),
                Icon::FolderOpen,
                !picking,
            ),
        };
        let folder = app.views.settings.folders.dirs.get(i).cloned();
        let rescan_button = Pill::new(("folder-rescan", i), label, PillKind::Secondary)
            .icon(glyph)
            .height(28.0)
            .enabled(enabled)
            .on_click(cx.listener(move |app, _, _, cx| match access {
                Access::Granted => rescan(app, cx),
                Access::NeedsPermission => {
                    if let Some(path) = folder.clone() {
                        super::allow_folders(vec![path], cx);
                    }
                }
                Access::NeedsRepick => pick_folder(app, cx),
            }));
        let remove = IconButton::new(("folder-remove", i), Icon::Trash, pal.text_3, pal.hover)
            .size(28.0, 15.0)
            .tip(aulos_core::fl!("settings-folder-remove-tip"))
            .on_click(cx.listener(move |app, _, _, cx| {
                if app.session.remove_music_dir(i) {
                    rescan(app, cx);
                }
            }));
        let result_line = result.map(|(text, warn)| {
            div()
                .text_size(dp(12.0))
                .text_color(if warn { pal.warn } else { pal.text_3 })
                .child(text)
        });
        sec = sec.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(12.0))
                .min_h(dp(52.0))
                .py(dp(8.0))
                .px(dp(12.0))
                .mb(dp(10.0))
                .rounded(dp(10.0))
                .bg(pal.surface_1)
                .border_1()
                .border_color(pal.stroke)
                .child(icon(Icon::FolderSimple, 18.0, false, pal.text_2))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(dp(2.0))
                        .child(
                            div()
                                .truncate()
                                .font_family(crate::theme::font_mono())
                                .text_size(dp(12.5))
                                .text_color(pal.text)
                                .child(path),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(dp(12.0))
                                .text_color(color)
                                .child(meta),
                        )
                        .children(result_line),
                )
                .child(rescan_button)
                .child(remove),
        );
    }

    // Add a folder: the chooser, or a typed path.
    let typed = env.f.path.text(cx);
    let typed_path = PathBuf::from(typed.trim());
    let typed_ok = !typed.trim().is_empty() && typed_path.is_dir();
    let add_button = Pill::new(
        "folder-add",
        aulos_core::fl!("settings-folder-add"),
        PillKind::Outline,
    )
    .icon(Icon::Plus)
    .height(28.0)
    .enabled(!picking)
    .on_click(cx.listener(|app, _, _, cx| pick_folder(app, cx)));
    let path_field = env.f.path.clone();
    let add_path = Pill::new(
        "folder-add-path",
        aulos_core::fl!("settings-folder-add-path"),
        PillKind::Secondary,
    )
    .height(28.0)
    .enabled(typed_ok)
    .on_click(cx.listener(move |app, _, _, cx| {
        path_field.clear(cx);
        add_folder(app, typed_path.clone(), cx);
    }));
    // A page has no paths to type, and cannot watch a folder for changes.
    let paths = cfg!(not(target_arch = "wasm32"));
    let mut add_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(10.0))
        .child(add_button);
    if paths {
        add_row = add_row.child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .flex_basis(dp(260.0))
                .max_w(dp(380.0))
                .items_center()
                .gap(dp(10.0))
                .child(
                    div().flex_1().min_w_0().child(
                        TextField::new(&env.f.path)
                            .placeholder(aulos_core::fl!("settings-folder-path-hint")),
                    ),
                )
                .child(add_path),
        );
    }
    sec = sec.child(add_row);

    if paths {
        let watch = app.session.config.config.watch_for_changes;
        sec = sec.child(toggle_row(
            env,
            "set-watch",
            aulos_core::fl!("settings-watch-title"),
            aulos_core::fl!("settings-watch-desc"),
            false,
            watch,
            |app, on, _, cx| {
                app.session.set_watch_for_changes(on);
                cx.notify();
            },
        ));
    }

    sec = sec.child(div().h(dp(26.0)));
    sec = missing_files(app, env, sec, scanning, cx);
    #[cfg(not(target_arch = "wasm32"))]
    {
        sec = sec.child(div().h(dp(26.0)));
        sec = your_data(env, sec, cx);
    }

    // Artist tags.
    let cfg = &app.session.config.config;
    let (split, show_comp, relative) = (
        cfg.split_artist_tags,
        cfg.show_compilations_in_artists,
        cfg.m3u_relative_paths,
    );
    let delimiters = env.f.delimiters.clone();
    let reset_target = delimiters.clone();
    let app_entity = env.app.clone();
    let reset = Pill::new(
        "delimiters-reset",
        aulos_core::fl!("settings-reset"),
        PillKind::Ghost,
    )
    .height(28.0)
    .on_click(cx.listener(move |app, _, _, cx| {
        let defaults: Vec<String> = DEFAULT_DELIMITERS.iter().map(|s| (*s).to_owned()).collect();
        reset_target.set_text(&defaults.join(" | "), cx);
        app.session.set_artist_tag_delimiters(defaults);
    }));
    let field = TextField::new(&delimiters)
        .placeholder("; | feat. | &")
        .on_submit(move |_, cx| app_entity.update(cx, commit_delimiters));
    sec = sec
        .child(div().h(dp(26.0)))
        .child(
            heading(
                env,
                aulos_core::fl!("settings-artist-tags-heading"),
                aulos_core::fl!("settings-artist-tags-note"),
            )
            .mb(dp(4.0)),
        )
        .child(toggle_row(
            env,
            "set-split-artists",
            aulos_core::fl!("settings-split-title"),
            aulos_core::fl!("settings-split-desc"),
            false,
            split,
            |app, v, _, _| app.session.set_split_artist_tags(v),
        ))
        .child(row(
            env,
            aulos_core::fl!("settings-delimiters-title"),
            aulos_core::fl!("settings-delimiters-desc"),
            false,
            330.0,
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(10.0))
                .child(reset)
                .child(div().w(dp(250.0)).child(field)),
        ))
        .child(div().h(dp(26.0)))
        .child(heading(env, aulos_core::fl!("settings-compilations-heading"), "").mb(dp(4.0)))
        .child(toggle_row(
            env,
            "set-show-va",
            aulos_core::fl!("settings-show-va-title"),
            aulos_core::fl!("settings-show-va-desc"),
            false,
            show_comp,
            |app, v, _, _| app.session.set_show_compilations_in_artists(v),
        ))
        .child(toggle_row(
            env,
            "set-m3u-relative",
            aulos_core::fl!("settings-m3u-relative-title"),
            aulos_core::fl!("settings-m3u-relative-desc"),
            false,
            relative,
            |app, v, _, _| {
                app.session.config.config.m3u_relative_paths = v;
                app.session.config.save();
            },
        ));
    sec
}

/// Saves what was typed as the artist tag delimiters, on Enter and when the field loses focus.
pub fn commit_delimiters(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(f) = &app.views.settings.fields else {
        return;
    };
    let parsed = parse_delimiters_input(&f.delimiters.text(cx));
    if parsed != app.session.config.config.artist_tag_delimiters {
        app.session.set_artist_tag_delimiters(parsed);
        cx.notify();
    }
}

/// A folder's path, track count, whether it exists, its access and the line about its last scan.
type FolderRow = (String, usize, bool, Access, Option<(String, bool)>);

/// What the last scan did to a folder, when it is worth saying, and whether it is a warning.
fn scan_result_line(root: &RootReport) -> Option<(String, bool)> {
    let line = match &root.status {
        RootStatus::Unavailable => return None,
        RootStatus::NestedIn(parent) => (
            aulos_core::fl!(
                "settings-folder-result-nested",
                parent = parent.display().to_string()
            ),
            false,
        ),
        RootStatus::Empty => (aulos_core::fl!("settings-folder-result-empty"), true),
        RootStatus::MostlyGone { gone, known } => {
            let (gone, known) = (*gone as u64, *known as u64);
            (
                aulos_core::fl!(
                    "settings-folder-result-mostly-gone",
                    gone = gone,
                    known = known
                ),
                true,
            )
        }
        RootStatus::Incomplete => (aulos_core::fl!("settings-folder-result-incomplete"), true),
        RootStatus::Scanned if root.unreadable > 0 => (
            aulos_core::fl!("settings-folder-result-unreadable", count = root.unreadable),
            true,
        ),
        RootStatus::Scanned
            if root.added + root.updated + root.relocated + root.revived + root.missing > 0 =>
        {
            let added = root.added + root.revived;
            (
                aulos_core::fl!(
                    "settings-folder-result-changes",
                    added = added,
                    updated = root.updated,
                    moved = root.relocated,
                    missing = root.missing
                ),
                false,
            )
        }
        RootStatus::Scanned => return None,
    };
    Some(line)
}

/// Tracks whose file cannot be found, and the way to forget them.
fn missing_files(
    app: &AulosApp,
    env: &Env,
    sec: Div,
    scanning: bool,
    cx: &mut Context<AulosApp>,
) -> Div {
    let pal = env.pal;
    let state = &app.session.maintenance;
    let Some(missing) = &state.missing else {
        return sec;
    };
    let mut sec = sec
        .child(heading(env, aulos_core::fl!("settings-missing-title"), "").mb(dp(4.0)))
        .child(note(env, aulos_core::fl!("settings-missing-note")).pb(dp(8.0)));
    if missing.count == 0 {
        return sec
            .child(note(env, aulos_core::fl!("settings-missing-none")).text_color(pal.text_2));
    }
    sec = sec.child(
        div()
            .pb(dp(6.0))
            .text_size(dp(13.0))
            .text_color(pal.warn)
            .child(aulos_core::fl!(
                "settings-missing-count",
                count = missing.count
            )),
    );
    for track in &missing.sample {
        sec = sec.child(
            div()
                .truncate()
                .font_family(crate::theme::font_mono())
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(track.path.display().to_string()),
        );
    }
    if missing.count > missing.sample.len() {
        let more = (missing.count - missing.sample.len()) as u64;
        sec = sec
            .child(note(env, aulos_core::fl!("settings-missing-more", count = more)).pt(dp(2.0)));
    }
    let count = missing.count;
    sec.child(
        div().pt(dp(10.0)).child(
            Pill::new(
                "missing-purge",
                aulos_core::fl!("settings-missing-purge"),
                PillKind::Secondary,
            )
            .icon(Icon::Trash)
            .height(28.0)
            .enabled(!state.busy && !scanning)
            .on_click(cx.listener(move |app, _, window, cx| {
                app.confirm(
                    aulos_core::fl!("settings-missing-purge"),
                    aulos_core::fl!("settings-missing-purge-confirm", count = count),
                    aulos_core::fl!("remove"),
                    true,
                    |app, _, cx| {
                        let purge = app.session.purge_missing_files();
                        app.run(purge, cx);
                    },
                    window,
                    cx,
                );
            })),
        ),
    )
}

/// Backup, export and import of the user's own data.
#[cfg(not(target_arch = "wasm32"))]
fn your_data(env: &Env, sec: Div, cx: &mut Context<AulosApp>) -> Div {
    let backup = Pill::new(
        "data-backup",
        aulos_core::fl!("settings-data-backup"),
        PillKind::Secondary,
    )
    .icon(Icon::FloppyDisk)
    .height(28.0)
    .on_click(cx.listener(|app, _, _, cx| back_up(app, cx)));
    let export = Pill::new(
        "data-export",
        aulos_core::fl!("settings-data-export"),
        PillKind::Secondary,
    )
    .icon(Icon::UploadSimple)
    .height(28.0)
    .on_click(cx.listener(|app, _, _, cx| export(app, cx)));
    let import = Pill::new(
        "data-import",
        aulos_core::fl!("settings-data-import"),
        PillKind::Secondary,
    )
    .icon(Icon::DownloadSimple)
    .height(28.0)
    .on_click(cx.listener(|app, _, _, cx| import(app, cx)));
    sec.child(heading(env, aulos_core::fl!("settings-data-title"), "").mb(dp(4.0)))
        .child(note(env, aulos_core::fl!("settings-data-note")).pb(dp(10.0)))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(dp(10.0))
                .child(backup)
                .child(export)
                .child(import),
        )
}

/// Runs `work` (a file operation of the maintenance module) on the file the user picked, finishes
/// a staged save, and answers with a toast; `done` gets the successful result first.
#[cfg(not(target_arch = "wasm32"))]
fn finish<T: 'static>(
    work: impl std::future::Future<Output = Result<T, String>> + 'static,
    path: PathBuf,
    staged: bool,
    message: impl FnOnce(T) -> String + 'static,
    after: impl FnOnce(&mut AulosApp, &mut Context<AulosApp>) + 'static,
    cx: &mut Context<AulosApp>,
) {
    cx.spawn(async move |this, cx| {
        let result = match work.await {
            Ok(value) if staged => crate::dialogs::commit_save(&path).await.map(|()| value),
            other => other,
        };
        this.update(cx, |app, cx| match result {
            Ok(value) => {
                app.toast(message(value), cx);
                after(app, cx);
            }
            Err(reason) => {
                app.toast_error(aulos_core::fl!("settings-data-failed", reason = reason), cx)
            }
        })
        .ok();
    })
    .detach();
}

#[cfg(not(target_arch = "wasm32"))]
fn back_up(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = Filter::new(aulos_core::fl!("settings-data-filter-db"), ["db"]);
    app.save_file(
        aulos_core::fl!("settings-data-backup-title"),
        "aulos-library.db".to_owned(),
        Some(filter),
        cx,
        |_, path, cx| {
            let shown = path.display().to_string();
            finish(
                aulos_core::session::back_up_library(path.clone()),
                path,
                crate::dialogs::SAVES_ARE_STAGED,
                move |()| aulos_core::fl!("settings-data-backed-up", path = shown),
                |_, _| {},
                cx,
            );
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn export(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = Filter::new(aulos_core::fl!("settings-data-filter-json"), ["json"]);
    app.save_file(
        aulos_core::fl!("settings-data-export-title"),
        "aulos-favourites-and-playlists.json".to_owned(),
        Some(filter),
        cx,
        |_, mut path, cx| {
            if path.extension().is_none() {
                path.set_extension("json");
            }
            let shown = path.display().to_string();
            finish(
                aulos_core::session::export_user_data(path.clone()),
                path,
                crate::dialogs::SAVES_ARE_STAGED,
                move |summary| {
                    aulos_core::fl!(
                        "settings-data-exported",
                        tracks = summary.tracks,
                        playlists = summary.playlists,
                        path = shown
                    )
                },
                |_, _| {},
                cx,
            );
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn import(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = Filter::new(aulos_core::fl!("settings-data-filter-any"), ["json", "db"]);
    app.pick_file(
        aulos_core::fl!("settings-data-import-title"),
        Some(filter),
        cx,
        |_, path, cx| {
            finish(
                aulos_core::session::import_user_data(path.clone()),
                path,
                false,
                |summary| {
                    let playlists = (summary.playlists_created + summary.playlists_extended) as u64;
                    let unmatched =
                        (summary.tracks_unmatched + summary.playlist_entries_unmatched) as u64;
                    let favourites = summary.favourites_added as u64;
                    let ratings = summary.ratings_set as u64;
                    let plays = summary.plays_added as u64;
                    aulos_core::fl!(
                        "settings-data-imported",
                        favourites = favourites,
                        ratings = ratings,
                        plays = plays,
                        playlists = playlists,
                        unmatched = unmatched
                    )
                },
                // Favourites, ratings and plays changed under the loaded library.
                |app, cx| {
                    let reload = app.session.reload_library();
                    app.run(reload, cx);
                },
                cx,
            );
        },
    );
}
