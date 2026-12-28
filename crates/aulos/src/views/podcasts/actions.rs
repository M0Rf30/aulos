//! Podcast actions: selecting, downloading, subscribing and playing.

use super::*;

// -- actions ----------------------------------------------------------------------------------

pub(super) fn reset_show_ui(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.podcasts.filter = 0;
    app.views.podcasts.desc_open = false;
    app.views.podcasts.pending_unsub = None;
    fields(app).episodes.clear(cx);
}

pub(super) fn select(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    app.views.podcasts.tab = TAB_SUBSCRIPTIONS;
    reset_show_ui(app, cx);
    app.views.podcasts.selected_at = Some(Instant::now());
    // The list's offset belongs to the show opened before.
    let episodes = &app.views.podcasts.episodes_scroll;
    episodes.scroll_to_item(0, ScrollStrategy::Top);
    let effect = app.session.podcasts.select(id);
    app.run(effect, cx);
}

/// Whether a show's episode list is open (phone: the toolbar's back chevron closes it).
pub fn detail_open(app: &AulosApp) -> bool {
    app.views.podcasts.tab == TAB_SUBSCRIPTIONS && selected_show(&app.session.podcasts).is_some()
}

pub fn close_detail(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    back(app, cx);
}

pub(super) fn back(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.session.podcasts.close_show();
    app.views.podcasts.browsing_list = true;
    reset_show_ui(app, cx);
    cx.notify();
}

pub(super) fn start_download(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let effect = app.session.podcasts.download(id);
    app.run(effect, cx);
}

pub(super) fn delete_download(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let effect = app.session.podcasts.delete_download(id);
    app.run(effect, cx);
}

pub(super) fn submit_search(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let query = fields(app).search.text(cx).trim().to_owned();
    if query.is_empty() {
        return;
    }
    if crate::views::home::url_has_scheme(&query, "http")
        || crate::views::home::url_has_scheme(&query, "https")
    {
        subscribe(app, query, cx);
        return;
    }
    app.views.podcasts.searched = true;
    let results = &app.views.podcasts.results_scroll;
    results.scroll_to_item(0, ScrollStrategy::Top);
    let effect = app.session.podcasts.search(query);
    app.run(effect, cx);
}

pub(super) fn submit_add(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let url = fields(app).add_url.text(cx).trim().to_owned();
    subscribe(app, url, cx);
}

pub(super) fn subscribe(app: &mut AulosApp, url: String, cx: &mut Context<AulosApp>) {
    match app.session.podcasts.subscribe(url) {
        Ok(effect) => {
            app.run(effect, cx);
            app.toast(aulos_core::fl!("podcasts-subscribing-toast"), cx);
            let st = &mut app.views.podcasts;
            st.add_open = false;
            st.add_error = None;
            fields(app).add_url.clear(cx);
        }
        Err(UrlError::Empty) => {
            app.views.podcasts.add_error = Some(aulos_core::fl!("podcast-add-url-required"));
        }
        Err(UrlError::NotHttp) => {
            app.views.podcasts.add_error = Some(aulos_core::fl!("podcast-add-url-invalid"));
        }
    }
    cx.notify();
}

/// Plays an episode of the open show (toggling it when already current), resuming from its
/// saved position.
pub(super) fn play_episode(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let decision = app
        .session
        .podcasts
        .episode_playback(id, app.session.playback.current_track.as_ref());
    match decision {
        None => {}
        Some(EpisodePlayback::Toggle) => app.toggle_play(cx),
        Some(EpisodePlayback::Play {
            episode_id,
            track,
            resume,
        }) => {
            let play = app.session.play_tracks(vec![*track], 0);
            app.run(play, cx);
            app.session.podcasts.start_episode(episode_id, resume);
            if let Some(at) = resume {
                let seek = app.session.seek_to(at);
                app.run(seek, cx);
            }
        }
    }
}
