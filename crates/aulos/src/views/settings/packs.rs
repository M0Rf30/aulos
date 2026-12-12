//! The Visualizer section: MilkDrop preset packs to download, update and remove, one compact
//! line each.

use aulos_core::format::format_size;
use aulos_core::visualizer::packs::PackSpec;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};

use super::controls::{Env, heading, note, section};
use crate::app::AulosApp;
use crate::packs::{self, Phase};
use crate::theme::{ThemeExt, dp, font_mono};
use crate::widgets::{Icon, IconButton, icon, tip};

/// A pack's tooltip: its description, then the license.
fn details(spec: &PackSpec) -> String {
    let license = aulos_core::fl!("packs-license", license = spec.license.clone());
    format!("{}\n{license}", spec.description)
}

fn percent(done: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 && done >= total => aulos_core::fl!("packs-unpacking"),
        Some(total) if total > 0 => aulos_core::fl!(
            "packs-downloading-percent",
            percent = (done * 100 / total).to_string()
        ),
        _ => aulos_core::fl!("packs-downloading"),
    }
}

pub fn view(app: &mut AulosApp, env: &Env, cx: &mut Context<AulosApp>) -> Div {
    let mut sec = section(
        heading(
            env,
            aulos_core::fl!("settings-sec-packs"),
            aulos_core::fl!("settings-packs-note"),
        )
        .mb(dp(4.0)),
    );
    if !app.packs.available() {
        return sec.child(note(env, aulos_core::fl!("packs-unavailable")));
    }
    let catalog: Vec<PackSpec> = app.packs.catalog().to_vec();
    for spec in &catalog {
        let installed = app.packs.installed_rev(&spec.id).map(str::to_owned);
        let control = match app.packs.phase(&spec.id) {
            Some(Phase::Download(done, total)) => status(env, percent(done, total)),
            Some(Phase::Removing) => status(env, aulos_core::fl!("packs-removing")),
            None => buttons(&spec.id, installed.as_deref(), &spec.rev, cx),
        };
        sec = sec.child(pack_row(
            env,
            &spec.id,
            spec.name.clone(),
            Some(spec.description.clone()),
            Some(details(spec)),
            spec.size,
            control,
        ));
    }
    // Packs on disk the catalog no longer lists can still be removed.
    let orphans: Vec<String> = app
        .packs
        .installed()
        .iter()
        .filter(|p| app.packs.catalog().iter().all(|s| s.id != p.id))
        .map(|p| p.id.clone())
        .collect();
    for id in orphans {
        let control = match app.packs.phase(&id) {
            Some(_) => status(env, aulos_core::fl!("packs-removing")),
            None => remove_button(&id, cx).into_any_element(),
        };
        sec = sec.child(pack_row(env, &id, id.clone(), None, None, None, control));
    }
    let dir = aulos_core::visualizer::packs::pack_root()
        .map_or_else(String::new, |dir| dir.display().to_string());
    sec.child(
        note(
            env,
            aulos_core::fl!("settings-packs-folder-note", dir = dir),
        )
        .mt(dp(10.0)),
    )
}

/// One line per pack: the name, the description cut to fit (whole, with the license, in the
/// tooltip; left out on a phone), the download size and the icon buttons.
fn pack_row(
    env: &Env,
    id: &str,
    name: String,
    desc: Option<String>,
    tooltip: Option<String>,
    size: Option<u64>,
    control: AnyElement,
) -> impl IntoElement {
    let pal = env.pal;
    div()
        .id(SharedString::from(format!("pack-row-{id}")))
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .h(dp(if env.compact { 48.0 } else { 38.0 }))
        .border_b_1()
        .border_color(pal.line)
        .when_some(tooltip, |d, text| d.tooltip(tip(text)))
        .child(
            div()
                .flex_none()
                .max_w(dp(200.0))
                .truncate()
                .text_size(dp(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(dp(12.0))
                .text_color(pal.text_3)
                .children(desc.filter(|_| !env.compact)),
        )
        .children(size.map(|bytes| {
            div()
                .flex_none()
                .font_family(font_mono())
                .text_size(dp(11.0))
                .text_color(pal.text_3)
                .child(format_size(bytes))
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .justify_end()
                .min_w(dp(64.0))
                .child(control),
        )
}

/// A job's progress in place of the buttons.
fn status(env: &Env, text: String) -> AnyElement {
    div()
        .text_size(dp(12.0))
        .text_color(env.pal.text_2)
        .child(text)
        .into_any_element()
}

fn remove_button(id: &str, cx: &mut Context<AulosApp>) -> IconButton {
    let target = id.to_owned();
    IconButton::ghost(
        SharedString::from(format!("pack-remove-{id}")),
        Icon::Trash,
        cx,
    )
    .tip(aulos_core::fl!("packs-remove"))
    .on_click(cx.listener(move |app, _, _, cx| packs::remove(app, &target, cx)))
}

/// Install; or, once installed, a check (or Update when the catalog moved on) and Remove.
fn buttons(
    id: &str,
    installed: Option<&str>,
    catalog_rev: &str,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let target = id.to_owned();
    let (glyph, label) = match installed {
        None => (Icon::DownloadSimple, aulos_core::fl!("packs-install")),
        Some(rev) if rev != catalog_rev => (Icon::ArrowClockwise, aulos_core::fl!("packs-update")),
        Some(_) => (Icon::Check, aulos_core::fl!("packs-installed")),
    };
    let up_to_date = installed.is_some_and(|rev| rev == catalog_rev);
    let accent = cx.accent();
    let main = if up_to_date {
        div()
            .id(SharedString::from(format!("pack-installed-{id}")))
            .flex()
            .items_center()
            .justify_center()
            .size(dp(30.0))
            .tooltip(tip(label))
            .child(icon(glyph, 16.0, false, accent.text))
            .into_any_element()
    } else {
        IconButton::toggle(
            SharedString::from(format!("pack-install-{id}")),
            glyph,
            true,
            cx,
        )
        .tip(label)
        .on_click(cx.listener(move |app, _, _, cx| packs::install(app, &target, cx)))
        .into_any_element()
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(2.0))
        .child(main)
        .children(installed.map(|_| remove_button(id, cx)))
        .into_any_element()
}
