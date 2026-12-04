//! The source switcher: the chip in the top bar and its popup, plus the kind
//! and health marks and the unavailable-source card the pages share. The
//! chip exists on every page, and only when more than one source is
//! configured.

use crate::app::{App, Route};
use crate::theme::{self, ColorExt, Palette, Theme};
use crate::widgets::{EmptyState, empty_state_actions, paint_icon, paint_text};
use aulos_core::provider::ProviderType;
use aulos_core::session::{Session, SourceHealth, SourceInfo};
use egui::{Align, Color32, Context, CornerRadius, Id, Rect, Sense, Ui, pos2, vec2};
use egui_phosphor::regular;

/// The popup the chip opens; fixed so other pages can open it too
/// ([`open_popup`]).
fn popup_id() -> Id {
    Id::unique("source-switcher")
}

/// Opens the switcher popup under the toolbar chip.
pub fn open_popup(ctx: &Context) {
    egui::Popup::open_id(ctx, popup_id());
}

/// The glyph of a source kind: a disk for the local library, a cloud for a
/// Subsonic-like server, a speaker for MPD (which plays on its own server).
pub fn kind_icon(kind: ProviderType) -> &'static str {
    match kind {
        ProviderType::Local => regular::HARD_DRIVES,
        ProviderType::Subsonic => regular::CLOUD,
        ProviderType::Mpd => regular::SPEAKER_HIFI,
    }
}

fn kind_label(kind: ProviderType) -> String {
    match kind {
        ProviderType::Local => aulos_core::fl!("source-kind-local"),
        ProviderType::Subsonic => aulos_core::fl!("source-kind-subsonic"),
        ProviderType::Mpd => aulos_core::fl!("source-kind-mpd"),
    }
}

/// The colour of a source's status dot.
pub fn health_color(pal: &Palette, health: &SourceHealth) -> Color32 {
    match health {
        SourceHealth::Online => pal.ok,
        SourceHealth::Connecting => pal.warn,
        SourceHealth::Offline(_) => pal.danger,
    }
}

fn health_label(health: &SourceHealth) -> String {
    match health {
        SourceHealth::Online => aulos_core::fl!("connected"),
        SourceHealth::Connecting => aulos_core::fl!("source-status-connecting"),
        SourceHealth::Offline(_) => aulos_core::fl!("source-status-offline"),
    }
}

/// A source's tooltip: its name, kind and status, with the failure reason of
/// an offline one.
fn tooltip(source: &SourceInfo) -> String {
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

/// The chip: the active source's kind icon, name and status dot, which opens
/// the list of sources. Phones get the icon alone, with the dot on its
/// corner. Draws nothing with a single source.
pub fn chip(app: &mut App, ui: &mut Ui) {
    if app.session.providers.provider_list.len() < 2 {
        return;
    }
    let sources = app.session.sources();
    let Some(active) = sources.iter().find(|s| s.active) else {
        return;
    };
    let t = Theme::get(ui.ctx());
    let dot = health_color(&t.pal, &active.health);
    let resp = if app.compact() {
        // A square, touch-sized icon; the dot sits on its corner.
        let side = theme::size::TOUCH - 8.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), t.pal.text.alpha(0.06));
        }
        paint_icon(
            ui.painter(),
            rect.center(),
            kind_icon(active.kind),
            16.0,
            t.pal.text_1,
            false,
        );
        let corner = pos2(rect.right() - 6.0, rect.bottom() - 6.0);
        ui.painter().circle_filled(corner, 5.0, t.pal.bg);
        ui.painter().circle_filled(corner, 3.5, dot);
        resp
    } else {
        let font = theme::regular(13.0);
        let name_w = ui
            .painter()
            .layout_no_wrap(active.name.clone(), font.clone(), t.pal.text)
            .size()
            .x
            .min(150.0);
        // icon, name, status dot and caret, with their gaps and padding.
        let w = 10.0 + 14.0 + 6.0 + name_w + 8.0 + 7.0 + 6.0 + 11.0 + 10.0;
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 30.0), Sense::click());
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), t.pal.text.alpha(0.06));
        }
        let cy = rect.center().y;
        paint_icon(
            ui.painter(),
            pos2(rect.left() + 17.0, cy),
            kind_icon(active.kind),
            14.0,
            t.pal.text_2,
            false,
        );
        let name_left = rect.left() + 30.0;
        paint_text(
            ui.painter(),
            Rect::from_min_max(
                pos2(name_left, rect.top()),
                pos2(name_left + name_w, rect.bottom()),
            ),
            Align::Min,
            &active.name,
            font,
            t.pal.text_1,
        );
        ui.painter()
            .circle_filled(pos2(name_left + name_w + 11.5, cy), 3.5, dot);
        paint_icon(
            ui.painter(),
            pos2(rect.right() - 15.0, cy),
            regular::CARET_DOWN,
            11.0,
            t.pal.text_3,
            false,
        );
        resp
    };
    let resp = resp.on_hover_text(tooltip(active));

    let mut chosen = None;
    egui::Popup::menu(&resp).id(popup_id()).show(|ui| {
        ui.set_min_width(260.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        for source in &sources {
            if source_row(ui, &t.pal, source, app.compact()) {
                chosen = Some(source);
                ui.close();
            }
        }
    });
    if let Some(source) = chosen.filter(|s| !s.active) {
        app.switch_source(source.index);
    }
}

/// One row of the popup: kind icon, name over kind and status, status dot
/// and a check on the active source. Returns whether it was clicked.
fn source_row(ui: &mut Ui, pal: &Palette, source: &SourceInfo, touch: bool) -> bool {
    let height = if touch { theme::size::TOUCH } else { 42.0 };
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width().max(260.0), height),
        Sense::click(),
    );
    if source.active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.surface_sel);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.hover);
    }
    paint_icon(
        ui.painter(),
        pos2(rect.left() + 22.0, rect.center().y),
        kind_icon(source.kind),
        17.0,
        if source.active { pal.text } else { pal.text_2 },
        false,
    );
    let text_right = rect.right() - 54.0;
    let name_color = if source.active { pal.text } else { pal.text_1 };
    paint_text(
        ui.painter(),
        Rect::from_min_max(
            pos2(rect.left() + 42.0, rect.top() + 5.0),
            pos2(text_right, rect.center().y + 1.0),
        ),
        Align::Min,
        &source.name,
        theme::medium(13.5),
        name_color,
    );
    let detail = format!(
        "{} \u{00B7} {}",
        kind_label(source.kind),
        health_label(&source.health)
    );
    paint_text(
        ui.painter(),
        Rect::from_min_max(
            pos2(rect.left() + 42.0, rect.center().y + 2.0),
            pos2(text_right, rect.bottom() - 4.0),
        ),
        Align::Min,
        &detail,
        theme::regular(11.5),
        pal.text_3,
    );
    ui.painter().circle_filled(
        pos2(rect.right() - 38.0, rect.center().y),
        3.5,
        health_color(pal, &source.health),
    );
    if source.active {
        paint_icon(
            ui.painter(),
            pos2(rect.right() - 18.0, rect.center().y),
            regular::CHECK,
            14.0,
            pal.text,
            false,
        );
    }
    resp.on_hover_text(tooltip(source)).clicked()
}

/// What the user picked on an [`unavailable_card`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Open the switcher popup.
    SwitchSource,
    /// Open the server's settings.
    EditServer,
}

/// Carries out a [`Pick`].
pub fn apply(app: &mut App, pick: Pick) {
    match pick {
        Pick::SwitchSource => open_popup(&app.ctx),
        Pick::EditServer => app.navigate(Route::Settings),
    }
}

/// The active source when it is a server that failed to load a library that
/// is still empty. Every library page then shows its [`unavailable_card`], and
/// the error needs no toast.
pub fn offline_source(session: &Session) -> Option<SourceInfo> {
    let library = &session.library;
    session.active_source().filter(|s| {
        s.kind != ProviderType::Local
            && matches!(s.health, SourceHealth::Offline(_))
            && library.albums.is_empty()
            && library.tracks.is_empty()
    })
}

/// A server source with nothing to show: unreachable, still connecting or
/// simply empty. Offers the way out: another source, or the server's
/// settings.
pub fn unavailable_card(app: &App, ui: &mut Ui, source: &SourceInfo) -> Option<Pick> {
    let name = source.name.clone();
    let (icon, title, body, error) = match &source.health {
        SourceHealth::Offline(_) => (
            regular::CLOUD_SLASH,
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
    let detail = match &source.health {
        SourceHealth::Offline(reason) => Some(reason.as_str()),
        _ => None,
    };
    let state = EmptyState {
        icon,
        title: &title,
        body: &body,
        detail,
        error,
    };
    let edit = aulos_core::fl!("overlays-edit-server");
    // Without another source there is nothing to switch to.
    if app.session.providers.provider_list.len() > 1 {
        let (switch, edit) =
            empty_state_actions(ui, &state, &aulos_core::fl!("source-switch"), Some(&edit));
        if switch {
            Some(Pick::SwitchSource)
        } else {
            edit.then_some(Pick::EditServer)
        }
    } else {
        empty_state_actions(ui, &state, &edit, None)
            .0
            .then_some(Pick::EditServer)
    }
}

/// A one-line mark of the active source for page headers: kind icon, name,
/// status dot and status.
pub fn badge(ui: &mut Ui, pal: &Palette, source: &SourceInfo) {
    let font = theme::medium(12.5);
    let status = health_label(&source.health);
    let name_w = ui
        .painter()
        .layout_no_wrap(source.name.clone(), font.clone(), pal.text_2)
        .size()
        .x
        .min((ui.available_width() - 120.0).max(60.0));
    let status_font = theme::regular(12.5);
    let status_w = ui
        .painter()
        .layout_no_wrap(status.clone(), status_font.clone(), pal.text_3)
        .size()
        .x;
    let w = 18.0 + name_w + 14.0 + 7.0 + 6.0 + status_w;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    let cy = rect.center().y;
    paint_icon(
        ui.painter(),
        pos2(rect.left() + 7.0, cy),
        kind_icon(source.kind),
        13.0,
        pal.text_2,
        false,
    );
    let name_left = rect.left() + 18.0;
    paint_text(
        ui.painter(),
        Rect::from_min_max(
            pos2(name_left, rect.top()),
            pos2(name_left + name_w, rect.bottom()),
        ),
        Align::Min,
        &source.name,
        font,
        pal.text_2,
    );
    let dot_x = name_left + name_w + 14.0;
    ui.painter()
        .circle_filled(pos2(dot_x, cy), 3.5, health_color(pal, &source.health));
    paint_text(
        ui.painter(),
        Rect::from_min_max(pos2(dot_x + 9.0, rect.top()), rect.right_bottom()),
        Align::Min,
        &status,
        status_font,
        pal.text_3,
    );
    resp.on_hover_text(tooltip(source));
}
