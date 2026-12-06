//! Always-on-top for the mini player. gpui-ce has no setter for it, so the request goes to the
//! native window through its raw handle: `_NET_WM_STATE_ABOVE` on X11, `SetWindowPos` on
//! Windows, the window level on macOS. Wayland has no such request; `supported` is `false`
//! there and the pin is not shown.

#[cfg(not(desktop))]
use gpui::Window;

/// Where there is no native window to ask (Android, the browser).
#[cfg(not(desktop))]
pub fn supported(_: &Window) -> bool {
    false
}

#[cfg(not(desktop))]
pub fn set(_: &Window, _: bool) {}

#[cfg(desktop)]
pub use native::{set, supported};

#[cfg(desktop)]
mod native {
    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Whether `set` can work for this window.
    pub fn supported(window: &Window) -> bool {
        match raw(window) {
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Some(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => true,
            #[cfg(any(windows, target_os = "macos"))]
            Some(_) => true,
            _ => false,
        }
    }

    fn raw(window: &Window) -> Option<RawWindowHandle> {
        // `Window` has an inherent `window_handle` returning gpui's own handle; the raw one comes
        // from the trait.
        HasWindowHandle::window_handle(window)
            .ok()
            .map(|h| h.as_raw())
    }

    /// Asks for the window to stay above others (`on`) or stop doing so.
    pub fn set(window: &Window, on: bool) {
        let Some(handle) = raw(window) else { return };
        imp(handle, on);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn imp(handle: RawWindowHandle, on: bool) {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
        use x11rb::rust_connection::RustConnection;

        let id = match handle {
            RawWindowHandle::Xlib(h) => h.window as u32,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return,
        };
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            let (conn, screen) = RustConnection::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
            let above = conn
                .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
                .reply()?
                .atom;
            // [action (1 add, 0 remove), property, 0, source indication (1 application), 0]
            let event = ClientMessageEvent::new(32, id, state, [u32::from(on), above, 0, 1, 0]);
            conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?;
            conn.flush()?;
            Ok(())
        })();
        if let Err(e) = result {
            tracing::warn!("always-on-top request failed: {e}");
        }
    }

    #[cfg(windows)]
    fn imp(handle: RawWindowHandle, on: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
        };
        let RawWindowHandle::Win32(h) = handle else {
            return;
        };
        // SAFETY: `hwnd` is the live window of the calling thread.
        unsafe {
            SetWindowPos(
                h.hwnd.get() as _,
                if on { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    #[cfg(target_os = "macos")]
    fn imp(handle: RawWindowHandle, on: bool) {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        // NSNormalWindowLevel / NSFloatingWindowLevel.
        let level: isize = if on { 3 } else { 0 };
        let RawWindowHandle::AppKit(h) = handle else {
            return;
        };
        let view = h.ns_view.as_ptr().cast::<AnyObject>();
        // SAFETY: `ns_view` is the live content view of the window, used on the main thread.
        unsafe {
            let window: *mut AnyObject = msg_send![view, window];
            if !window.is_null() {
                let _: () = msg_send![window, setLevel: level];
            }
        }
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "freebsd",
        windows,
        target_os = "macos"
    )))]
    fn imp(_: RawWindowHandle, _: bool) {}
}
