//! The picture viewer: a cover, artist photo or embedded picture fitted to the window. It is a
//! dialog ([`Dialog::Image`]), so Esc, Enter and a click beside the picture close it and the
//! player's shortcuts stand down. A picture with more pixels than fit grows to its own size on a
//! click, and is then moved by dragging or scrolling.

use std::sync::Arc;

use aulos_core::library::{CoverArt, Track};
use gpui::context::AppContextTask as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, Pixels, Point,
    RenderImage, Role, ScrollHandle, Stateful, StatefulInteractiveElement, Styled,
    StyledImage as _, Task, Window, div, img, point, px,
};

use super::chrome::window_height;
use crate::app::AulosApp;
use crate::overlay::Dialog;
use crate::theme::{Palette, dp, size};
use crate::widgets::{ControlExt as _, Icon, IconButton, bgra_image, gesture, tip};

/// The longest side a picture is decoded to: beyond it the texture is not worth its memory, or
/// does not fit the GPU of a phone or a browser.
const MAX_DIM: u32 = if cfg!(any(target_arch = "wasm32", target_os = "android")) {
    2048
} else {
    4096
};

/// A picture must be this much bigger than its fitted size for a click to enlarge it further.
const WORTH_ENLARGING: f32 = 1.15;

/// How far (px) the pointer moves before a press is a drag, not a click.
const DRAG_START: f32 = 4.0;

/// The open picture.
pub struct ImageDialog {
    title: String,
    /// What the page already had, shown until `full` is decoded. Its owner frees it.
    preview: Arc<RenderImage>,
    /// The picture at full size.
    pub(crate) full: Option<Arc<RenderImage>>,
    /// The cover key whose bytes the session is loading.
    waiting: Option<String>,
    /// Shown at its own size instead of fitted to the window.
    actual: bool,
    scroll: ScrollHandle,
    /// Where the pointer was at the last step of a drag, and whether it has moved.
    grab: Option<Point<Pixels>>,
    dragged: bool,
    _decode: Option<Task<()>>,
}

/// Turns `el` into a button that enlarges the picture it shows; add the `on_click`.
pub fn zoomable(el: Stateful<Div>, pal: &Palette) -> Stateful<Div> {
    let name = aulos_core::fl!("picture-enlarge");
    el.control(pal, Role::Button)
        .aria_label(name.clone())
        .tooltip(tip(name))
        .cursor_pointer()
}

/// The size of a `picture` fitted into `room`, both `(width, height)`.
fn fit(picture: (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let scale = (room.0 / picture.0).min(room.1 / picture.1);
    (picture.0 * scale, picture.1 * scale)
}

/// The scroll offset (one axis) that keeps the spot of the picture under the pointer where it is
/// when the picture grows from `from` to `to`. `at` is the pointer in a viewport `view` long, in
/// whose middle the picture sits.
fn keep_under(at: f32, view: f32, from: f32, to: f32) -> f32 {
    let content = to.max(view);
    let spot = (at - view / 2.0) / from;
    (at - (content / 2.0 + spot * to)).clamp(view - content, 0.0)
}

impl AulosApp {
    /// Shows `picture`, which is all there is of it.
    pub fn zoom_image(
        &mut self,
        title: String,
        picture: Arc<RenderImage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = ImageDialog {
            title,
            preview: picture,
            full: None,
            waiting: None,
            actual: false,
            scroll: ScrollHandle::new(),
            grab: None,
            dragged: false,
            _decode: None,
        };
        self.open_image_dialog(dialog, window, cx);
    }

    /// Shows the encoded picture `bytes`, starting with its `preview`.
    pub fn zoom_bytes(
        &mut self,
        title: String,
        preview: Arc<RenderImage>,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom_image(title, preview, window, cx);
        self.decode_zoomed(Arc::new(bytes), cx);
    }

    /// Shows the cover `key`, the one of `track`. The thumbnail shows until the original is
    /// loaded and decoded, and stays when it cannot be. Does nothing for an album without one.
    pub fn zoom_cover(
        &mut self,
        key: &str,
        track: &Track,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let large = (self.now_key.as_deref() == Some(key))
            .then(|| self.cover_large.clone())
            .flatten();
        let Some(preview) =
            large.or_else(|| self.covers.thumb(key, &self.session.library.covers, cx))
        else {
            return;
        };
        self.zoom_image(title, preview, window, cx);
        if let Some(bytes) = self.session.cover_bytes.get(key) {
            self.decode_zoomed(bytes, cx);
            return;
        }
        if let Some(Dialog::Image(open)) = &mut self.overlays.dialog {
            open.waiting = Some(key.to_owned());
        }
        if self.session.cover_bytes.should_load(key)
            && let Some((provider, hint)) = self.session.cover_target(track)
        {
            let effect = self
                .session
                .load_cover_bytes(key.to_owned(), provider, hint);
            self.run(effect, cx);
        }
    }

    /// Cover bytes arrived: decodes them when the open picture waits for them.
    pub(crate) fn zoomed_bytes_loaded(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Image(open)) = &mut self.overlays.dialog else {
            return;
        };
        let Some(key) = &open.waiting else {
            return;
        };
        if let Some(bytes) = self.session.cover_bytes.get(key) {
            open.waiting = None;
            self.decode_zoomed(bytes, cx);
        }
    }

    /// Decodes the open picture off the UI thread. Closing it drops the task.
    fn decode_zoomed(&mut self, bytes: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            let pixels = cx
                .background_spawn(async move { CoverArt::decode_thumbnail_bgra(&bytes, MAX_DIM) })
                .await;
            this.update(cx, |app, cx| {
                if let Some(Dialog::Image(open)) = &mut app.overlays.dialog {
                    open.full = pixels.and_then(|(w, h, bgra)| bgra_image(w, h, bgra));
                    cx.notify();
                }
            })
            .ok();
        });
        if let Some(Dialog::Image(open)) = &mut self.overlays.dialog {
            open._decode = Some(task);
        }
    }

    fn zoomed(&mut self) -> Option<&mut ImageDialog> {
        match &mut self.overlays.dialog {
            Some(Dialog::Image(open)) => Some(open),
            _ => None,
        }
    }
}

/// The viewer; `None` when the open dialog is another one.
pub fn render(
    app: &AulosApp,
    focus: &FocusHandle,
    window: &Window,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let Some(Dialog::Image(open)) = &app.overlays.dialog else {
        return None;
    };
    let picture = open.full.as_ref().unwrap_or(&open.preview).clone();
    let pixels = picture.size(0);
    let pixels = (
        i32::from(pixels.width).max(1) as f32,
        i32::from(pixels.height).max(1) as f32,
    );
    let px_per_dp = f32::from(window.rem_size()) / 16.0;
    let view = (app.width, window_height(window));
    let margin = if app.compact() { 8.0 } else { 40.0 };
    let fitted = fit(
        pixels,
        (
            (view.0 - 2.0 * margin).max(1.0),
            (view.1 - 2.0 * margin).max(1.0),
        ),
    );
    let density = window.scale_factor() * px_per_dp;
    let native = (pixels.0 / density, pixels.1 / density);
    let enlargeable = open.full.is_some() && native.0 > fitted.0 * WORTH_ENLARGING;
    let actual = open.actual && enlargeable;
    let shown = if actual { native } else { fitted };

    let insets = window.insets().effective();
    let (top, bottom) = (insets.top.max(px(0.0)), insets.bottom.max(px(0.0)));
    let image = div()
        .id("zoom-image")
        .flex_none()
        .w(dp(shown.0))
        .h(dp(shown.1))
        .cursor_pointer()
        .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
            cx.stop_propagation();
            let Some(open) = app.zoomed() else { return };
            if open.dragged {
                return;
            }
            if !enlargeable {
                app.close_dialog(cx);
                return;
            }
            open.actual = !actual;
            let at = event.position();
            let along = |at: Pixels, view: f32, from: f32, to: f32| {
                px(px_per_dp * keep_under(f32::from(at) / px_per_dp, view, from, to))
            };
            open.scroll.set_offset(if actual {
                Point::default()
            } else {
                point(
                    along(at.x, view.0, fitted.0, native.0),
                    along(at.y - top, view.1, fitted.1, native.1),
                )
            });
            cx.notify();
        }))
        .child(img(picture).size_full().object_fit(ObjectFit::Fill));
    let pane = div()
        .id("zoom-pane")
        .size_full()
        .overflow_scroll()
        .track_scroll(&open.scroll)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, _| {
                if let Some(open) = app.zoomed() {
                    // A finger scrolls the pane by itself.
                    open.grab = (actual && !gesture::touch_ui()).then_some(event.position);
                    open.dragged = false;
                }
            }),
        )
        .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
            let Some(open) = app.zoomed() else { return };
            let Some(from) = open.grab.filter(|_| event.dragging()) else {
                return;
            };
            let step = event.position - from;
            if !open.dragged && step.magnitude() < f64::from(DRAG_START) {
                return;
            }
            open.dragged = true;
            open.grab = Some(event.position);
            let (offset, max) = (open.scroll.offset() + step, open.scroll.max_offset());
            open.scroll.set_offset(point(
                offset.x.clamp(-max.x, px(0.0)),
                offset.y.clamp(-max.y, px(0.0)),
            ));
            cx.notify();
        }))
        .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            if app.zoomed().is_some_and(|open| !open.dragged) {
                app.close_dialog(cx);
            }
        }))
        .child(
            // Sized by hand: a picture centred in a smaller box would hang out on both sides,
            // and only one of them can be scrolled to.
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(dp(shown.0.max(view.0)))
                .h(dp(shown.1.max(view.1)))
                .child(image),
        );
    let button = if gesture::touch_ui() || app.compact() {
        size::TOUCH
    } else {
        36.0
    };
    let close = IconButton::new(
        "zoom-close",
        Icon::X,
        gpui::rgb(0xFFFFFF),
        gpui::rgba(0xFFFFFF33),
    )
    .size(button, 18.0)
    .disc(gpui::rgba(0x0F0E0D99))
    .tip(aulos_core::fl!("tagger-lookup-close"))
    .on_click(cx.listener(|app, _, _, cx| app.close_dialog(cx)));
    Some(
        div()
            .id("zoom")
            .track_focus(focus)
            .tab_group()
            .role(Role::Dialog)
            .aria_modal(true)
            .aria_label(open.title.clone())
            .absolute()
            .inset_0()
            .occlude()
            .pt(top)
            .pb(bottom)
            .bg(app.pal.scrim())
            .child(pane)
            .child(
                div()
                    .absolute()
                    .top(top + px(12.0 * px_per_dp))
                    .right(dp(12.0))
                    .child(close),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{fit, keep_under};

    #[test]
    fn pictures_fit_whole_whatever_their_shape() {
        assert_eq!(fit((2000.0, 1000.0), (800.0, 600.0)), (800.0, 400.0));
        assert_eq!(fit((1000.0, 2000.0), (800.0, 600.0)), (300.0, 600.0));
        assert_eq!(fit((100.0, 100.0), (800.0, 600.0)), (600.0, 600.0));
    }

    #[test]
    fn enlarging_keeps_the_clicked_spot_and_stays_on_the_picture() {
        // The middle stays in the middle.
        assert_eq!(keep_under(400.0, 800.0, 600.0, 2000.0), -600.0);
        // The fitted picture runs from 100 to 700: its edges end up at the viewport's.
        assert_eq!(keep_under(100.0, 800.0, 600.0, 2000.0), 0.0);
        assert_eq!(keep_under(700.0, 800.0, 600.0, 2000.0), -1200.0);
        // An axis that still fits does not scroll.
        assert_eq!(keep_under(200.0, 800.0, 300.0, 500.0), 0.0);
    }
}
