//! Aulos on gpui-ce: the music player's second UI, growing beside the egui one.

// The shared infrastructure is ahead of the pages that use it: the widget kit and the
// `AulosApp` helpers are called as pages are ported.
#![allow(dead_code)]

mod app;
mod art;
mod dialogs;
mod fonts;
mod nav;
mod notify;
mod overlay;
mod route;
mod shortcuts;
mod theme;
mod toast;
mod views;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod viz;
#[cfg(any(target_os = "macos", target_os = "windows"))]
#[path = "viz_unavailable.rs"]
mod viz;
mod widgets;

use std::time::Duration;

use aulos_core::task::Spawner;
use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_platform::application;
use tracing_subscriber::EnvFilter;

fn main() {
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
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1180.0), px(760.0)),
                cx,
            ))),
            window_min_size: Some(size(px(480.0), px(400.0))),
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
