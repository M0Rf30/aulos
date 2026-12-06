//! Aulos on gpui-ce: a music player on top of `aulos-core`. All behaviour lives in the core
//! [`Session`](aulos_core::session::Session); this crate runs the effects and streams it hands
//! out on a [`Spawner`](aulos_core::task::Spawner) and draws the result with gpui-ce.
//!
//! Entry points: [`run`] for the desktop binary (`main.rs`). Android (a `cdylib` activity, see
//! `android/`) and the browser (`wasm32`, built with Trunk) add theirs next to it.

// The shared infrastructure is ahead of the pages that use it: the widget kit and the
// `AulosApp` helpers are called as pages are ported.
#![allow(dead_code)]

#[cfg(target_os = "android")]
mod android;
#[cfg(desktop)]
mod app;
#[cfg(desktop)]
mod art;
#[cfg(desktop)]
mod dialogs;
#[cfg(desktop)]
mod fonts;
#[cfg(desktop)]
mod host;
#[cfg(desktop)]
mod media_session;
#[cfg(desktop)]
mod nav;
#[cfg(desktop)]
mod notify;
#[cfg(desktop)]
mod overlay;
#[cfg(desktop)]
mod route;
#[cfg(desktop)]
mod shortcuts;
#[cfg(desktop)]
mod theme;
#[cfg(desktop)]
mod toast;
#[cfg(desktop)]
mod tray;
#[cfg(desktop)]
mod views;
#[cfg(desktop)]
mod viz;
#[cfg(desktop)]
mod widgets;

/// The desktop entry: logging, the tokio runtime behind the session's effects, then the window.
#[cfg(desktop)]
pub fn run() {
    use std::time::Duration;

    use aulos_core::task::Spawner;
    use gpui::{App, AppContext, TitlebarOptions, WindowOptions, px, size};
    use gpui_platform::application;
    use tracing_subscriber::EnvFilter;

    aulos_core::desktop::stream_identity::apply();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,wgpu=warn,naga=warn,zbus=warn")),
        )
        .init();
    aulos_core::i18n::init_from_system();
    aulos_core::online::transport::install();

    // The session's background work (library scan, covers, providers) runs on tokio.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("aulos-rt")
        .build()
        .expect("tokio runtime");
    let guard = runtime.enter();
    let spawner = Spawner::new(runtime.handle().clone());

    application().run(move |cx: &mut App| {
        app::setup(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Aulos".into()),
                ..Default::default()
            }),
            window_bounds: Some(host::initial_bounds(cx)),
            // Small enough for the mini player (360 x 176 dp); saved geometry is still clamped to
            // `host::MIN_WINDOW_SIZE` so a restart never reopens at mini size.
            window_min_size: Some(size(px(360.0), px(176.0))),
            app_id: Some("aulos".into()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|cx| app::AulosApp::new(spawner, window, cx))
        })
        .expect("open window");
        cx.activate(true);
    });

    drop(guard);
    runtime.shutdown_timeout(Duration::from_millis(500));
}
