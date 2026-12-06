//! The OS media session: MPRIS on Linux, SMTC on Windows, Now Playing on macOS.
//!
//! The backend lives in `aulos_core::mpris`; this starts it and forwards what it yields (the
//! handle the session publishes through, and the commands of media keys, `playerctl`, shell
//! applets) to the app as [`Incoming::Media`]. In the browser, the page's own Media Session
//! (`web`) does the same.

#[cfg(not(target_arch = "wasm32"))]
use aulos_core::mpris::{self, NativeWindow};
use aulos_core::task::Spawner;
#[cfg(not(target_arch = "wasm32"))]
use futures::StreamExt;
use futures::channel::mpsc::UnboundedSender;
use gpui::Window;

use crate::app::Incoming;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::sync;

/// The native window the media session attaches to; only Windows binds it to one.
#[cfg(not(target_arch = "wasm32"))]
fn native_window(window: &Window) -> Option<NativeWindow> {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        // `Window` has an inherent `window_handle` returning gpui's own handle; the raw
        // one comes from the trait.
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            return Some(NativeWindow(handle.hwnd.get() as usize));
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

/// Starts the media session; its events arrive as [`Incoming::Media`]. Smoke runs skip it so
/// they never claim a name on the user's session bus.
#[cfg(not(target_arch = "wasm32"))]
pub fn start(spawner: &Spawner, tx: UnboundedSender<Incoming>, window: &Window) {
    if std::env::var_os("AULOS_SMOKE").is_some() {
        return;
    }
    let native = native_window(window);
    spawner.spawn(async move {
        let mut events = std::pin::pin!(mpris::mpris_stream(native));
        while let Some(event) = events.next().await {
            if tx.unbounded_send(Incoming::Media(event)).is_err() {
                break;
            }
        }
    });
}

/// Starts the page's Media Session; its commands arrive as [`Incoming::Media`].
#[cfg(target_arch = "wasm32")]
pub fn start(_spawner: &Spawner, tx: UnboundedSender<Incoming>, _window: &Window) {
    web::start(tx);
}
