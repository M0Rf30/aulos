//! The root view: the aulos-core session, its event plumbing and the window's layers.
//!
//! Every action goes to the session, which answers with a [`SessionUpdate`]; [`AulosApp::run`] spawns its effect, and the effect's
//! events come back through a channel into `Session::apply_session_event`.
//!
//! The behaviour is split over sibling modules, all `impl AulosApp`: `nav` (routes, history,
//! search, visualizer), `art` (cover art, accent, theme, zoom, language), `notify` (session
//! notices as toasts), `overlay` (menus, dialogs, sheets, toasts), `shortcuts` (actions and key
//! bindings) and `dialogs` (native file pickers).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use aulos_core::library::covers::CoverThumb;
use aulos_core::library::palette;
use aulos_core::session::{BackgroundKey, Session, SessionEvent, SessionUpdate};
use aulos_core::task::{Effect, Spawner, TaskHandle};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement, MouseButton,
    NavigationDirection, ParentElement, RenderImage, Styled, Subscription, Task, Window,
    context::AppContextEntity as _,
};

use crate::art::is_dark;
use crate::overlay::{Overlays, Sheet};
use crate::route::{History, Route};
use crate::theme::{Accent, Palette, Theme, ThemeExt, WidthClass, dp, font};
use crate::views::visualizer::{VisualizerEvent, VisualizerView};
use crate::viz::Settings as VizSettings;
use crate::widgets::{
    CoverCache, InputField, Slider, SliderEvent, bind_input_keys, bind_slider_keys, render_menu,
};
use crate::{fonts, shortcuts, views};

/// What the UI thread receives: session results, and results of the app's own off-thread work.
pub enum Incoming {
    Session(SessionEvent),
    App(AppEvent),
    /// The OS media session came up or relayed a command (see `media_session`).
    Media(aulos_core::mpris::MprisEvent),
    /// The tray icon registered with the desktop, or could not (see `host`).
    TrayStarted(Result<crate::tray::TrayIcon, String>),
    /// A click, a menu entry or a host change of the tray icon.
    Tray(crate::tray::TrayEvent),
    /// The desktop's look changed (see `system_look`).
    #[cfg(target_os = "linux")]
    Look(crate::system_look::SystemLook),
}

/// The app's own asynchronous results.
pub enum AppEvent {
    /// Song counts and covers per genre, counted off the UI thread (see `views::genres`).
    GenreMeta(crate::views::genres::GenreMeta),
    /// Decoded art of the track whose cover key is `key`: blurred backdrop, accent colour and
    /// the large cover, as `(width, height, rgba)`. `generation` is the app's `art_gen` when the
    /// decode started; a result of an older one (the cover or the density changed meanwhile) is
    /// dropped.
    Art {
        key: String,
        generation: u64,
        /// BGRA pixels (swapped on the decoding thread).
        backdrop: Option<(u32, u32, Vec<u8>)>,
        accent: Option<palette::Accent>,
        large: Option<(u32, u32, Vec<u8>)>,
    },
}

pub struct AulosApp {
    pub session: Session,
    pub(crate) spawner: Spawner,
    pub(crate) tx: UnboundedSender<Incoming>,
    /// Background streams of the session (the playback tick, …), by key.
    streams: HashMap<BackgroundKey, TaskHandle>,
    /// The playback position carried between the session's ticks (see `position.rs`).
    pub(crate) clock: crate::position::PositionClock,

    // -- look ----------------------------------------------------------------------------
    pub pal: Palette,
    pub accent: Accent,
    pub(crate) accent_from: Accent,
    pub(crate) accent_to: Accent,
    pub(crate) accent_start: Instant,
    pub(crate) accent_task: Option<Task<()>>,
    /// The pending save of a volume changed from the keyboard (a held key repeats quickly).
    pub(crate) volume_save: Option<Task<()>>,
    /// The playing track's list and cover keys, built once per track rather than per row.
    now_keys: std::cell::RefCell<Option<NowKeys>>,
    /// The dominant colour of the current cover, before normalisation.
    pub(crate) cover_tint: Option<[f32; 3]>,
    /// Layout width in dp (the window's width divided by the zoom) and its class.
    pub width: f32,
    pub class: WidthClass,
    /// Android's font scale (1.0 elsewhere) and when it was read; see `AulosApp::sync_window`.
    pub(crate) font_scale: (f32, Option<Instant>),

    // -- navigation ----------------------------------------------------------------------
    pub route: Route,
    pub(crate) history: History,
    pub sheet: Option<Sheet>,
    pub sidebar_collapsed: bool,
    pub visualizer_open: bool,
    /// Per-page UI state; see `views/mod.rs`.
    pub views: views::State,

    // -- shared resources ----------------------------------------------------------------
    pub covers: CoverCache,
    pub overlays: Overlays,
    pub search: InputField,
    pub seek: Entity<Slider>,
    pub volume: Entity<Slider>,
    pub visualizer: Entity<VisualizerView>,
    /// The window's views other than the root; see `shell.rs`.
    pub(crate) frame: crate::shell::Frame,
    /// Downloadable preset packs; not in the browser, which has no folder to unpack into.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) packs: crate::packs::Packs,

    // -- cover-derived art of the current track ----------------------------------------
    /// Blurred backdrop of the current cover.
    pub backdrop: Option<Arc<RenderImage>>,
    /// The current cover at expanded-player resolution.
    pub cover_large: Option<Arc<RenderImage>>,
    pub(crate) now_key: Option<String>,
    pub(crate) art_done: Option<String>,
    pub(crate) art_pending: Option<String>,
    /// Bumped whenever art in flight or finished no longer matches the cover or the density.
    pub(crate) art_gen: u64,
    pub(crate) art_dirty: bool,
    /// Replaced backdrop/cover images, freed from the window's atlas on the next frame.
    pub(crate) art_stale: Vec<Arc<RenderImage>>,
    pub(crate) art_scale: f32,

    pub focus: FocusHandle,
    /// Tray, close-to-tray and window geometry state (see `host`).
    pub(crate) host: crate::host::HostState,
    _subscriptions: Vec<Subscription>,
}

impl AulosApp {
    pub fn new(spawner: Spawner, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let launched = Instant::now();
        // Thumbnails at the physical size of a grid card (256 px at 1x).
        CoverThumb::set_max_dim((256.0 * window.scale_factor()).round().clamp(128.0, 640.0) as u32);
        let (session, init_errors) = Session::bootstrap();
        crate::framestats::startup("Session::bootstrap", launched, false);
        let config = &session.config.config;
        let pal = Palette::new(is_dark(config.theme_mode, window));
        let accent = Accent::from_cover(None, &pal);
        crate::globals::set_global(cx, Theme { pal, accent });
        crate::theme::set_reduce_motion(cx, config.reduce_motion);
        let start_route = Route::startup(
            &config.startup_page,
            &config.last_view,
            config.experimental_converter,
        );

        let seek = cx.new(|_| {
            Slider::new("seek", 4.0, accent.fill, pal.track)
                .label(aulos_core::fl!("seek"))
                .step(0.02)
        });
        let volume = cx.new(|_| {
            Slider::new("volume", 4.0, accent.fill, pal.track).label(aulos_core::fl!("volume"))
        });
        let visualizer = {
            let settings = VizSettings::from_config(&session.config.config);
            cx.new(|cx| VisualizerView::new(settings, pal, cx))
        };
        let search = InputField::new(cx);
        let appearance = {
            let this = cx.entity();
            window.observe_window_appearance(move |window, cx| {
                this.update(cx, |app, cx| app.sync_theme(window, cx));
            })
        };
        // The focused element went away (a closed view, a field, a row): without a focus no
        // key reaches the app's context, so hand it back.
        let focus_lost = cx.on_focus_lost(window, |app, window, cx| {
            let target = app
                .overlays
                .dialog_focus
                .as_ref()
                .filter(|_| app.dialog_open())
                .unwrap_or(&app.focus)
                .clone();
            window.focus(&target, cx);
        });
        let subscriptions = vec![
            appearance,
            focus_lost,
            cx.subscribe(&seek, |app, _, event: &SliderEvent, cx| match *event {
                SliderEvent::Change(_) => app.session.set_seeking(true),
                SliderEvent::Commit(fraction) => {
                    app.session.set_seeking(false);
                    let update = app.session.seek_fraction(fraction);
                    app.run(update, cx);
                }
            }),
            cx.subscribe(&volume, |app, _, event: &SliderEvent, cx| match *event {
                SliderEvent::Change(volume) => {
                    let update = app.session.set_volume(volume);
                    app.run(update, cx);
                }
                SliderEvent::Commit(_) => app.session.commit_volume(),
            }),
            cx.subscribe(
                &visualizer,
                |app, _, event: &VisualizerEvent, cx| match event {
                    VisualizerEvent::Close => app.set_visualizer(false, cx),
                    VisualizerEvent::NoGpu => {
                        app.set_visualizer(false, cx);
                        app.toast_error(aulos_core::fl!("app-toast-visualizer-needs-gpu"), cx);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    VisualizerEvent::Packs => {
                        app.set_visualizer(false, cx);
                        views::settings::open_packs(app, cx);
                    }
                    #[cfg(target_arch = "wasm32")]
                    VisualizerEvent::ImportPresets => views::visualizer::import_presets(cx),
                    #[cfg(target_arch = "wasm32")]
                    VisualizerEvent::ForgetPresets => views::visualizer::forget_presets(cx),
                    VisualizerEvent::Prefs(settings) => app.session.set_visualizer_prefs(
                        settings.locked,
                        settings.sensitivity,
                        settings.preset.as_deref(),
                    ),
                },
            ),
            cx.subscribe(
                &search.state(),
                |app, _, _: &gpui_ce_elements::editable_text::TextChanged, cx| {
                    app.search_changed(cx);
                },
            ),
        ];

        let (tx, mut rx) = unbounded::<Incoming>();
        #[cfg(target_os = "linux")]
        crate::system_look::portal::start(&spawner, tx.clone());
        let mut app = Self {
            session,
            spawner,
            tx,
            streams: HashMap::new(),
            clock: crate::position::PositionClock::new(),
            pal,
            accent,
            accent_from: accent,
            accent_to: accent,
            accent_start: Instant::now(),
            accent_task: None,
            volume_save: None,
            now_keys: std::cell::RefCell::new(None),
            cover_tint: None,
            width: 1180.0,
            class: WidthClass::Expanded,
            font_scale: (1.0, None),
            route: start_route.clone(),
            history: History::new(start_route.clone()),
            sheet: None,
            sidebar_collapsed: false,
            visualizer_open: false,
            views: views::State::default(),
            covers: CoverCache::default(),
            overlays: Overlays::default(),
            search,
            seek,
            volume,
            visualizer,
            frame: crate::shell::Frame::new(&cx.entity().downgrade(), cx),
            #[cfg(not(target_arch = "wasm32"))]
            packs: crate::packs::Packs::new(),
            backdrop: None,
            cover_large: None,
            now_key: None,
            art_done: None,
            art_pending: None,
            art_gen: 0,
            art_dirty: true,
            art_stale: Vec::new(),
            art_scale: window.scale_factor(),
            focus: cx.focus_handle(),
            host: crate::host::HostState::default(),
            _subscriptions: subscriptions,
        };
        // Library scan and the stored library load.
        let stage = Instant::now();
        let start = app.session.start();
        app.run(start, cx);
        crate::framestats::startup("Session::start", stage, false);
        app.enter(start_route, cx);
        for (name, reason) in &init_errors {
            log::warn!("source {name} did not start: {reason}");
            views::overlays::on_connect_failed(&mut app, name, reason, false, cx);
        }
        views::settings::notify_folders_needing_access(&mut app, cx);
        window.focus(&app.focus, cx);
        app.attach_window(window, cx);
        crate::framestats::startup("AulosApp::new", launched, true);

        if crate::framestats::enabled() {
            // Reports idle windows too (the probe only reports when a frame is drawn).
            cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    crate::framestats::flush();
                }
            })
            .detach();
        }

        // Session events and app results arrive from other threads; apply them in batches on
        // the UI thread.
        cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(event) = rx.try_recv() {
                    batch.push(event);
                }
                if this
                    .update_in(cx, |app, window, cx| app.apply_incoming(batch, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }

    /// Where session effects deliver their events.
    pub(crate) fn sink(&self) -> impl FnMut(SessionEvent) + Send + 'static {
        let tx = self.tx.clone();
        move |event| {
            let _ = tx.unbounded_send(Incoming::Session(event));
        }
    }

    fn apply_incoming(
        &mut self,
        batch: Vec<Incoming>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A batch of nothing but position ticks that changed nothing else only moves the
        // position: the rest of the window need not render.
        let mut quiet = true;
        let playing = self.session.playback.is_playing();
        for incoming in batch {
            match incoming {
                Incoming::Session(event) => {
                    let tick = matches!(event, SessionEvent::PlaybackTick);
                    let update = self.session.apply_session_event(event);
                    quiet &= tick && is_quiet(&update);
                    self.present(update, cx);
                }
                Incoming::App(AppEvent::GenreMeta(meta)) => {
                    quiet = false;
                    views::genres::apply_meta(self, meta, cx);
                }
                Incoming::App(event) => {
                    quiet = false;
                    self.apply_art(event, window, cx);
                }
                #[cfg(target_os = "linux")]
                Incoming::Look(look) => {
                    quiet = false;
                    self.apply_system_look(look, window, cx);
                }
                event => {
                    quiet = false;
                    self.host_event(event, window, cx);
                }
            }
        }
        self.sync_tray_stop_after();
        self.sync_tray_icon(window, cx);
        views::menus::resolve_pending(self, cx);
        views::tagger::pump(self, cx);
        self.sync_streams();
        self.sync_position_driver(cx);
        let live = self
            .session
            .playback
            .current_track
            .as_ref()
            .is_some_and(|t| t.is_live_stream());
        // The tag editor's thumbnail decoding is pumped above and may have changed its page.
        let quiet = quiet && !live && self.route != Route::Tagger;
        if quiet && playing == self.session.playback.is_playing() {
            self.notify_position(cx);
        } else {
            cx.notify();
        }
    }

    /// Plays audio files handed over by another app ("Open With", the command line).
    #[cfg(desktop)]
    pub fn open_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let update = self.session.open_files(paths);
        self.run(update, cx);
    }

    /// Files dropped on the window (and not taken by a page's own drop zone): playlist files
    /// are imported as playlists, audio files play.
    #[cfg(desktop)]
    pub fn open_dropped(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let (playlists, audio): (Vec<_>, Vec<_>) = paths
            .iter()
            .filter(|p| p.is_file())
            .cloned()
            .partition(|p| aulos_core::library::m3u::is_playlist_path(p));
        if !playlists.is_empty() {
            let effect = aulos_core::session::import_playlist_files(playlists);
            self.run(effect, cx);
        }
        if !audio.is_empty() {
            self.open_files(audio, cx);
        }
    }

    /// Plays `file://` or `http(s)://` URIs handed over by another app (MPRIS `OpenUri`,
    /// Finder's "Open With").
    pub fn open_uris(&mut self, uris: &[String], cx: &mut Context<Self>) {
        match self.session.open_uris(uris) {
            Some(update) => self.run(update, cx),
            None => log::warn!("Unsupported or invalid URIs: {uris:?}"),
        }
    }

    /// Handles what the session answered with: runs the effect, takes note of the notices and
    /// refreshes what the changes touched. Every action and every event goes through here.
    pub fn run(&mut self, update: impl Into<SessionUpdate>, cx: &mut Context<Self>) {
        self.present(update, cx);
        cx.notify();
    }

    /// [`Self::run`] without the redraw: the caller notifies (or knows nothing needs it).
    fn present(&mut self, update: impl Into<SessionUpdate>, cx: &mut Context<Self>) {
        let SessionUpdate {
            effect,
            notices,
            changes,
        } = update.into();
        effect.spawn(&self.spawner, self.sink());
        for notice in &notices {
            self.show_notice(notice, cx);
        }
        let covers = changes.covers;
        if covers.cleared {
            self.covers.clear_thumbs();
        }
        for key in covers.removed.iter().chain(&covers.changed) {
            self.covers.remove_thumb(key);
            if self.now_key.as_deref() == Some(key) {
                self.invalidate_art();
            }
        }
        if changes.artist_photos_cleared {
            self.covers.clear_photos();
        }
        for photo in changes.artist_photos {
            if let Some(image) = crate::widgets::bgra_image(photo.width, photo.height, photo.bgra) {
                self.covers.add_photo(photo.name, image);
            }
        }
        for icon in changes.online_icons {
            if let Some(image) = crate::widgets::bgra_image(icon.width, icon.height, icon.bgra) {
                self.covers.add_icon(icon.url, image);
            }
        }
        if changes.track_changed || changes.cover_bytes_loaded || changes.library_loaded {
            self.art_dirty = true;
        }
        if changes.cover_bytes_loaded {
            self.zoomed_bytes_loaded(cx);
        }
        if changes.track_changed {
            self.session.set_seeking(false);
        }
        self.sync_streams();
        self.sync_position_driver(cx);
        #[cfg(target_os = "android")]
        if crate::android::media::sync(&mut self.session) {
            self.toast(aulos_core::fl!("notification-permission-context"), cx);
            // Let the explanation show before the system dialog covers it.
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(2500))
                    .await;
                crate::android::request_notification_permission();
            })
            .detach();
        }
    }

    /// Starts the background streams whose key appeared and stops those whose key went away.
    /// This is what drives the playback position tick.
    fn sync_streams(&mut self) {
        let wanted = self.session.background_streams();
        let keys: HashSet<&BackgroundKey> = wanted.iter().map(|(k, _)| k).collect();
        self.streams.retain(|key, task| {
            let keep = keys.contains(key);
            if !keep {
                task.abort();
            }
            keep
        });
        for (key, stream) in wanted {
            if !self.streams.contains_key(&key)
                && let Some(task) = Effect::stream(stream).spawn(&self.spawner, self.sink())
            {
                self.streams.insert(key, task);
            }
        }
    }

    // -- playback -------------------------------------------------------------------------

    /// Plays the album with cover key `key` from track `start`.
    pub fn play_album(&mut self, key: &str, start: usize, cx: &mut Context<Self>) {
        let Some(index) = self
            .session
            .library
            .albums
            .iter()
            .position(|a| a.cover_key == key)
        else {
            return;
        };
        let update = self.session.play_album(index, start);
        self.run(update, cx);
    }

    pub fn toggle_play(&mut self, cx: &mut Context<Self>) {
        let update = self.session.toggle_playback();
        self.run(update, cx);
    }

    pub fn next_track(&mut self, cx: &mut Context<Self>) {
        let update = self.session.next_track();
        self.run(update, cx);
    }

    pub fn previous_track(&mut self, cx: &mut Context<Self>) {
        let update = self.session.previous_track();
        self.run(update, cx);
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let update = self.session.stop();
        self.run(update, cx);
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        let update = self.session.toggle_shuffle();
        self.run(update, cx);
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        let update = self.session.cycle_repeat();
        self.run(update, cx);
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let update = self.session.toggle_mute();
        self.run(update, cx);
    }

    /// Toggles the favourite mark of `track`.
    pub fn toggle_favorite(&mut self, track: &aulos_core::library::Track, cx: &mut Context<Self>) {
        let update = self.session.toggle_favorite(track);
        self.run(update, cx);
    }

    /// Rates `track` with `stars` (0 clears).
    pub fn rate(&mut self, track: &aulos_core::library::Track, stars: u8, cx: &mut Context<Self>) {
        let update = self.session.set_rating(track, stars);
        self.run(update, cx);
    }

    /// Current volume (0..=1).
    pub fn current_volume(&self) -> f32 {
        self.session
            .playback
            .player
            .as_ref()
            .map_or(self.session.config.config.volume, |p| p.volume())
    }

    /// The cover key of the current track.
    pub fn now_playing_key(&self) -> Option<Arc<str>> {
        self.now_keys().map(|k| k.1)
    }

    /// The list key (for `Track::has_key`) and the cover key of the current track. Cloning the
    /// two `Arc`s is all a row pays; the strings are rebuilt only when the track or its album
    /// changes.
    pub fn now_keys(&self) -> Option<(Arc<str>, Arc<str>)> {
        let track = self.session.playback.current_track.as_ref()?;
        let mut cache = self.now_keys.borrow_mut();
        let fresh = cache.as_ref().is_some_and(|c| {
            track.has_key(&c.list) && c.album == track.album && c.artist == track.grouping_artist()
        });
        if !fresh {
            *cache = Some(NowKeys {
                list: track.key().into(),
                cover: track.cover_key().into(),
                album: track.album.clone(),
                artist: track.grouping_artist().to_owned(),
            });
        }
        cache.as_ref().map(|c| (c.list.clone(), c.cover.clone()))
    }
}

/// What [`AulosApp::now_keys`] remembers about the playing track.
struct NowKeys {
    list: Arc<str>,
    cover: Arc<str>,
    album: String,
    artist: String,
}

impl Focusable for AulosApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AulosApp {
    /// The window's root element: what the [`crate::shell::Shell`] renders.
    pub(crate) fn render_root(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let timed = crate::framestats::enabled();
        if timed {
            crate::framestats::begin_render();
        }
        self.note_viewport(window);
        #[cfg(target_arch = "wasm32")]
        crate::viz::probe(window);
        for old in self
            .covers
            .take_stale()
            .into_iter()
            .chain(self.art_stale.drain(..))
        {
            window.drop_image(old).ok();
        }
        if !self.visualizer_open {
            for old in self.visualizer.update(cx, |v, _| v.take_stale()) {
                window.drop_image(old).ok();
            }
        }
        self.sync_window(window, cx);
        self.sync_tray_icon(window, cx);
        // The browser's media controls (the desktop backends are fed by the session itself).
        #[cfg(target_arch = "wasm32")]
        crate::media_session::sync(&mut self.session);
        let pal = cx.pal();
        #[cfg(target_os = "android")]
        crate::android::sync_chrome(&pal);
        let body = if self.visualizer_open {
            views::visualizer::sync(self, cx);
            self.visualizer.clone().into_any_element()
        } else {
            views::chrome::render(self, window, cx)
        };
        let context = if self.visualizer_open {
            "AulosApp Visualizer"
        } else {
            "AulosApp"
        };
        // The system bars and the keyboard cover the window's edges; content stays clear of them.
        let insets = window.insets().effective();
        let body = gpui::div()
            .size_full()
            .pt(insets.top.max(gpui::px(0.0)))
            .pr(insets.right.max(gpui::px(0.0)))
            .pb(insets.bottom.max(gpui::px(0.0)))
            .pl(insets.left.max(gpui::px(0.0)))
            .child(body);
        let root = gpui::div()
            .id("aulos")
            .key_context(context)
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(pal.bg)
            .text_color(pal.text)
            .font_family(font())
            .text_size(dp(13.5))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|app, _, _, cx| app.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|app, _, _, cx| app.go_forward(cx)),
            );
        let root = self
            .install_actions(root, cx)
            .child(body)
            .children(views::overlays::render(self, window, cx))
            .children(render_menu(self, window, cx))
            .child(
                self.frame
                    .toasts
                    .clone()
                    .cached(crate::shell::Toasts::style()),
            )
            .into_any_element();
        if timed {
            let expanded = if self.views.expanded.open {
                "+expanded"
            } else {
                ""
            };
            crate::framestats::probe(root, format!("{}{expanded}", self.route.key()))
                .into_any_element()
        } else {
            root
        }
    }
}

/// Whether the session's answer to a tick asks for nothing: no follow-up, no notice and no
/// change for the UI to present.
fn is_quiet(update: &SessionUpdate) -> bool {
    let changes = &update.changes;
    update.effect.is_none()
        && update.notices.is_empty()
        && changes.covers.is_empty()
        && !(changes.library_loaded
            || changes.track_changed
            || changes.cover_bytes_loaded
            || changes.artist_photos_cleared
            || changes.playlist_created
            || changes.playlist_deleted)
        && changes.artist_photos.is_empty()
        && changes.online_icons.is_empty()
}

/// Registers the fonts and key bindings the window needs.
pub fn setup(cx: &mut App) {
    fonts::install(cx);
    crate::globals::set_global(cx, crate::system_look::SystemLook::default());
    bind_input_keys(cx);
    bind_slider_keys(cx);
    shortcuts::bind(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A position tick that changes nothing the UI shows must stay "quiet" (only the seek row is
    /// redrawn); every change the UI presents must break that.
    #[test]
    fn a_tick_is_quiet_unless_it_changes_what_shows() {
        assert!(is_quiet(&SessionUpdate::none()));
        for set in [
            (|c: &mut aulos_core::session::SessionChanges| c.track_changed = true) as fn(&mut _),
            |c| c.library_loaded = true,
            |c| c.cover_bytes_loaded = true,
            |c| c.artist_photos_cleared = true,
            |c| c.playlist_created = true,
            |c| c.playlist_deleted = true,
        ] {
            let mut update = SessionUpdate::none();
            set(&mut update.changes);
            assert!(!is_quiet(&update));
        }
    }
}
