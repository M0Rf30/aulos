//! The Visualizer section: MilkDrop preset packs to download, update and remove.

use aulos_core::format::format_size;
use aulos_core::visualizer::packs::PackSpec;
use gpui::prelude::FluentBuilder;
use gpui::{Context, Div, FontWeight, ParentElement, Styled, div};

use super::controls::{Env, heading, note, row, section};
use crate::app::AulosApp;
use crate::packs::{self, Phase};
use crate::theme::dp;
use crate::widgets::{Icon, Pill, PillKind};

/// What a pack's row says about the pack: its description, then the license and download size.
fn details(spec: &PackSpec) -> String {
    let license = aulos_core::fl!("packs-license", license = spec.license.clone());
    let meta = match spec.size {
        Some(bytes) => format!("{license} · {}", format_size(bytes)),
        None => license,
    };
    format!("{}\n{meta}", spec.description)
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
    let pal = env.pal;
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
        let id = spec.id.clone();
        let installed = app.packs.installed_rev(&id).map(str::to_owned);
        let control = match app.packs.phase(&id) {
            Some(Phase::Download(done, total)) => div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(percent(done, total)),
            Some(Phase::Removing) => div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("packs-removing")),
            None => buttons(&id, installed.as_deref(), &spec.rev, cx),
        };
        sec = sec.child(row(
            env,
            spec.name.clone(),
            details(spec),
            true,
            180.0,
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
            Some(_) => div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!("packs-removing")),
            None => div().child(remove_button(&id, cx)),
        };
        sec = sec.child(row(env, id.clone(), "", false, 120.0, control));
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

fn remove_button(id: &str, cx: &mut Context<AulosApp>) -> Pill {
    let target = id.to_owned();
    Pill::new(
        gpui::SharedString::from(format!("pack-remove-{id}")),
        aulos_core::fl!("packs-remove"),
        PillKind::Ghost,
    )
    .icon(Icon::Trash)
    .height(28.0)
    .on_click(cx.listener(move |app, _, _, cx| packs::remove(app, &target, cx)))
}

/// Install, or Update and Remove, for the pack `id`.
fn buttons(
    id: &str,
    installed: Option<&str>,
    catalog_rev: &str,
    cx: &mut Context<AulosApp>,
) -> Div {
    let target = id.to_owned();
    let main = match installed {
        None => Some(aulos_core::fl!("packs-install")),
        Some(rev) if rev != catalog_rev => Some(aulos_core::fl!("packs-update")),
        Some(_) => None,
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .when(main.is_none(), |d| {
            d.child(
                div()
                    .text_size(dp(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(aulos_core::fl!("packs-installed")),
            )
        })
        .children(main.map(|label| {
            Pill::new(
                gpui::SharedString::from(format!("pack-install-{id}")),
                label,
                PillKind::Accent,
            )
            .icon(Icon::DownloadSimple)
            .height(28.0)
            .on_click(cx.listener(move |app, _, _, cx| packs::install(app, &target, cx)))
        }))
        .children(installed.map(|_| remove_button(id, cx)))
}
