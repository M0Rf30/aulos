//! The root view: the aulos-core session, its event plumbing and the window's layout.
//!
//! Wiring follows the egui app (`crates/aulos/src/app.rs`): every action goes to the session,
//! which answers with a [`SessionUpdate`]; [`AulosApp::run`] spawns its effect, and the effect's
//! events come back through a channel into `Session::apply_session_event`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use aulos_core::config::ThemeMode;
use aulos_core::library::covers::CoverThumb;
use aulos_core::library::palette;
use aulos_core::session::{
    BackgroundKey, PlaybackNotice, Session, SessionEvent, SessionNotice, SessionUpdate,
};
use aulos_core::task::{Effect, Spawner, TaskHandle};
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, Image, ImageFormat,
    InteractiveElement, IntoElement, ParentElement, Render, Styled, Subscription,
    UniformListScrollHandle, Window, WindowAppearance, actions, div, px,
};

use crate::fonts;
use crate::theme::{Accent, FONT, Palette, size};
use crate::views;
use crate::views::visualizer::{VisualizerEvent, VisualizerView};
use crate::viz::Settings as VizSettings;
use crate::widgets::{Icon, Slider, SliderEvent};

actions!(
    aulos,
    [
        TogglePlay,
        Back,
        Confirm,
        SelectPrevious,
        SelectNext,
        PreviousPreset,
        NextPreset,
        ToggleLock,
        Quit
    ]
);

/// A page of the sidebar, or the full-window visualizer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Home,
    Albums,
    Artists,
    Songs,
    Genres,
    Folders,
    Playlists,
    Podcasts,
    Radio,
    Visualizer,
}

impl Route {
    pub const LIBRARY: [Route; 7] = [
        Route::Home,
        Route::Albums,
        Route::Artists,
        Route::Songs,
        Route::Genres,
        Route::Folders,
        Route::Playlists,
    ];
    pub const LISTEN: [Route; 2] = [Route::Podcasts, Route::Radio];

    pub fn label(self) -> String {
        match self {
            Route::Home => aulos_core::fl!("sidebar-home"),
            Route::Albums => aulos_core::fl!("sidebar-albums"),
            Route::Artists => aulos_core::fl!("sidebar-artists"),
            Route::Songs => aulos_core::fl!("sidebar-songs"),
            Route::Genres => aulos_core::fl!("sidebar-genres"),
            Route::Folders => aulos_core::fl!("sidebar-folders"),
            Route::Playlists => aulos_core::fl!("sidebar-playlists"),
            Route::Podcasts => aulos_core::fl!("sidebar-podcasts"),
            Route::Radio => aulos_core::fl!("sidebar-radio"),
            Route::Visualizer => aulos_core::fl!("nowbar-visualizer"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Route::Home => Icon::House,
            Route::Albums => Icon::VinylRecord,
            Route::Artists => Icon::Microphone,
            Route::Songs => Icon::MusicNotes,
            Route::Genres => Icon::Shapes,
            Route::Folders => Icon::FolderSimple,
            Route::Playlists => Icon::Playlist,
            Route::Podcasts => Icon::MicrophoneStage,
            Route::Radio => Icon::Radio,
            Route::Visualizer => Icon::Waveform,
        }
    }
}

pub struct AulosApp {
    pub session: Session,
    spawner: Spawner,
    tx: UnboundedSender<SessionEvent>,
    /// Background streams of the session (the playback tick, …), by key.
    streams: HashMap<BackgroundKey, TaskHandle>,
    pub pal: Palette,
    pub accent: Accent,
    /// The cover key the accent was derived for.
    accent_for: Option<String>,
    pub route: Route,
    /// Cover key of the album whose track list is open.
    pub album_open: Option<String>,
    /// Row of the open album's list that Enter plays.
    pub selected_track: usize,
    /// Cover images by album key: gpui decodes them in the background and caches the pixels.
    covers: HashMap<String, Arc<Image>>,
    pub grid_scroll: UniformListScrollHandle,
    pub seek: Entity<Slider>,
    pub volume: Entity<Slider>,
    pub visualizer: Entity<VisualizerView>,
    /// The last playback failure, shown until the next action.
    pub notice: Option<String>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl AulosApp {
    pub fn new(spawner: Spawner, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Thumbnails at the physical size of a grid card (256 px at 1x).
        CoverThumb::set_max_dim((256.0 * window.scale_factor()).round().clamp(128.0, 640.0) as u32);
        let (session, init_errors) = Session::bootstrap();
        for (name, reason) in &init_errors {
            log::warn!("source {name} did not start: {reason}");
        }
        let pal = Palette::new(is_dark(session.config.config.theme_mode, window));
        let accent = Accent::from_cover(None, &pal);
        let seek = cx.new(|_| Slider::new("seek", 4.0, accent.fill, pal.track));
        let volume = cx.new(|_| Slider::new("volume", 4.0, accent.fill, pal.track));
        let visualizer = {
            let settings = VizSettings::from_config(&session.config.config);
            cx.new(|_| VisualizerView::new(settings, pal))
        };
        let appearance = {
            let this = cx.entity();
            window.observe_window_appearance(move |window, cx| {
                this.update(cx, |app, cx| app.appearance_changed(window, cx));
            })
        };
        let subscriptions = vec![
            appearance,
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
                    VisualizerEvent::Close => app.navigate(Route::Albums, cx),
                },
            ),
        ];

        let (tx, mut rx) = unbounded::<SessionEvent>();
        let mut app = Self {
            session,
            spawner,
            tx,
            streams: HashMap::new(),
            pal,
            accent,
            accent_for: None,
            route: Route::Albums,
            album_open: None,
            selected_track: 0,
            covers: HashMap::new(),
            grid_scroll: UniformListScrollHandle::new(),
            seek,
            volume,
            visualizer,
            notice: None,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        // Library scan and the stored library load, as in the egui app.
        let start = app.session.start();
        app.run(start, cx);
        app.sync_streams();
        window.focus(&app.focus, cx);

        // Session events arrive from tokio tasks; apply them in batches on the UI thread.
        cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut batch = vec![first];
                while let Ok(event) = rx.try_recv() {
                    batch.push(event);
                }
                if this
                    .update(cx, |app, cx| app.apply_events(batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }

    fn sink(&self) -> impl FnMut(SessionEvent) + Send + 'static {
        let tx = self.tx.clone();
        move |event| {
            let _ = tx.unbounded_send(event);
        }
    }

    fn apply_events(&mut self, events: Vec<SessionEvent>, cx: &mut Context<Self>) {
        for event in events {
            let update = self.session.apply_session_event(event);
            self.run(update, cx);
        }
        self.sync_streams();
        cx.notify();
    }

    /// Handles what the session answered with: runs the effect, takes note of the notices and
    /// refreshes what the changes touched. Every action and every event goes through here.
    pub fn run(&mut self, update: impl Into<SessionUpdate>, cx: &mut Context<Self>) {
        let SessionUpdate {
            effect,
            notices,
            changes,
        } = update.into();
        effect.spawn(&self.spawner, self.sink());
        for notice in &notices {
            if let SessionNotice::Playback(PlaybackNotice::PlayFailed(reason)) = notice {
                log::error!("playback failed: {reason}");
                self.notice = Some(aulos_core::fl!(
                    "app-toast-playback-failed",
                    reason = reason.to_string()
                ));
            }
        }
        let covers = changes.covers;
        if covers.cleared {
            for (_, image) in self.covers.drain() {
                image.remove_asset(cx);
            }
        }
        for key in covers.removed.iter().chain(&covers.changed) {
            if let Some(image) = self.covers.remove(key) {
                image.remove_asset(cx);
            }
        }
        if changes.track_changed || changes.library_loaded || !covers.changed.is_empty() {
            self.update_accent(cx);
        }
        if changes.track_changed {
            self.session.set_seeking(false);
        }
        self.sync_streams();
        cx.notify();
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

    /// The cover image of album `key`, built from the core's thumbnail the first time.
    pub fn cover_image(&mut self, key: &str) -> Option<Arc<Image>> {
        if let Some(image) = self.covers.get(key) {
            return Some(Arc::clone(image));
        }
        let thumb = self.session.library.covers.get(key)?;
        let format = if thumb.encoded.starts_with(&[0xFF, 0xD8]) {
            ImageFormat::Jpeg
        } else {
            ImageFormat::Png
        };
        let image = Arc::new(Image::from_bytes(format, thumb.encoded.to_vec()));
        self.covers.insert(key.to_owned(), Arc::clone(&image));
        Some(image)
    }

    /// The cover key of the current track.
    pub fn now_playing_key(&self) -> Option<String> {
        self.session
            .playback
            .current_track
            .as_ref()
            .map(|t| t.cover_key())
    }

    /// Derives the accent from the current track's cover (off the UI thread).
    fn update_accent(&mut self, cx: &mut Context<Self>) {
        let key = self.now_playing_key();
        if key == self.accent_for {
            return;
        }
        let bytes = key
            .as_deref()
            .and_then(|k| self.session.library.covers.get(k))
            .map(|thumb| thumb.encoded.clone());
        if key.is_some() && bytes.is_none() {
            // The thumbnail has not arrived yet; the next cover change retries.
            return;
        }
        self.accent_for = key;
        let task = cx.background_spawn(async move {
            bytes.and_then(|b| palette::extract(&b)).map(|a| a.color)
        });
        cx.spawn(async move |this, cx| {
            let color = task.await;
            this.update(cx, |app, cx| {
                app.accent = Accent::from_cover(color, &app.pal);
                let (fill, track) = (app.accent.fill, app.pal.track);
                for slider in [&app.seek, &app.volume] {
                    slider.update(cx, |s, cx| s.set_colors(fill, track, cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The system switched between light and dark (also reported once after start-up).
    fn appearance_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let dark = is_dark(self.session.config.config.theme_mode, window);
        if dark == self.pal.dark {
            return;
        }
        self.pal = Palette::new(dark);
        self.accent_for = None;
        self.visualizer.update(cx, |v, _| v.set_palette(self.pal));
        self.update_accent(cx);
        let (fill, track) = (self.accent.fill, self.pal.track);
        for slider in [&self.seek, &self.volume] {
            slider.update(cx, |s, cx| s.set_colors(fill, track, cx));
        }
        cx.notify();
    }

    // -- navigation ---------------------------------------------------------

    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        let was_viz = self.route == Route::Visualizer;
        self.route = route;
        self.album_open = None;
        self.notice = None;
        let entering = route == Route::Visualizer;
        if entering && !was_viz {
            let pcm = Arc::clone(&self.session.playback.pcm_buffer);
            self.session.set_visualizer_capture(true);
            self.visualizer.update(cx, |v, _| v.open(pcm));
        } else if was_viz && !entering {
            self.session.set_visualizer_capture(false);
            let settings = self.visualizer.update(cx, |v, _| v.close());
            self.session.set_visualizer_prefs(
                settings.locked,
                settings.sensitivity,
                settings.preset.as_deref(),
            );
        }
        cx.notify();
    }

    pub fn open_album(&mut self, key: String, cx: &mut Context<Self>) {
        self.album_open = Some(key);
        self.selected_track = 0;
        cx.notify();
    }

    // -- playback ---------------------------------------------------------------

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
        self.notice = None;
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

    /// Current volume (0..=1).
    pub fn current_volume(&self) -> f32 {
        self.session
            .playback
            .player
            .as_ref()
            .map_or(self.session.config.config.volume, |p| p.volume())
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if self.route == Route::Visualizer {
            self.navigate(Route::Albums, cx);
        } else if self.album_open.take().is_some() {
            cx.notify();
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.route == Route::Albums
            && let Some(key) = self.album_open.clone()
        {
            let start = self.selected_track;
            self.play_album(&key, start, cx);
        }
    }

    fn select(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.route != Route::Albums {
            return;
        }
        let Some(key) = &self.album_open else {
            return;
        };
        let Some(album) = self
            .session
            .library
            .albums
            .iter()
            .find(|a| &a.cover_key == key)
        else {
            return;
        };
        let last = album.tracks.len().saturating_sub(1);
        self.selected_track = self.selected_track.saturating_add_signed(delta).min(last);
        cx.notify();
    }
}

impl Focusable for AulosApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AulosApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = self.pal;
        let visualizer = self.route == Route::Visualizer;
        let body: AnyElement = if visualizer {
            self.visualizer.clone().into_any_element()
        } else {
            let width = f32::from(window.viewport_size().width);
            let rail = width < size::COLLAPSE_BELOW;
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_h_0()
                        .child(views::sidebar::render(self, rail, cx))
                        .child(match self.route {
                            Route::Albums => views::albums::render(self, rail, window, cx),
                            route => views::placeholder::render(self, route),
                        }),
                )
                .child(views::now_bar::render(self, cx))
                .into_any_element()
        };
        div()
            .id("aulos")
            .key_context("AulosApp")
            .track_focus(&self.focus)
            .on_action(cx.listener(|app, _: &TogglePlay, _, cx| app.toggle_play(cx)))
            .on_action(cx.listener(|app, _: &Back, _, cx| app.back(cx)))
            .on_action(cx.listener(|app, _: &Confirm, _, cx| app.confirm(cx)))
            .on_action(cx.listener(|app, _: &SelectPrevious, _, cx| app.select(-1, cx)))
            .on_action(cx.listener(|app, _: &SelectNext, _, cx| app.select(1, cx)))
            .on_action(cx.listener(|app, _: &PreviousPreset, _, cx| {
                app.visualizer.update(cx, |v, cx| v.previous(cx));
            }))
            .on_action(cx.listener(|app, _: &NextPreset, _, cx| {
                app.visualizer.update(cx, |v, cx| v.next(cx));
            }))
            .on_action(cx.listener(|app, _: &ToggleLock, _, cx| {
                app.visualizer.update(cx, |v, cx| v.toggle_lock(cx));
            }))
            .on_action(|_: &Quit, _, cx| cx.quit())
            .size_full()
            .bg(pal.bg)
            .text_color(pal.text)
            .font_family(FONT)
            .text_size(px(13.5))
            .child(body)
    }
}

fn is_dark(mode: ThemeMode, window: &Window) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

/// Registers the fonts and key bindings the window needs.
pub fn setup(cx: &mut App) {
    use gpui::KeyBinding;
    fonts::install(cx);
    cx.bind_keys([
        KeyBinding::new("space", TogglePlay, Some("AulosApp")),
        KeyBinding::new("escape", Back, Some("AulosApp")),
        KeyBinding::new("enter", Confirm, Some("AulosApp")),
        KeyBinding::new("up", SelectPrevious, Some("AulosApp")),
        KeyBinding::new("down", SelectNext, Some("AulosApp")),
        KeyBinding::new("left", PreviousPreset, Some("AulosApp")),
        KeyBinding::new("right", NextPreset, Some("AulosApp")),
        KeyBinding::new("l", ToggleLock, Some("AulosApp")),
        KeyBinding::new("ctrl-q", Quit, None),
    ]);
}
