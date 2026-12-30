//! Aulos on gpui-ce: a music player on top of `aulos-core`. All behaviour lives in the core
//! [`Session`](aulos_core::session::Session); this crate runs the effects and streams it hands
//! out on a [`Spawner`](aulos_core::task::Spawner) and draws the result with gpui-ce.
//!
//! Entry points: [`run`] for the desktop binary (`main.rs`). Android (a `cdylib` activity, see
//! `android/`) and the browser (`wasm32`, built with Trunk) add theirs next to it.

#[cfg(target_os = "android")]
mod android;
#[cfg(ui)]
mod app;
#[cfg(ui)]
mod art;
#[cfg(desktop)]
mod crash_log;
#[cfg(ui)]
mod dialogs;
#[cfg(ui)]
mod fonts;
#[cfg(ui)]
mod framestats;
#[cfg(ui)]
mod globals;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod heap;
#[cfg(ui)]
mod host;
#[cfg(ui)]
mod media_session;
#[cfg(ui)]
mod nav;
#[cfg(ui)]
mod notify;
#[cfg(ui)]
mod overlay;
#[cfg(not(target_arch = "wasm32"))]
mod packs;
#[cfg(ui)]
mod position;
#[cfg(ui)]
mod route;
#[cfg(ui)]
mod shell;
#[cfg(ui)]
mod shortcuts;
#[cfg(ui)]
mod system_look;
#[cfg(ui)]
mod theme;
#[cfg(ui)]
mod toast;
#[cfg(ui)]
mod topmost;
#[cfg(ui)]
mod tray;
#[cfg(ui)]
mod views;
#[cfg(ui)]
mod viz;
#[cfg(ui)]
mod widgets;

/// The desktop entry: logging, the tokio runtime behind the session's effects, then the window.
#[cfg(desktop)]
pub fn run() {
    use std::time::Duration;

    use aulos_core::task::Spawner;
    use gpui::{App, TitlebarOptions, WindowOptions, px, size};
    use gpui_platform::application;
    use shell::WindowAppExt as _;
    use tracing_subscriber::EnvFilter;

    // Before anything that can panic: a release build on Windows has no console to show it on.
    crash_log::install();
    // zbus (behind the file dialogs and the tray) keeps a tokio runtime of its own for its
    // blocking calls and sizes it to every core; two workers are plenty. Our own runtime below
    // sets its size explicitly.
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() {
        // SAFETY: first statement of `run`, before this process starts any thread.
        unsafe { std::env::set_var("TOKIO_WORKER_THREADS", "2") };
    }
    // SAFETY: still before this process starts any thread (see above).
    unsafe { aulos_core::desktop::stream_identity::apply() };
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    heap::limit_arenas();
    let log = tracing_subscriber::fmt().with_env_filter(
        EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| EnvFilter::new("info,wgpu=warn,naga=warn,zbus=warn")),
    );
    // A Windows release build has no console (see `main.rs`): its log goes to a file instead.
    #[cfg(all(windows, not(debug_assertions)))]
    match crash_log::log_file() {
        Some(file) => log
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init(),
        None => log.init(),
    }
    #[cfg(not(all(windows, not(debug_assertions))))]
    log.init();
    aulos_core::i18n::init_from_system();
    aulos_core::online::transport::install();

    // Files from "Open With" (`Exec=aulos %U`, Explorer) or the command line. A running instance
    // takes them over, so a second player never starts.
    let open_paths = aulos_core::desktop::open_args::from_env();
    if !open_paths.is_empty()
        && aulos_core::desktop::open_args::hand_off_to_running_instance(&open_paths)
    {
        return;
    }

    // The session's background work (library scan, covers, providers) runs on tokio.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("aulos-rt")
        .build()
        .expect("tokio runtime");
    let guard = runtime.enter();
    let spawner = Spawner::new(runtime.handle().clone());

    // macOS hands files from Finder's "Open With" (and dropped on the Dock icon) to the running
    // app as `file://` URLs instead of arguments.
    let (urls_tx, mut urls_rx) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let application = application();
    application.on_open_urls(move |urls| {
        let _ = urls_tx.unbounded_send(urls);
    });
    application.run(move |cx: &mut App| {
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
            // The desktop entry's id: the compositor matches windows to the launcher, icon and
            // pinned entry by it (Wayland `app_id`, X11 `WM_CLASS`).
            app_id: Some(aulos_core::config::APP_ID.into()),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |window, cx| shell::new_root(spawner, window, cx))
            .expect("open window");
        if !open_paths.is_empty() {
            let _ = window.update_app(cx, |app, _, cx| app.open_files(open_paths, cx));
        }
        cx.spawn(async move |cx| {
            use futures::StreamExt as _;
            while let Some(urls) = urls_rx.next().await {
                if window
                    .update_app(cx, |app, _, cx| app.open_uris(&urls, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.activate(true);
    });

    drop(guard);
    runtime.shutdown_timeout(Duration::from_millis(500));
}

/// The browser entry: logs to the console, restores what the page keeps (the library database,
/// the music folders), then opens the one window on the page's
/// canvas. gpui-ce appends its own `<canvas>` to the body and drives it from the browser's
/// event loop, so this returns while the app runs.
///
/// The page's loading text is replaced by the reason when the browser has neither WebGPU nor
/// WebGL2 (gpui-ce would draw its own message under it and never start the app).
#[cfg(target_arch = "wasm32")]
pub fn run_web() {
    use aulos_core::task::Spawner;
    use gpui::{App, WindowOptions};
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    // `try_init`: the subscriber also takes over `log` records (gpui's), and gpui's own console
    // logger then simply does not get installed.
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::INFO)
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .without_time()
                .with_writer(tracing_web::MakeWebConsoleWriter::new()),
        )
        .try_init();
    gpui_platform::web_init();
    aulos_core::i18n::init_from_system();

    wasm_bindgen_futures::spawn_local(async {
        let loading = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.get_element_by_id("loading"));
        if !web::has_graphics() {
            tracing::error!("Aulos failed to start: no WebGPU and no WebGL2");
            if let Some(loading) = loading {
                loading.set_inner_html(&aulos_core::fl!("app-web-start-failed"));
            }
            return;
        }
        // The saved library and music folders come back before the session opens its database.
        aulos_core::web_fs::init().await;
        // So do the presets the user imported for the visualizer.
        aulos_core::visualizer::source::restore().await;

        let app = gpui_platform::application().run(move |cx: &mut App| {
            app::setup(cx);
            cx.open_window(WindowOptions::default(), |window, cx| {
                shell::new_root(Spawner::browser(), window, cx)
            })
            .expect("open the window");
            cx.activate(true);
            if let Some(loading) = loading {
                loading.remove();
            }
        });
        // `run` returns at once here, and the app ends when its handle is dropped: keep it for
        // as long as the page lives.
        std::mem::forget(app);
    });
}

/// Browser-only helpers of the entry.
#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::JsCast;

    /// Whether the browser can draw at all: WebGPU, or a WebGL2 context on a scratch canvas.
    pub(super) fn has_graphics() -> bool {
        let Some(window) = web_sys::window() else {
            return false;
        };
        let webgpu = js_sys::Reflect::get(&window.navigator(), &"gpu".into())
            .is_ok_and(|gpu| !gpu.is_undefined() && !gpu.is_null());
        webgpu
            || window
                .document()
                .and_then(|document| document.create_element("canvas").ok())
                .and_then(|canvas| canvas.dyn_into::<web_sys::HtmlCanvasElement>().ok())
                .and_then(|canvas| canvas.get_context("webgl2").ok().flatten())
                .is_some()
    }
}
