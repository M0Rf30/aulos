//! The tag editor's actions and background jobs: `aulos_core::tagger::TaggerState` decides what
//! happens, this turns messages into state transitions, runs the jobs a transition asks for
//! (`aulos_core::tagger::work`, on the app's tokio runtime) and feeds their events back.

use std::path::PathBuf;
use std::sync::Arc;

use aulos_core::online::{acoustid, musicbrainz};
use aulos_core::tagger::edit::PICTURE_KINDS;
use aulos_core::tagger::lookup as tagger_lookup;
use aulos_core::tagger::{
    ClusterKey, SaveMode, SaveSummary, ScanStep, TagAction, TaggerEvent, TaggerMessage,
    is_taggable, work,
};
use gpui::Context;

use crate::app::AulosApp;
use crate::dialogs::Filter;
use crate::route::Route;
use crate::widgets::render_image;

/// Runs one of the editor's background jobs on the runtime and feeds its event back.
pub(super) fn spawn<F>(app: &AulosApp, cx: &mut Context<AulosApp>, job: F)
where
    F: Future<Output = TaggerEvent> + Send + 'static,
{
    let (tx, rx) = futures::channel::oneshot::channel();
    app.spawner.spawn(async move {
        let _ = tx.send(job.await);
    });
    cx.spawn(async move |this, cx| {
        match rx.await {
            Ok(event) => {
                this.update(cx, |app, cx| handle_event(app, event, cx)).ok();
            }
            // The job panicked and never sent its result: release what waits for it.
            Err(_) => {
                this.update(cx, |app, cx| {
                    app.session
                        .tagger
                        .abort_jobs(&aulos_core::fl!("tagger-ui-job-failed"));
                    cx.notify();
                })
                .ok();
            }
        }
    })
    .detach();
}

fn spawn_all<F>(app: &AulosApp, cx: &mut Context<AulosApp>, batch: impl IntoIterator<Item = F>)
where
    F: Future<Output = TaggerEvent> + Send + 'static,
{
    for job in batch {
        spawn(app, cx, job);
    }
}

fn notice(app: &mut AulosApp, error: bool, text: impl Into<String>) {
    app.session.tagger.set_notice(error, text.into());
}

/// Hands the app's tag editor settings to the editor before it starts jobs.
fn sync_settings(app: &mut AulosApp) {
    app.session
        .tagger
        .sync_settings(&app.session.config.config.tagger);
}

/// Applies the results of decoding for pictures the table shows for the first time.
pub(super) fn decode_thumbs(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let wanted = app.views.tagger.thumbs.take_missing(&app.session.tagger);
    for (hash, bytes) in wanted {
        spawn(app, cx, work::decode_thumb(hash, bytes));
    }
}

/// Opens the editor on the local `tracks` and runs `action` once they are loaded.
pub fn open_tracks(
    app: &mut AulosApp,
    tracks: &[aulos_core::library::Track],
    action: TagAction,
    cx: &mut Context<AulosApp>,
) {
    let paths: Vec<PathBuf> = tracks
        .iter()
        .filter(|t| is_taggable(t))
        .map(|t| t.path.clone())
        .collect();
    if paths.is_empty() {
        return;
    }
    sync_settings(app);
    app.navigate(Route::Tagger, cx);
    start_load(app, paths, true, Some(action), cx);
    run_ready_action(app, cx);
}

/// Files or folders dropped on the page.
pub(super) fn dropped(app: &mut AulosApp, paths: &[PathBuf], cx: &mut Context<AulosApp>) {
    sync_settings(app);
    let (dirs, files): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|p| p.is_dir());
    for dir in dirs {
        spawn(app, cx, work::folder_files(dir));
    }
    if !files.is_empty() {
        let select = app.session.tagger.is_empty();
        start_load(app, files, select, None, cx);
    }
}

pub(super) fn dispatch(app: &mut AulosApp, msg: TaggerMessage, cx: &mut Context<AulosApp>) {
    use TaggerMessage as M;
    sync_settings(app);
    // Anything but typing ends the typing session: the next keystroke is a new undo step.
    if !matches!(msg, M::EditField { .. }) {
        app.session.tagger.seal_edit();
        app.views.tagger.typing = None;
    }
    match msg {
        // Files.
        M::AddFiles => pick_files(app, cx),
        M::AddFolder => pick_folder(app, cx),
        M::SelectFile(id) => app.session.tagger.select_only(id),
        M::ToggleFile(id) => app.session.tagger.toggle(id),
        M::SelectCluster(key) => app.session.tagger.select_cluster(&key),
        M::ToggleCluster(key) => app.session.tagger.toggle_cluster(&key),
        M::SelectAll => app.session.tagger.select_all(),
        M::ClearSelection => app.session.tagger.clear_selection(),
        M::RemoveSelected => {
            app.session.tagger.request_remove_selected();
        }
        M::ClearAll => {
            app.session.tagger.request_clear();
        }
        M::ConfirmDiscard => {
            if let Some(request) = app.session.tagger.accept_confirm() {
                spawn_all(app, cx, work::load(request));
            }
        }
        M::Reload => {
            if let Some(request) = app.session.tagger.request_reload() {
                spawn_all(app, cx, work::load(request));
            }
        }
        M::CancelDiscard => app.session.tagger.cancel_confirm(),

        // Metadata table.
        M::EditField { key, text } => app.session.tagger.set_field_text(&key, text),
        M::RevertField(key) => app.session.tagger.revert_field(&key),
        M::DeleteField(key) => app.session.tagger.delete_field(&key),
        M::AddFieldKnown(index) => app.session.tagger.set_add_known(Some(index)),
        M::AddFieldCustom(name) => app.session.tagger.set_add_custom(name),
        M::AddFieldValue(value) => app.session.tagger.set_add_value(value),
        M::AddFieldCommit => {
            // A refused form keeps its error in the state, shown under it.
            if app.session.tagger.commit_add_field().is_ok() {
                app.views.tagger.add_open = false;
                app.views.tagger.inputs.remove("add-custom");
                app.views.tagger.inputs.remove("add-value");
            }
        }

        // History.
        M::Undo => {
            app.session.tagger.undo();
        }
        M::Redo => {
            app.session.tagger.redo();
        }

        // Tools over the selection.
        M::ApplyBatch { op, ids } => match app.session.tagger.apply_batch(&op, &ids) {
            Ok(count) => tool_done(app, count),
            Err(error) => notice(app, true, super::tools::batch_error_text(&error)),
        },
        M::ApplyFilename {
            pattern,
            underscores,
            ids,
        } => {
            let count = app
                .session
                .tagger
                .apply_filename(&pattern, underscores, &ids);
            tool_done(app, count);
        }
        M::RenameFiles {
            script,
            base,
            options,
            ids,
        } => {
            let plan = app
                .session
                .tagger
                .rename_plan(&script, base.as_deref(), &ids);
            match app.session.tagger.begin_rename(&plan) {
                Some(job) => spawn(app, cx, work::rename_files(job, options)),
                None => notice(app, false, aulos_core::fl!("tagger-tool-nochange")),
            }
        }

        // Cover art.
        M::AddPicture => pick_image(app, cx),
        M::AddPictureUrl(url) => {
            let kind = app.session.tagger.new_picture_kind();
            let files = app.session.tagger.selection_ids();
            spawn(app, cx, work::fetch_image_url(url, kind, files));
        }
        M::NewPictureKind(index) => {
            if let Some(&kind) = PICTURE_KINDS.get(index) {
                app.session.tagger.set_new_picture_kind(kind);
            }
        }
        M::RemovePicture { hash, kind } => app.session.tagger.remove_picture(hash, kind),
        M::SetPictureKind {
            hash,
            kind,
            new_kind,
        } => app.session.tagger.set_picture_kind(hash, kind, new_kind),
        M::RevertPictures => app.session.tagger.revert_pictures(),
        M::FetchCover => {
            if let Some(request) = app.session.tagger.fetch_cover_for_selection() {
                spawn(app, cx, work::cover(request));
            }
        }

        // MusicBrainz match review.
        M::ToggleKeep(key) => app.session.tagger.toggle_keep(&key),
        M::KeepAll(keep) => app.session.tagger.set_keep_all(keep),
        M::AssignTrack { file, track } => app.session.tagger.reassign_track(file, track),
        M::LoadVersions => {
            if let Some(request) = app.session.tagger.begin_versions() {
                spawn(app, cx, work::versions(request));
            }
        }
        M::ReapplyRelease => app.session.tagger.reapply_release(),

        // Save / revert.
        M::Save => start_save(app, cx),
        M::CancelSave => app.session.tagger.cancel_save(),
        M::SaveOverwrite => {
            let jobs = app.session.tagger.begin_save_with(SaveMode::Overwrite);
            spawn_all(app, cx, jobs.into_iter().map(work::save));
        }
        M::UndoSave => {
            let jobs = app.session.tagger.begin_undo_save();
            spawn_all(app, cx, jobs.into_iter().map(work::save));
        }
        M::CancelLoad => app.session.tagger.cancel_load(),
        M::RevertSelected => app.session.tagger.revert_selected(),
        M::RevertAll => app.session.tagger.revert_all(),

        // MusicBrainz.
        M::Lookup => start_lookup(app, cx),
        M::LookupCluster(key) => {
            app.session.tagger.select_cluster(&key);
            start_lookup(app, cx);
        }
        M::QueryArtist(artist) => app.session.tagger.set_query_artist(artist),
        M::QueryAlbum(album) => app.session.tagger.set_query_album(album),
        M::SearchAgain => {
            if let Some(request) = app.session.tagger.search_again() {
                spawn(app, cx, work::search(request));
            }
        }
        M::SetProvider(provider) => {
            if let Some(request) = app.session.tagger.set_provider(provider) {
                spawn(app, cx, work::search(request));
            }
        }
        M::ChooseRelease(id) => {
            if let Some(request) = app.session.tagger.choose_release(&id) {
                spawn(app, cx, work::release(request));
            }
        }
        M::DiscardRelease => app.session.tagger.discard_release(),
        M::CloseLookup => app.session.tagger.close_lookup(),
        M::OpenReleasePage(id) => report_open(app, tagger_lookup::open_release_page(&id)),
        M::OpenRecordingPage(id) => report_open(app, musicbrainz::open_recording_page(&id)),
        M::OpenAcoustIdPage(id) => report_open(app, acoustid::open_track_page(&id)),
        M::AddAsRelease(cluster) => start_seed(app, cluster, cx),

        // AcoustID.
        M::Scan => start_scan(app, cx),
        M::ScanCluster(key) => {
            app.session.tagger.select_cluster(&key);
            start_scan(app, cx);
        }
        M::CancelScan => app.session.tagger.cancel_scan(),
        M::CancelSubmit => app.session.tagger.cancel_submit(),
        M::CancelLookup => app.session.tagger.cancel_lookup(),
        M::SubmitAcoustIds => start_submit(app, cx),

        // Page chrome.
        M::OpenSettings => app.navigate(Route::Settings, cx),
        M::DismissNotice => app.session.tagger.dismiss_notice(),
    }
    cx.notify();
}

fn handle_event(app: &mut AulosApp, event: TaggerEvent, cx: &mut Context<AulosApp>) {
    sync_settings(app);
    apply_event(app, event, cx);
    cx.notify();
}

fn apply_event(app: &mut AulosApp, event: TaggerEvent, cx: &mut Context<AulosApp>) {
    use TaggerEvent as E;
    match event {
        E::FilesPicked(Ok(paths)) => {
            if paths.is_empty() {
                return;
            }
            // Files added to an empty editor are selected so the table shows them right away;
            // later additions keep the selection.
            let select = app.session.tagger.is_empty();
            start_load(app, paths, select, None, cx);
            run_ready_action(app, cx);
        }
        E::FilesPicked(Err(error)) | E::FolderPicked(Err(error)) => notice(
            app,
            true,
            aulos_core::fl!("tagger-ui-add-files-failed", error = error.to_string()),
        ),
        E::FolderPicked(Ok(dir)) => spawn(app, cx, work::folder_files(dir)),
        E::ImagePicked {
            files,
            result: Ok(picture),
        } => {
            app.session.tagger.add_picture(&files, &picture);
            app.views.tagger.tools.set_text("t:cover-url", "");
        }
        E::ImagePicked {
            result: Err(error), ..
        } => notice(
            app,
            true,
            aulos_core::fl!("tagger-ui-add-image-failed", error = error.to_string()),
        ),
        E::FilesLoaded { generation, files } => {
            app.session.tagger.finish_load(generation, files);
            run_ready_action(app, cx);
        }
        E::ThumbDecoded { hash, pixels } => {
            let image = pixels.and_then(|(w, h, rgba)| render_image(w, h, rgba));
            if let Some(image) = &image {
                app.views.tagger.thumb_images.push(Arc::clone(image));
            }
            app.views.tagger.thumbs.insert(hash, image);
        }
        E::VersionsFetched { request, result } => {
            app.session.tagger.finish_versions(request, result);
        }
        E::SearchFinished { request, result } => app.session.tagger.finish_search(request, result),
        E::ReleaseFetched { request, result } => {
            let use_cover = app.session.config.config.tagger_use_caa_cover;
            if let Some(request) = app.session.tagger.finish_release(
                request,
                result.map(|release| *release),
                use_cover,
            ) {
                spawn(app, cx, work::cover(request));
            }
            // A release that was applied is reviewed in the Match tab.
            if app
                .session
                .tagger
                .lookup()
                .is_some_and(|l| l.plan.is_some())
            {
                app.views.tagger.center = super::Center::Match;
            }
        }
        E::CoverFetched { request, result } => app.session.tagger.finish_cover(request, result),
        E::FileScanned {
            generation,
            file,
            result,
        } => match app
            .session
            .tagger
            .finish_scan_file(generation, file, result)
        {
            ScanStep::Pending => {}
            ScanStep::FetchRelease(request) => spawn(app, cx, work::release(request)),
            ScanStep::NoMatch => notice(app, false, aulos_core::fl!("tagger-ui-scan-unrecognised")),
        },
        E::FileSaved { file, result } => {
            if let Some(summary) = app.session.tagger.finish_save(file, result) {
                after_save(app, summary, cx);
            }
        }
        E::Submitted {
            generation,
            results,
        } => {
            let ok = results.iter().filter(|r| r.outcome.is_ok()).count();
            let failed = results.len() - ok;
            app.session.tagger.finish_submit(generation, results);
            if failed == 0 {
                notice(
                    app,
                    false,
                    aulos_core::fl!("tagger-ui-submitted", count = ok),
                );
            } else {
                notice(
                    app,
                    true,
                    aulos_core::fl!("tagger-ui-submit-partial", ok = ok, failed = failed),
                );
            }
        }
        E::SubmitAborted { generation, error } => {
            app.session.tagger.abort_submit(generation, &error);
            notice(app, true, error);
        }
        E::FilesRenamed(outcomes) => {
            let summary = app.session.tagger.finish_rename(&outcomes);
            if summary.failed == 0 {
                notice(
                    app,
                    false,
                    aulos_core::fl!("tagger-ui-renamed", count = summary.moved),
                );
            } else {
                notice(
                    app,
                    true,
                    aulos_core::fl!(
                        "tagger-ui-rename-partial",
                        moved = summary.moved,
                        failed = summary.failed,
                        error = summary.first_error.clone().unwrap_or_default()
                    ),
                );
            }
            if !summary.relocated.is_empty() {
                // The library follows the files to their new paths.
                let effect = app
                    .session
                    .follow_renames(work::relocate_library(summary.relocated));
                app.run(effect, cx);
            }
        }
        E::SeedOpened(Ok(())) => {}
        E::SeedOpened(Err(error)) => notice(
            app,
            true,
            aulos_core::fl!("tagger-ui-open-mb-failed", error = error.to_string()),
        ),
    }
}

fn report_open(app: &mut AulosApp, result: Result<(), String>) {
    if let Err(error) = result {
        notice(
            app,
            true,
            aulos_core::fl!("tagger-ui-open-page-failed", error = error.to_string()),
        );
    }
}

fn start_load(
    app: &mut AulosApp,
    paths: Vec<PathBuf>,
    select: bool,
    action: Option<TagAction>,
    cx: &mut Context<AulosApp>,
) {
    if let Some(request) = app.session.tagger.begin_load(paths, select, action) {
        spawn_all(app, cx, work::load(request));
    }
}

/// Runs the action that was waiting for the files to be read.
fn run_ready_action(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    match app.session.tagger.take_ready_action() {
        Some(TagAction::Edit) | None => {}
        Some(TagAction::LookUp) => start_lookup(app, cx),
        Some(TagAction::AcoustId) => start_scan(app, cx),
    }
}

fn start_lookup(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    match app.session.tagger.begin_lookup() {
        Some(request) => spawn(app, cx, work::search(request)),
        None => {
            if app.session.tagger.lookup().is_none() {
                notice(app, true, aulos_core::fl!("tagger-ui-no-files-lookup"));
            }
        }
    }
}

fn start_seed(app: &mut AulosApp, cluster: Option<ClusterKey>, cx: &mut Context<AulosApp>) {
    let files = app.session.tagger.seed_files(cluster.as_ref());
    if files.is_empty() {
        notice(app, true, aulos_core::fl!("tagger-ui-no-files-release"));
        return;
    }
    spawn(app, cx, work::open_seed(files));
}

fn start_scan(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(key) = app.session.config.config.acoustid_key().map(str::to_owned) else {
        notice(app, true, aulos_core::fl!("tagger-ui-key-missing-notice"));
        return;
    };
    let Some(start) = app.session.tagger.begin_scan() else {
        notice(app, true, aulos_core::fl!("tagger-ui-no-files-scan"));
        return;
    };
    spawn_all(app, cx, work::scan(start, key));
}

fn start_submit(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(start) = app.session.tagger.begin_submit() else {
        notice(app, true, aulos_core::fl!("tagger-ui-no-recording-ids"));
        return;
    };
    let Some(app_key) = app.session.config.config.acoustid_key().map(str::to_owned) else {
        let error = aulos_core::fl!("tagger-ui-key-missing-notice");
        app.session.tagger.abort_submit(start.generation, &error);
        notice(app, true, error);
        return;
    };
    spawn(app, cx, work::submit(start, app_key));
}

fn start_save(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.session.tagger.is_renaming() {
        return;
    }
    let jobs = app.session.tagger.begin_save();
    if jobs.is_empty() {
        notice(app, false, aulos_core::fl!("tagger-ui-no-changes"));
        return;
    }
    spawn_all(app, cx, jobs.into_iter().map(work::save));
}

/// Reports how many files a tool changed.
fn tool_done(app: &mut AulosApp, count: usize) {
    if count == 0 {
        notice(app, false, aulos_core::fl!("tagger-tool-nochange"));
    } else {
        notice(
            app,
            false,
            aulos_core::fl!("tagger-ui-tool-applied", count = count),
        );
    }
}

/// The last write of a save batch finished: report it and bring the library (and its covers) up
/// to date with the written files.
fn after_save(app: &mut AulosApp, summary: SaveSummary, cx: &mut Context<AulosApp>) {
    let saved = summary.written.len();
    let unwritten = summary.failed + summary.conflicts + summary.cancelled;
    if unwritten == 0 {
        let mut fields: Vec<&str> = summary
            .altered
            .iter()
            .flat_map(|(_, fields)| fields.iter().map(String::as_str))
            .collect();
        fields.sort_unstable();
        fields.dedup();
        if fields.is_empty() {
            notice(
                app,
                false,
                aulos_core::fl!("tagger-ui-saved", count = saved),
            );
        } else {
            notice(
                app,
                true,
                aulos_core::fl!("tagger-ui-save-altered", fields = fields.join(", ")),
            );
        }
    } else if summary.cancelled > 0 {
        notice(
            app,
            true,
            aulos_core::fl!(
                "tagger-ui-save-stopped",
                saved = saved,
                remaining = unwritten
            ),
        );
    } else if summary.failed == 0 {
        notice(
            app,
            true,
            aulos_core::fl!(
                "tagger-ui-save-conflicts",
                saved = saved,
                conflicts = summary.conflicts
            ),
        );
    } else {
        notice(
            app,
            true,
            aulos_core::fl!("tagger-ui-save-partial", saved = saved, failed = unwritten),
        );
    }
    // Covers of the albums the files left or joined are stale now.
    for key in &summary.album_keys {
        app.session.cover_bytes.remove(key);
    }
    if summary.written.is_empty() {
        return;
    }
    let SaveSummary {
        written,
        album_keys,
        ..
    } = summary;
    let effect = app
        .session
        .rescan_local(work::refresh_library(written, album_keys));
    app.run(effect, cx);
}

// ---------------------------------------------------------------- pickers

fn pick_files(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter_name = aulos_core::fl!("tagger-ui-filter-audio");
    let filter = Filter::new(&filter_name, aulos_core::tagger::audio_extensions());
    app.pick_files(
        aulos_core::fl!("tagger-ui-pick-files"),
        Some(filter),
        cx,
        |app, paths, cx| handle_event(app, TaggerEvent::FilesPicked(Ok(paths)), cx),
    );
}

fn pick_folder(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.pick_folder(
        aulos_core::fl!("tagger-ui-pick-folder"),
        cx,
        |app, dir, cx| handle_event(app, TaggerEvent::FolderPicked(Ok(dir)), cx),
    );
}

fn pick_image(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let kind = app.session.tagger.new_picture_kind();
    let files = app.session.tagger.selection_ids();
    let filter_name = aulos_core::fl!("tagger-ui-filter-images");
    let filter = Filter::new(&filter_name, ["png", "jpg", "jpeg", "webp", "bmp"]);
    app.pick_file(
        aulos_core::fl!("tagger-ui-pick-image"),
        Some(filter),
        cx,
        move |app, path, cx| spawn(app, cx, work::read_image(path, kind, files)),
    );
}
