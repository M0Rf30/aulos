//! The settings page: a section list (with search) on the left, the sections themselves in a
//! scroll area on the right. Every control reads and writes the real config through the session.
//! Compact widths show the section list or one section under a back row.

mod controls;
mod library;
mod misc;
#[cfg(not(target_arch = "wasm32"))]
mod packs;
mod playback;
mod scrobbling;
mod sources;
mod tagger;

use aulos_core::online::scrobble::import::ImportOutcome;
use aulos_core::online::scrobble::loved::{LovedSyncPlan, plan_sync};
use aulos_core::online::scrobble::{ScrobbleMessage, Service};
use aulos_core::settings_search::{SearchQuery, keywords};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    AnyElement, AppContext as _, ColorExt as _, Context, FontWeight, InteractiveElement,
    IntoElement, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, Subscription,
    Task, Window, div,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::PageKey;
use crate::app::AulosApp;
use crate::route::Route;
use crate::theme::{FiguresExt, dp};
use crate::widgets::{
    AxisEvent, AxisSlider, ControlExt, EmptyState, Icon, InputField, SecretField, TextField, icon,
};
use aulos_core::tagger::MetadataSettings;
use controls::Env;

/// Widest the settings column grows.
const CONTENT_MAX_W: f32 = 700.0;
/// Gap between the section list and the settings column.
const COLUMN_GAP: f32 = 28.0;
/// Gap between sections.
const SECTION_GAP: f32 = 26.0;

// ------------------------------------------------------------------ sections

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sec {
    Library,
    Sources,
    Playback,
    Equalizer,
    Scrobbling,
    Online,
    Tagger,
    Appearance,
    #[cfg(not(target_arch = "wasm32"))]
    Visualizer,
    Startup,
    Desktop,
    Experimental,
    About,
}

const SECTIONS: &[Sec] = &[
    Sec::Library,
    Sec::Sources,
    Sec::Playback,
    Sec::Equalizer,
    Sec::Scrobbling,
    Sec::Online,
    Sec::Tagger,
    Sec::Appearance,
    #[cfg(not(target_arch = "wasm32"))]
    Sec::Visualizer,
    Sec::Startup,
    Sec::Desktop,
    Sec::Experimental,
    Sec::About,
];

/// Splits a localized `a | b | c` list of search terms.
fn terms(list: &str) -> Vec<String> {
    list.split('|')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Sec {
    /// Sections about files on disk or the desktop are left out in a browser.
    fn shown(self) -> bool {
        match self {
            Sec::Tagger | Sec::Experimental => crate::host::FILE_TOOLS,
            Sec::Desktop => cfg!(not(target_arch = "wasm32")),
            _ => true,
        }
    }

    fn label(self) -> String {
        match self {
            Sec::Library => aulos_core::fl!("settings-library"),
            Sec::Sources => aulos_core::fl!("settings-sec-sources"),
            Sec::Playback => aulos_core::fl!("settings-playback"),
            Sec::Equalizer => aulos_core::fl!("equalizer"),
            Sec::Scrobbling => aulos_core::fl!("scrobbling"),
            Sec::Online => aulos_core::fl!("settings-sec-online"),
            Sec::Tagger => aulos_core::fl!("settings-tagger"),
            Sec::Appearance => aulos_core::fl!("settings-appearance"),
            #[cfg(not(target_arch = "wasm32"))]
            Sec::Visualizer => aulos_core::fl!("settings-sec-packs"),
            Sec::Startup => aulos_core::fl!("settings-sec-startup"),
            Sec::Desktop => aulos_core::fl!("settings-sec-desktop"),
            Sec::Experimental => aulos_core::fl!("settings-experimental"),
            Sec::About => aulos_core::fl!("settings-about"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Sec::Library => Icon::FolderSimple,
            Sec::Sources => Icon::HardDrives,
            Sec::Playback => Icon::PlayCircle,
            Sec::Equalizer => Icon::SlidersHorizontal,
            Sec::Scrobbling => Icon::Broadcast,
            Sec::Online => Icon::Globe,
            Sec::Tagger => Icon::Key,
            Sec::Appearance => Icon::PaintBrush,
            #[cfg(not(target_arch = "wasm32"))]
            Sec::Visualizer => Icon::Waveform,
            Sec::Startup => Icon::House,
            Sec::Desktop => Icon::Moon,
            Sec::Experimental => Icon::Flask,
            Sec::About => Icon::Info,
        }
    }

    /// Everything the search box matches this section against.
    fn keywords(self) -> Vec<String> {
        match self {
            Sec::Library => [
                keywords::library(),
                keywords::artist_tags(),
                keywords::compilations(),
                keywords::playlists(),
                terms(&aulos_core::fl!("settings-kw-library")),
            ]
            .concat(),
            Sec::Sources => [
                keywords::sources(),
                terms(&aulos_core::fl!("settings-kw-sources")),
            ]
            .concat(),
            Sec::Playback => [
                keywords::playback(),
                keywords::playback_extras(),
                terms(&aulos_core::fl!("settings-kw-playback")),
            ]
            .concat(),
            Sec::Equalizer => terms(&aulos_core::fl!("settings-kw-equalizer")),
            Sec::Scrobbling => terms(&aulos_core::fl!("settings-kw-scrobbling")),
            Sec::Online => [
                keywords::artist_info(),
                terms(&aulos_core::fl!("settings-kw-online")),
            ]
            .concat(),
            Sec::Tagger => [
                keywords::tagger(),
                terms(&aulos_core::fl!("settings-kw-tagger")),
            ]
            .concat(),
            Sec::Appearance => [
                keywords::appearance(),
                terms(&aulos_core::fl!("settings-kw-appearance")),
            ]
            .concat(),
            #[cfg(not(target_arch = "wasm32"))]
            Sec::Visualizer => terms(&aulos_core::fl!("settings-kw-packs")),
            Sec::Startup => [
                keywords::startup(),
                terms(&aulos_core::fl!("settings-kw-startup")),
            ]
            .concat(),
            Sec::Desktop => [
                keywords::desktop(),
                terms(&aulos_core::fl!("settings-kw-desktop")),
            ]
            .concat(),
            Sec::Experimental => keywords::experimental(),
            Sec::About => [
                keywords::about(),
                terms(&aulos_core::fl!("settings-kw-about")),
            ]
            .concat(),
        }
    }
}

// --------------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mpd = 0,
    Subsonic = 1,
}

/// A server card whose editor is open (or whose connection test is running).
#[derive(Clone, Copy, PartialEq, Eq)]
struct CardRef {
    kind: Kind,
    index: usize,
}

/// Last headphone search: query, number of profiles, and the indices of the first matches (`None`
/// while the query is too short).
type EqResults = (String, usize, Option<Vec<usize>>);

/// Picks one of the release preference lists of the tag editor's settings.
type ListOf = fn(&mut MetadataSettings) -> &mut Vec<String>;

/// The text fields and sliders of the page (handles only; cloning is cheap).
#[derive(Clone)]
pub struct Fields {
    search: InputField,
    path: InputField,
    delimiters: InputField,
    eq_name: InputField,
    eq_search: InputField,
    acoustid_app: InputField,
    pref_countries: InputField,
    pref_formats: InputField,
    pref_types: InputField,
    discouraged_types: InputField,
    display_name: InputField,
    lastfm_key: InputField,
    lb_url: InputField,
    ed_name: InputField,
    ed_a: InputField,
    ed_b: InputField,
    acoustid_user: SecretField,
    discogs_token: SecretField,
    lb_token: SecretField,
    lastfm_secret: SecretField,
    ed_password: SecretField,
    crossfade: gpui::Entity<AxisSlider>,
    fade: gpui::Entity<AxisSlider>,
    preamp: gpui::Entity<AxisSlider>,
    bands: Vec<gpui::Entity<AxisSlider>>,
}

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    fields: Option<Fields>,
    _subs: Vec<Subscription>,
    scrobble_tx: Option<UnboundedSender<ScrobbleMessage>>,
    _scrobble_task: Option<Task<()>>,
    query: String,
    parsed: SearchQuery,
    parsed_for: Option<String>,
    keywords: Vec<Vec<String>>,
    /// Per section: how many of its strings match the query (0: hidden while searching).
    hits: Vec<usize>,
    current: usize,
    /// Compact layout: the sections list is showing (`false`) or one section.
    pub(crate) open: bool,
    scroll_to: Option<usize>,
    scroll: ScrollHandle,
    /// The section index of each scroll child of the last frame.
    shown: Vec<usize>,
    folders: library::FolderCache,
    picking_folder: bool,
    edit: Option<CardRef>,
    edit_error: Option<String>,
    testing: Vec<CardRef>,
    eq_results: Option<EqResults>,
    /// Commits the delimiters field when it loses focus.
    delimiters_blur: Option<Subscription>,
}

impl State {
    fn ensure_search(&mut self) {
        if self.keywords.is_empty() {
            self.keywords = SECTIONS.iter().map(|s| s.keywords()).collect();
        }
        if self.parsed_for.as_deref() == Some(self.query.as_str())
            && self.hits.len() == SECTIONS.len()
        {
            return;
        }
        self.parsed = SearchQuery::new(&self.query);
        self.hits = self
            .keywords
            .iter()
            .zip(SECTIONS)
            .map(|(kw, sec)| {
                if !sec.shown() {
                    0
                } else if self.parsed.is_empty() {
                    1
                } else if self.parsed.matches(kw) {
                    kw.iter()
                        .filter(|k| self.parsed.matches(&[k.as_str()]))
                        .count()
                        .max(1)
                } else {
                    0
                }
            })
            .collect();
        self.parsed_for = Some(self.query.clone());
    }
}

/// Width of the section list in dp.
fn nav_width(app: &AulosApp) -> f32 {
    if app.narrow() { 190.0 } else { 220.0 }
}

/// Creates the fields and wires the sliders and the fields that persist while typing.
fn ensure_fields(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.settings.fields.is_some() {
        return;
    }
    let pal = app.pal;
    let slider = |id: &str, label: String, cx: &mut Context<AulosApp>| {
        let id = id.to_owned();
        cx.new(move |_| AxisSlider::horizontal(id, pal.text_1, pal.text, pal.track).label(label))
    };
    let f = Fields {
        search: InputField::new(cx),
        path: InputField::new(cx),
        delimiters: InputField::new(cx),
        eq_name: InputField::new(cx),
        eq_search: InputField::new(cx),
        acoustid_app: InputField::new(cx),
        pref_countries: InputField::new(cx),
        pref_formats: InputField::new(cx),
        pref_types: InputField::new(cx),
        discouraged_types: InputField::new(cx),
        display_name: InputField::new(cx),
        lastfm_key: InputField::new(cx),
        lb_url: InputField::new(cx),
        ed_name: InputField::new(cx),
        ed_a: InputField::new(cx),
        ed_b: InputField::new(cx),
        acoustid_user: SecretField::new(cx),
        discogs_token: SecretField::new(cx),
        lb_token: SecretField::new(cx),
        lastfm_secret: SecretField::new(cx),
        ed_password: SecretField::new(cx),
        crossfade: slider("crossfade", aulos_core::fl!("settings-crossfade-title"), cx),
        fade: slider("fade", aulos_core::fl!("settings-fade-title"), cx),
        preamp: slider("preamp", aulos_core::fl!("equalizer-section-preamp"), cx),
        bands: (0..10usize)
            .map(|i| {
                cx.new(move |_| {
                    AxisSlider::band(
                        ("eq-band", i),
                        pal.text_1,
                        pal.text,
                        pal.track,
                        pal.stroke_strong,
                    )
                    .label(format!("{} Hz", playback::EQ_FREQS[i]))
                })
            })
            .collect(),
    };
    let cfg = &app.session.config.config;
    f.acoustid_app.set_text(&cfg.acoustid_api_key, cx);
    let metadata = &cfg.tagger.metadata;
    f.pref_countries
        .set_text(&metadata.preferred_countries.join(", "), cx);
    f.pref_formats
        .set_text(&metadata.preferred_formats.join(", "), cx);
    f.pref_types
        .set_text(&metadata.preferred_types.join(", "), cx);
    f.discouraged_types
        .set_text(&metadata.discouraged_types.join(", "), cx);
    f.display_name.set_text(&cfg.user_name, cx);
    let sc = &app.session.playback.scrobble;
    f.lastfm_key.set_text(&sc.lastfm_key_input, cx);
    f.lb_url.set_text(&sc.lb_url_input, cx);
    f.lastfm_secret.set_text(&sc.lastfm_secret_input, cx);
    f.lb_token.set_text(&sc.lb_token_input, cx);

    let mut subs = Vec::new();
    subs.push(cx.subscribe(&f.crossfade, |app, _, ev: &AxisEvent, cx| {
        let frac = match ev {
            AxisEvent::Moved(f) => *f,
            AxisEvent::Reset => 0.0,
        };
        let effect = app.session.set_crossfade(playback::crossfade_of(frac));
        app.run(effect, cx);
        app.session.config.save();
        cx.notify();
    }));
    subs.push(cx.subscribe(&f.fade, |app, _, ev: &AxisEvent, cx| {
        let frac = match ev {
            AxisEvent::Moved(f) => *f,
            AxisEvent::Reset => 0.0,
        };
        app.session.set_fade_duration(playback::fade_of(frac));
        app.session.config.save();
        cx.notify();
    }));
    subs.push(cx.subscribe(&f.preamp, |app, _, ev: &AxisEvent, cx| {
        let db = match ev {
            AxisEvent::Moved(f) => playback::preamp_of(*f),
            AxisEvent::Reset => 0.0,
        };
        app.session.eq_set_preamp(db);
        app.session.config.save();
        cx.notify();
    }));
    for (i, band) in f.bands.iter().enumerate() {
        subs.push(cx.subscribe(band, move |app, _, ev: &AxisEvent, cx| {
            let db = match ev {
                AxisEvent::Moved(f) => playback::band_of(*f),
                AxisEvent::Reset => 0.0,
            };
            app.session.eq_set_band(i, db);
            app.session.config.save();
            cx.notify();
        }));
    }
    let acoustid = f.acoustid_app.clone();
    subs.push(cx.subscribe(
        &f.acoustid_app.state(),
        move |app, _, _: &TextChanged, cx| {
            let text = acoustid.text(cx);
            if app.session.config.config.acoustid_api_key != text {
                app.session.config.config.acoustid_api_key = text;
                app.session.config.save();
            }
        },
    ));
    let lists: [(&InputField, ListOf); 4] = [
        (&f.pref_countries, |m| &mut m.preferred_countries),
        (&f.pref_formats, |m| &mut m.preferred_formats),
        (&f.pref_types, |m| &mut m.preferred_types),
        (&f.discouraged_types, |m| &mut m.discouraged_types),
    ];
    for (field, list) in lists {
        let input = field.clone();
        subs.push(
            cx.subscribe(&field.state(), move |app, _, _: &TextChanged, cx| {
                let items = tagger::split_list(&input.text(cx));
                let metadata = &mut app.session.config.config.tagger.metadata;
                if *list(metadata) != items {
                    *list(metadata) = items;
                    app.session.config.save();
                }
            }),
        );
    }
    let name = f.display_name.clone();
    subs.push(cx.subscribe(
        &f.display_name.state(),
        move |app, _, _: &TextChanged, cx| {
            let text = name.text(cx);
            if app.session.config.config.user_name != text {
                app.session.set_user_name(&text);
            }
        },
    ));
    let typed = [&f.search, &f.eq_search, &f.eq_name].map(InputField::state);
    let secrets = [&f.acoustid_user, &f.discogs_token].map(SecretField::state);
    for state in typed.into_iter().chain(secrets) {
        subs.push(cx.subscribe(&state, |_, _, _: &TextChanged, cx| cx.notify()));
    }
    let st = &mut app.views.settings;
    st.fields = Some(f);
    st._subs = subs;
}

/// Called when the route is entered: start loading what the page needs.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    ensure_fields(app, cx);
    #[cfg(not(target_arch = "wasm32"))]
    app.packs.refresh();
    let delimiters = app.session.config.config.artist_tag_delimiters.join(" | ");
    sources::discard_editor(app, cx);
    let st = &mut app.views.settings;
    st.open = false;
    if let Some(f) = st.fields.clone() {
        f.delimiters.set_text(&delimiters, cx);
    }
    let genres = app.session.load_genres();
    app.run(genres, cx);
    let missing = app.session.refresh_missing_files();
    app.run(missing, cx);
}

/// Opens the `n`-th section.
pub fn open_section(app: &mut AulosApp, n: usize, cx: &mut Context<AulosApp>) {
    app.navigate(Route::Settings, cx);
    let st = &mut app.views.settings;
    st.current = n.min(SECTIONS.len() - 1);
    st.scroll_to = Some(st.current);
    st.open = true;
    cx.notify();
}

/// Opens the Visualizer section (preset packs).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_packs(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let at = SECTIONS.iter().position(|s| *s == Sec::Visualizer);
    open_section(app, at.unwrap_or(0), cx);
}

/// Opens the editor of the `index`-th Subsonic server card.
pub fn open_subsonic_editor(app: &mut AulosApp, index: usize, cx: &mut Context<AulosApp>) {
    open_section(app, 1, cx);
    sources::open_editor(
        app,
        CardRef {
            kind: Kind::Subsonic,
            index,
        },
        cx,
    );
}

/// Up / Down / Enter while no text field has focus.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

/// Whether the files of a music folder can be read right now. Only the browser ever lacks
/// access (see `aulos_core::web_fs`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Granted,
    /// Saved from an earlier visit; the browser asks again on a click.
    NeedsPermission,
    /// Picked in a browser that cannot save folders: pick it again.
    NeedsRepick,
}

pub fn access_of(dir: &std::path::Path) -> Access {
    #[cfg(target_arch = "wasm32")]
    match aulos_core::web_fs::status(dir) {
        aulos_core::web_fs::RootStatus::Ready => Access::Granted,
        aulos_core::web_fs::RootStatus::NeedsPermission => Access::NeedsPermission,
        aulos_core::web_fs::RootStatus::NeedsRepick => Access::NeedsRepick,
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = dir;
        Access::Granted
    }
}

/// The music folders still waiting for the browser's permission.
fn pending_permission(app: &AulosApp) -> Vec<std::path::PathBuf> {
    app.session
        .config
        .config
        .music_dirs
        .iter()
        .filter(|d| access_of(d) == Access::NeedsPermission)
        .cloned()
        .collect()
}

/// Asks the browser for access to `paths` (one click, so one gesture, grants all of them), then
/// rescans so what was granted shows up.
pub fn allow_folders(paths: Vec<std::path::PathBuf>, cx: &mut Context<AulosApp>) {
    cx.spawn(async move |this, cx| {
        let mut result = Ok(());
        for path in paths {
            if let Err(reason) = crate::dialogs::allow_music_folder(path).await {
                result = Err(reason);
            }
        }
        this.update(cx, |app, cx| {
            if let Err(reason) = result {
                app.toast_error(reason, cx);
            }
            library::rescan(app, cx);
        })
        .ok();
    })
    .detach();
}

/// Asks the browser for access to every music folder still waiting for it. A desktop build
/// reads every folder, so there is nothing to ask for.
pub fn allow_pending_folders(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let pending = pending_permission(app);
    if !pending.is_empty() {
        allow_folders(pending, cx);
    }
}

/// At startup: tells the user what a music folder needs before its files can be played again
/// (the browser forgets permissions between visits).
pub fn notify_folders_needing_access(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if !pending_permission(app).is_empty() {
        app.toast_rich(
            Icon::FolderSimple,
            "",
            aulos_core::fl!("settings-folders-need-access-subject"),
            format!(
                " {}",
                aulos_core::fl!("settings-folders-need-access-suffix")
            ),
            Some(crate::toast::ToastAction::AllowMusicFolders),
            cx,
        );
    } else if app
        .session
        .config
        .config
        .music_dirs
        .iter()
        .any(|d| access_of(d) == Access::NeedsRepick)
    {
        app.toast(aulos_core::fl!("settings-folders-repick-notice"), cx);
    }
}

// ----------------------------------------------------------------- scrobbling

/// The sender feeding off-thread scrobble results back into [`scrobble_update`].
fn scrobble_sender(
    app: &mut AulosApp,
    cx: &mut Context<AulosApp>,
) -> UnboundedSender<ScrobbleMessage> {
    if let Some(tx) = &app.views.settings.scrobble_tx {
        return tx.clone();
    }
    let (tx, mut rx) = unbounded::<ScrobbleMessage>();
    let task = cx.spawn(async move |this, cx| {
        while let Some(msg) = rx.next().await {
            if this
                .update(cx, |app, cx| scrobble_update(app, msg, cx))
                .is_err()
            {
                break;
            }
        }
    });
    let st = &mut app.views.settings;
    st.scrobble_tx = Some(tx.clone());
    st._scrobble_task = Some(task);
    tx
}

fn scrobble_update(app: &mut AulosApp, msg: ScrobbleMessage, cx: &mut Context<AulosApp>) {
    if let ScrobbleMessage::LovedFetched(Ok(loved)) = &msg {
        apply_loved(app, loved, cx);
        cx.notify();
        return;
    }
    let import_done = match &msg {
        ScrobbleMessage::ImportDone(service, res) => Some((*service, res.clone())),
        _ => None,
    };
    let affects_suggestions = matches!(
        msg,
        ScrobbleMessage::SetOnlineSuggestions(_)
            | ScrobbleMessage::LbValidated(_)
            | ScrobbleMessage::AuthCompleted(..)
            | ScrobbleMessage::Disconnect(_)
            | ScrobbleMessage::SaveLastFmKeys
    );
    let (effect, changed) = app
        .session
        .playback
        .scrobble
        .update(msg, &mut app.session.config.config);
    if changed {
        app.session.config.save();
    }
    let tx = scrobble_sender(app, cx);
    let _ = effect.spawn(&app.spawner, move |m| {
        let _ = tx.unbounded_send(m);
    });
    if changed && affects_suggestions {
        let similar = app.session.load_similar();
        app.run(similar, cx);
    }
    if let Some((service, res)) = import_done {
        finish_import(app, service, res, cx);
    }
    cx.notify();
}

fn finish_import(
    app: &mut AulosApp,
    service: Service,
    res: Result<ImportOutcome, String>,
    cx: &mut Context<AulosApp>,
) {
    let name = service.display_name();
    match res {
        Err(message) => app.toast_error(
            aulos_core::fl!("settings-import-failed", service = name, reason = message),
            cx,
        ),
        Ok(out) => {
            if let Some(message) = &out.error {
                app.toast_error(
                    aulos_core::fl!(
                        "settings-import-failed",
                        service = name,
                        reason = message.as_str()
                    ),
                    cx,
                );
            } else if out.cancelled {
                app.toast(
                    aulos_core::fl!("settings-import-cancelled", service = name),
                    cx,
                );
            } else {
                app.toast(
                    aulos_core::fl!(
                        "settings-import-done",
                        count = out.progress.imported,
                        service = name
                    ),
                    cx,
                );
            }
            if out.progress.imported > 0 {
                let home = app.session.load_home(true);
                app.run(home, cx);
            }
        }
    }
}

/// Two-way sync with Last.fm's loved tracks.
fn apply_loved(app: &mut AulosApp, loved: &[(String, String)], cx: &mut Context<AulosApp>) {
    let LovedSyncPlan {
        to_favorite,
        to_love,
    } = plan_sync(&app.session.library.tracks, loved);
    let (added, pushed) = (to_favorite.len(), to_love.len());
    for (artist, title) in to_love {
        app.session.playback.scrobble.love_bulk(artist, title);
    }
    for track in to_favorite {
        // These toggles come from Last.fm itself; don't echo them back.
        app.session
            .playback
            .scrobble
            .suppress_next_love(track.key());
        app.toggle_favorite(&track, cx);
    }
    app.session.playback.scrobble.finish_sync(aulos_core::fl!(
        "settings-loved-synced",
        added = added,
        pushed = pushed
    ));
}

// --------------------------------------------------------------------- render

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    ensure_fields(app, cx);
    app.views.settings.ensure_search();
    let pal = app.pal;
    let pad = app.page_pad();
    let f = app.views.settings.fields.clone().expect("fields exist");
    if app.views.settings.delimiters_blur.is_none() {
        let handle = f.delimiters.focus_handle(cx);
        app.views.settings.delimiters_blur = Some(cx.on_blur(&handle, window, |app, _, cx| {
            library::commit_delimiters(app, cx);
        }));
    }
    let query = f.search.text(cx);
    if app.views.settings.query != query {
        app.views.settings.query = query;
        app.views.settings.ensure_search();
    }
    // The scroll area's colours follow the theme.
    for s in [&f.crossfade, &f.fade, &f.preamp] {
        s.update(cx, |s, cx| {
            s.set_colors(pal.text_1, pal.text, pal.track, pal.track, cx)
        });
    }
    let compact = app.compact();
    let root = div()
        .id("settings-page")
        .size_full()
        .flex()
        .flex_col()
        .pl(dp(pad))
        .pt(dp(4.0));

    if compact {
        if !app.views.settings.open {
            return root.pr(dp(pad)).child(nav(app, &f, cx)).into_any_element();
        }
        // The toolbar's back chevron closes the section: the page's only back.
        let content = content(app, &f, cx);
        return root.child(content).into_any_element();
    }
    let nav_w = nav_width(app);
    root.flex_row()
        .child(
            div()
                .w(dp(nav_w))
                .flex_none()
                .h_full()
                .flex()
                .flex_col()
                .child(nav(app, &f, cx)),
        )
        .child(div().w(dp(COLUMN_GAP)).flex_none())
        .child(content(app, &f, cx))
        .into_any_element()
}

/// The heading a phone's grouped settings list starts a group with.
fn group_heading(sec: Sec) -> Option<String> {
    Some(match sec {
        Sec::Library => aulos_core::fl!("sidebar-library"),
        Sec::Playback => aulos_core::fl!("settings-playback"),
        Sec::Online => aulos_core::fl!("settings-sec-online"),
        Sec::Appearance => aulos_core::fl!("settings-appearance"),
        // The "About" group starts where Experimental is, or would be.
        Sec::Experimental if crate::host::FILE_TOOLS => aulos_core::fl!("settings-about"),
        Sec::About if !crate::host::FILE_TOOLS => aulos_core::fl!("settings-about"),
        _ => return None,
    })
}

fn nav(app: &mut AulosApp, f: &Fields, cx: &mut Context<AulosApp>) -> impl IntoElement {
    let pal = app.pal;
    let compact = app.compact();
    let row_h = if compact { 56.0 } else { 30.0 };
    let st = &app.views.settings;
    let searching = !st.parsed.is_empty();
    let mut list = div()
        .id("settings-nav")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(dp(2.0));
    for (i, sec) in SECTIONS.iter().enumerate() {
        if !sec.shown() {
            continue;
        }
        let hit = st.hits.get(i).copied().unwrap_or(0);
        let miss = searching && hit == 0;
        // A phone's list has nothing pre-selected: the page opens on tap.
        let on = !compact && i == st.current && !searching;
        let fade = if miss { 0.38 } else { 1.0 };
        let fg = (if on { pal.text } else { pal.text_2 }).opacity(fade);
        if compact && let Some(heading) = group_heading(*sec) {
            list = list.child(
                div()
                    .flex_none()
                    .px(dp(10.0))
                    .pt(dp(if i == 0 { 4.0 } else { 18.0 }))
                    .pb(dp(4.0))
                    .text_size(dp(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_2)
                    .child(heading),
            );
        }
        let mut item = div()
            .id(("settings-nav-item", i))
            .control(&pal, gpui::Role::Link)
            .aria_label(sec.label())
            .aria_selected(on)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(dp(if compact { 14.0 } else { 10.0 }))
            .h(dp(row_h))
            .px(dp(10.0))
            .rounded(dp(6.0))
            .text_size(dp(if compact { 16.0 } else { 13.0 }))
            .text_color(fg)
            .child(icon(
                sec.icon(),
                if compact { 20.0 } else { 15.0 },
                false,
                fg,
            ))
            .child(div().flex_1().min_w_0().truncate().child(sec.label()));
        if compact {
            item = item.child(icon(
                Icon::CaretRight,
                14.0,
                false,
                pal.text_3.opacity(fade),
            ));
        }
        if on {
            item = item.bg(pal.surface_sel);
        }
        if searching && !miss {
            item = item.child(
                div()
                    .flex_none()
                    .figures(compact)
                    .text_size(dp(10.5))
                    .text_color(pal.text_3)
                    .child(hit.to_string()),
            );
        }
        if !miss {
            item = item
                .cursor_pointer()
                .hover(move |s| if on { s } else { s.bg(pal.text.opacity(0.05)) })
                .on_click(cx.listener(move |app, _, _, cx| {
                    let st = &mut app.views.settings;
                    st.scroll_to = Some(i);
                    st.current = i;
                    st.open = true;
                    cx.notify();
                }));
        }
        list = list.child(item);
    }
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(dp(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .mb(dp(10.0))
                .child(aulos_core::fl!("settings")),
        )
        .child(
            div().mb(dp(8.0)).child(
                TextField::new(&f.search)
                    .placeholder(aulos_core::fl!("settings-search-placeholder"))
                    .leading(Icon::MagnifyingGlass),
            ),
        )
        .child(list)
}

fn content(app: &mut AulosApp, f: &Fields, cx: &mut Context<AulosApp>) -> AnyElement {
    let env = Env::new(app, f.clone(), cx);
    let st = &app.views.settings;
    let visible: Vec<usize> = (0..SECTIONS.len())
        .filter(|i| st.hits.get(*i).copied().unwrap_or(0) > 0)
        .collect();
    let searching = !st.parsed.is_empty();
    let scroll = st.scroll.clone();
    if let Some(target) = st.scroll_to
        && let Some(at) = visible.iter().position(|i| *i == target)
    {
        scroll.scroll_to_top_of_item(at);
        app.views.settings.scroll_to = None;
    } else if !searching && !app.views.settings.shown.is_empty() {
        let top = scroll.top_item();
        if let Some(i) = app.views.settings.shown.get(top) {
            app.views.settings.current = *i;
        }
    }

    let mut col = div()
        .id("settings-scroll")
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .flex()
        .flex_col();
    if visible.is_empty() {
        col = col.child(EmptyState::new(
            Icon::MagnifyingGlass,
            aulos_core::fl!("settings-no-match-title"),
            aulos_core::fl!("settings-no-match-hint"),
        ));
    }
    for i in &visible {
        let body = match SECTIONS[*i] {
            Sec::Library => library::view(app, &env, cx),
            Sec::Sources => sources::view(app, &env, cx),
            Sec::Playback => playback::view(app, &env, cx),
            Sec::Equalizer => playback::equalizer(app, &env, cx),
            Sec::Scrobbling => scrobbling::view(app, &env, cx),
            Sec::Online => misc::online(app, &env, cx),
            Sec::Tagger => tagger::tagger(app, &env, cx),
            Sec::Appearance => misc::appearance(app, &env, cx),
            #[cfg(not(target_arch = "wasm32"))]
            Sec::Visualizer => packs::view(app, &env, cx),
            Sec::Startup => misc::startup(app, &env, cx),
            Sec::Desktop => misc::desktop(app, &env, cx),
            Sec::Experimental => misc::experimental(app, &env, cx),
            Sec::About => misc::about(app, &env, cx),
        };
        col = col.child(
            div()
                .w(dp(env.width))
                .flex_none()
                .pb(dp(SECTION_GAP))
                .child(body),
        );
    }
    app.views.settings.shown = visible;
    col.child(div().h(dp(32.0)).flex_none()).into_any_element()
}
