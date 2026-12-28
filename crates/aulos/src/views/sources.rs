//! The source switcher: the chip in the toolbar and its menu, plus the kind and health marks and
//! the unavailable-source card the library pages share. The chip exists on every page, and only
//! when more than one source is configured.

use aulos_core::provider::ProviderType;
use aulos_core::session::{Session, SourceHealth, SourceInfo, SourceSwitch};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Rgba,
    Role, StatefulInteractiveElement, Styled, Window, div,
};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::route::Route;
use crate::theme::{Palette, ThemeExt, dp, radius};
use crate::widgets::{AnchorProbe, ControlExt, EmptyState, Icon, Pill, PillKind, icon, tip};

/// The glyph of a source kind: a disk for the local library, a cloud for a Subsonic-like server,
/// a speaker for MPD (which plays on its own server).
pub fn kind_icon(kind: ProviderType) -> Icon {
    match kind {
        ProviderType::Local => Icon::HardDrives,
        ProviderType::Subsonic | ProviderType::Soulseek => Icon::Cloud,
        ProviderType::Mpd => Icon::SpeakerHifi,
    }
}

pub fn kind_label(kind: ProviderType) -> String {
    match kind {
        ProviderType::Local => aulos_core::fl!("source-kind-local"),
        ProviderType::Subsonic => aulos_core::fl!("source-kind-subsonic"),
        ProviderType::Soulseek => aulos_core::fl!("source-kind-soulseek"),
        ProviderType::Mpd => aulos_core::fl!("source-kind-mpd"),
    }
}

/// The colour of a source's status dot.
pub fn health_color(pal: &Palette, health: &SourceHealth) -> Rgba {
    match health {
        SourceHealth::Online => pal.ok,
        SourceHealth::Connecting => pal.warn,
        SourceHealth::Offline(_) => pal.danger,
    }
}

pub fn health_label(health: &SourceHealth) -> String {
    match health {
        SourceHealth::Online => aulos_core::fl!("connected"),
        SourceHealth::Connecting => aulos_core::fl!("source-status-connecting"),
        SourceHealth::Offline(_) => aulos_core::fl!("source-status-offline"),
    }
}

/// A source's tooltip: its name, kind and status, with the failure reason of an offline one.
pub fn tooltip(source: &SourceInfo) -> String {
    let mut tip = format!(
        "{}\n{} \u{00B7} {}",
        source.name,
        kind_label(source.kind),
        health_label(&source.health)
    );
    if let SourceHealth::Offline(reason) = &source.health {
        tip.push('\n');
        tip.push_str(reason);
    }
    tip
}

/// A small status dot.
pub fn dot(color: Rgba) -> gpui::Div {
    div().flex_none().size(dp(7.0)).rounded(dp(3.5)).bg(color)
}

/// The sources as menu rows: kind icon, name, a check on the active one.
pub fn source_menu(app: &AulosApp) -> Menu {
    let mut menu = Menu::new().width(260.0);
    for source in app.session.sources() {
        let index = source.index;
        let label = format!(
            "{}  \u{00B7}  {}",
            source.name,
            health_label(&source.health)
        );
        menu = menu.item(
            MenuItem::new(Some(kind_icon(source.kind)), label)
                .checked(source.active)
                .on_select(move |app, window, cx| {
                    if !app
                        .session
                        .sources()
                        .iter()
                        .any(|s| s.index == index && s.active)
                    {
                        app.switch_source(index, window, cx);
                    }
                }),
        );
    }
    menu
}

impl AulosApp {
    /// Makes source `index` (a row of the session's provider list) the browsed one. Switching to
    /// or from MPD while something plays ends the playback, so that asks first; between local and
    /// Subsonic sources the music carries on.
    pub fn switch_source(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.session.plan_switch(index) {
            Some(SourceSwitch::ConfirmStop) => {
                super::overlays::confirm_switch(self, index, window, cx)
            }
            Some(SourceSwitch::KeepPlayer | SourceSwitch::ReplacePlayer) => {
                let update = self.session.switch_provider(index);
                self.run(update, cx);
            }
            None => {}
        }
    }

    /// Opens the source menu under `bounds` (the chip, or any trigger).
    pub fn open_source_menu(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = source_menu(self);
        self.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
    }
}

/// The chip: the active source's kind icon, name and status dot, which opens the list of sources.
/// Phones get the icon alone with the dot on its corner. `None` with a single source.
pub fn chip(app: &AulosApp, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    if app.session.providers.provider_list.len() < 2 {
        return None;
    }
    let active = app.session.sources().into_iter().find(|s| s.active)?;
    let pal = cx.pal();
    let color = health_color(&pal, &active.health);
    let probe = AnchorProbe::new();
    let trigger = probe.clone();
    let compact = app.compact();
    let body = div()
        .id("source-chip")
        .control(&pal, Role::Button)
        .aria_label(tooltip(&active))
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(dp(6.0))
        .h(dp(if compact { 36.0 } else { 30.0 }))
        .px(dp(10.0))
        .rounded(dp(radius::SM))
        .cursor_pointer()
        .hover_style(move |s| s.bg(pal.hover))
        .tooltip(tip(tooltip(&active)))
        .child(probe.element())
        .child(icon(
            kind_icon(active.kind),
            if compact { 16.0 } else { 14.0 },
            false,
            if compact { pal.text_1 } else { pal.text_2 },
        ));
    let body = if compact {
        body.child(
            dot(color)
                .absolute()
                .right(dp(6.0))
                .bottom(dp(6.0))
                .border_2()
                .border_color(pal.bg),
        )
    } else {
        body.child(
            div()
                .max_w(dp(150.0))
                .truncate()
                .text_size(dp(13.0))
                .text_color(pal.text_1)
                .child(active.name.clone()),
        )
        .child(dot(color))
        .child(icon(Icon::CaretDown, 11.0, false, pal.text_3))
    };
    Some(
        body.on_click(cx.listener(move |app, _, window, cx| {
            app.open_source_menu(trigger.bounds(), window, cx);
        }))
        .into_any_element(),
    )
}

/// What the user picked on an [`unavailable_card`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Open the source menu.
    SwitchSource,
    /// Open the server's settings.
    EditServer,
}

/// Carries out a [`Pick`].
pub fn apply(
    app: &mut AulosApp,
    pick: Pick,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    match pick {
        Pick::SwitchSource => app.open_source_menu(bounds, window, cx),
        Pick::EditServer => app.navigate(Route::Settings, cx),
    }
}

/// The active source when it is a server that failed to load a library that is still empty. Every
/// library page then shows its [`unavailable_card`], and the error needs no toast.
pub fn offline_source(session: &Session) -> Option<SourceInfo> {
    let library = &session.library;
    session.active_source().filter(|s| {
        s.kind != ProviderType::Local
            && matches!(s.health, SourceHealth::Offline(_))
            && library.albums.is_empty()
            && library.tracks.is_empty()
    })
}

/// A server source with nothing to show: unreachable, still connecting or simply empty. Offers
/// the way out: another source, or the server's settings.
pub fn unavailable_card(
    app: &AulosApp,
    source: &SourceInfo,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let name = source.name.clone();
    let (glyph, title, body, error) = match &source.health {
        SourceHealth::Offline(_) => (
            Icon::CloudSlash,
            aulos_core::fl!("source-unavailable-offline-title", name = name),
            aulos_core::fl!("source-unavailable-offline-body"),
            true,
        ),
        SourceHealth::Connecting => (
            kind_icon(source.kind),
            aulos_core::fl!("source-unavailable-connecting-title", name = name),
            aulos_core::fl!("source-unavailable-connecting-body"),
            false,
        ),
        SourceHealth::Online => (
            kind_icon(source.kind),
            aulos_core::fl!("source-unavailable-empty-title", name = name),
            aulos_core::fl!("source-unavailable-empty-body"),
            false,
        ),
    };
    let mut state = EmptyState::new(glyph, title, body);
    if error {
        state = state.error();
    }
    if let SourceHealth::Offline(reason) = &source.health {
        state = state.detail(reason.clone());
    }
    let probe = AnchorProbe::new();
    let trigger = probe.clone();
    let edit = Pill::new(
        "source-edit",
        aulos_core::fl!("overlays-edit-server"),
        PillKind::Secondary,
    )
    .on_click(cx.listener(|app, _, window, cx| {
        apply(app, Pick::EditServer, Bounds::default(), window, cx);
    }));
    // Without another source there is nothing to switch to.
    if app.session.providers.provider_list.len() > 1 {
        let switch = div().relative().child(probe.element()).child(
            Pill::new(
                "source-switch",
                aulos_core::fl!("source-switch"),
                PillKind::Primary,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                apply(app, Pick::SwitchSource, trigger.bounds(), window, cx);
            })),
        );
        state = state.action(switch).action(edit);
    } else {
        state = state.action(edit);
    }
    state.into_any_element()
}

/// A one-line mark of the active source for page headers: kind icon, name, status dot and status.
pub fn badge(source: &SourceInfo, pal: &Palette) -> AnyElement {
    div()
        .id("source-badge")
        .flex()
        .items_center()
        .gap(dp(6.0))
        .text_size(dp(12.5))
        .text_color(pal.text_2)
        .tooltip(tip(tooltip(source)))
        .child(icon(kind_icon(source.kind), 13.0, false, pal.text_2))
        .child(div().max_w(dp(160.0)).truncate().child(source.name.clone()))
        .child(dot(health_color(pal, &source.health)))
        .child(
            div()
                .text_color(pal.text_3)
                .child(health_label(&source.health)),
        )
        .into_any_element()
}
