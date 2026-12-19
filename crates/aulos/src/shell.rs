//! The window's views.
//!
//! [`AulosApp`] is a model: it owns the session and every piece of UI state, but it is not what
//! the window renders. gpui keeps what a view drew while nothing it read has changed, and a
//! view that is notified makes every view above it render again. If the whole UI were one view,
//! the playback position (which ticks several times a second) would rebuild the sidebar, the
//! toolbar and the page each time. So the window shows a thin [`Shell`], and the parts that
//! change at different rates are views of their own, each rendering from the model:
//!
//! - [`Shell`]: the window root (key context, focus, overlays, the layers over the page);
//! - [`Body`]: sidebar, toolbar and page;
//! - [`Bars`]: the now bar (and the phone's tab bar);
//! - [`Position`]: the seek row of the now bar, and the phone's progress rail;
//! - [`Toasts`]: the toast stack, which repaints through each fade-out.
//!
//! Anything that changes the model calls `cx.notify()` on [`AulosApp`] and every view renders
//! again, as if it were one; [`AulosApp::notify_position`] and
//! [`AulosApp::notify_toasts`] notify only the view whose content changed.

#[cfg(not(target_arch = "wasm32"))]
use gpui::AppContext;
use gpui::context::AppContextEntity as _;
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, Render, StyleRefinement, Styled, WeakEntity,
    Window, div,
};

use aulos_core::task::Spawner;

use crate::app::AulosApp;
use crate::theme::{dp, size};
use crate::views;

/// The views of the window other than the root, held by [`AulosApp`] (weakly pointing back).
pub struct Frame {
    pub(crate) body: Entity<Body>,
    pub(crate) bars: Entity<Bars>,
    pub(crate) seek_row: Entity<Position>,
    pub(crate) rail: Entity<Position>,
    pub(crate) toasts: Entity<Toasts>,
}

impl Frame {
    pub fn new(app: &WeakEntity<AulosApp>, cx: &mut App) -> Self {
        Self {
            body: cx.new(|_| Body { app: app.clone() }),
            bars: cx.new(|_| Bars { app: app.clone() }),
            seek_row: cx.new(|_| Position {
                app: app.clone(),
                kind: PositionKind::Row,
            }),
            rail: cx.new(|_| Position {
                app: app.clone(),
                kind: PositionKind::Rail,
            }),
            toasts: cx.new(|_| Toasts { app: app.clone() }),
        }
    }
}

/// Creates the model and the window root that shows it.
pub fn new_root(spawner: Spawner, window: &mut Window, cx: &mut App) -> Entity<Shell> {
    let app = cx.new(|cx| AulosApp::new(spawner, window, cx));
    cx.new(|_| Shell { app })
}

/// The window root.
pub struct Shell {
    app: Entity<AulosApp>,
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        app.update(cx, |app, cx| app.render_root(window, cx))
    }
}

/// Runs code against the model of a window opened with [`new_root`] (the web build has no
/// callers: files and URIs only arrive from the desktop and Android shells).
#[cfg(not(target_arch = "wasm32"))]
pub trait WindowAppExt {
    fn update_app<R>(
        &self,
        cx: &mut impl AppContext,
        update: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) -> R,
    ) -> gpui::Result<R>;
}

#[cfg(not(target_arch = "wasm32"))]
impl WindowAppExt for gpui::WindowHandle<Shell> {
    fn update_app<R>(
        &self,
        cx: &mut impl AppContext,
        update: impl FnOnce(&mut AulosApp, &mut Window, &mut Context<AulosApp>) -> R,
    ) -> gpui::Result<R> {
        self.update(cx, |shell, window, cx| {
            let app = shell.app.clone();
            app.update(cx, |app, cx| update(app, window, cx))
        })
    }
}

/// Renders one part of the window from the model; empty once the model is gone.
fn from_model(
    app: &WeakEntity<AulosApp>,
    cx: &mut App,
    render: impl FnOnce(&mut AulosApp, &mut Context<AulosApp>) -> AnyElement,
) -> AnyElement {
    match app.upgrade() {
        Some(app) => app.update(cx, render),
        None => div().into_any_element(),
    }
}

/// Sidebar, toolbar and page.
pub struct Body {
    app: WeakEntity<AulosApp>,
}

impl Body {
    /// How the window lays the body out: whatever the bars leave.
    pub fn style() -> StyleRefinement {
        StyleRefinement::default().flex_1().min_h_0().w_full()
    }
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        from_model(&self.app, cx, |app, cx| {
            views::chrome::body(app, window, cx)
        })
    }
}

/// The now bar, or the phone's player strip and tab bar.
pub struct Bars {
    app: WeakEntity<AulosApp>,
}

impl Bars {
    /// The height the bars take, in dp: the style the window lays them out in.
    pub fn style(compact: bool) -> StyleRefinement {
        let height = if compact {
            size::MINI_BAR + size::TAB_BAR
        } else {
            size::NOW_BAR
        };
        StyleRefinement::default()
            .w_full()
            .flex_none()
            .h(dp(height))
    }
}

impl Render for Bars {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        from_model(&self.app, cx, |app, cx| {
            views::now_bar::bars(app, window, cx)
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PositionKind {
    /// Elapsed time, the seek slider and the time left.
    Row,
    /// The hairline progress rail on top of the phone's player strip.
    Rail,
}

/// What the playback position moves: the only view the clock notifies.
pub struct Position {
    app: WeakEntity<AulosApp>,
    kind: PositionKind,
}

impl Render for Position {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind;
        from_model(&self.app, cx, |app, cx| match kind {
            PositionKind::Row => views::now_bar::seek_row(app, cx),
            PositionKind::Rail => views::now_bar::rail(app),
        })
    }
}

/// The toast stack.
pub struct Toasts {
    app: WeakEntity<AulosApp>,
}

impl Toasts {
    /// Covers the window so the stack can sit at its bottom edge; takes no input itself.
    pub fn style() -> StyleRefinement {
        StyleRefinement::default()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }
}

impl Render for Toasts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        from_model(&self.app, cx, |app, cx| {
            views::toasts::render(app, window, cx)
        })
    }
}

impl AulosApp {
    /// Whether nothing but the now bar shows the playback position, so a tick need not render
    /// the rest of the window.
    pub(crate) fn position_only(&self) -> bool {
        let expanded = &self.views.expanded;
        !(expanded.open || expanded.sliding() || self.views.mini.on || self.visualizer_open)
    }

    /// The playback position moved: render what shows it.
    pub(crate) fn notify_position(&self, cx: &mut Context<Self>) {
        if !self.position_only() {
            cx.notify();
        } else if self.compact() {
            self.frame.rail.update(cx, |_, cx| cx.notify());
        } else {
            self.frame.seek_row.update(cx, |_, cx| cx.notify());
        }
    }

    /// The toast stack changed on its own (a fade-out step).
    pub(crate) fn notify_toasts(&self, cx: &mut Context<Self>) {
        self.frame.toasts.update(cx, |_, cx| cx.notify());
    }
}
