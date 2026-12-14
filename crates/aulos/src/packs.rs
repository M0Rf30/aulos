//! Downloadable MilkDrop preset packs: the catalog lactea ships, what is installed, and the
//! background jobs that install, update and remove packs. The settings page lists them
//! (`views/settings/packs.rs`); the visualizer opens with the default pack when it finds no
//! presets at all. Every change rescans the visualizer's presets without a restart.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use aulos_core::visualizer::packs::{
    Catalog, InstalledPack, PackSpec, PackStore, ReqwestFetch, pack_store,
};
use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::Context;

use crate::app::AulosApp;

/// Longest between two progress messages of a download.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// What a job works on.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Target {
    /// One catalog pack, by id.
    Pack(String),
    /// The default packs, installed when there are no presets at all.
    Defaults,
}

#[derive(Clone, Copy)]
pub enum Phase {
    /// Downloading: bytes done and the total, when the server said.
    Download(u64, Option<u64>),
    Removing,
}

enum Msg {
    Progress(Target, u64, Option<u64>),
    /// The job ended: what it was called, the packs it installed or the reason it failed, and
    /// the presets found afterwards (when it succeeded).
    Done(
        Target,
        String,
        Result<Vec<String>, String>,
        Option<crate::viz::Scan>,
    ),
}

/// The packs state of the app.
pub struct Packs {
    catalog: Catalog,
    installed: Vec<InstalledPack>,
    jobs: HashMap<Target, Phase>,
    /// The default packs were already tried in this run: a failure is not retried on every
    /// opening of the visualizer.
    defaults_tried: bool,
}

impl Packs {
    pub fn new() -> Self {
        let mut packs = Self {
            catalog: Catalog::builtin(),
            installed: Vec::new(),
            jobs: HashMap::new(),
            defaults_tried: false,
        };
        packs.refresh();
        packs
    }

    /// Reads what is installed from disk.
    pub fn refresh(&mut self) {
        self.installed = pack_store().map(|s| s.installed()).unwrap_or_default();
    }

    /// The packs the app can download.
    pub fn catalog(&self) -> &[PackSpec] {
        &self.catalog.packs
    }

    /// The installed packs.
    pub fn installed(&self) -> &[InstalledPack] {
        &self.installed
    }

    /// The installed revision of `id`.
    pub fn installed_rev(&self, id: &str) -> Option<&str> {
        self.installed
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.rev.as_str())
    }

    /// What is happening to the pack `id`, if anything: its own job, or the default packs'
    /// when it is one of them (both write the same files, so neither may start beside the other).
    pub fn phase(&self, id: &str) -> Option<Phase> {
        self.jobs
            .get(&Target::Pack(id.to_owned()))
            .or_else(|| {
                self.catalog
                    .defaults()
                    .any(|s| s.id == id)
                    .then(|| self.jobs.get(&Target::Defaults))
                    .flatten()
            })
            .copied()
    }

    /// Whether the store has a folder to install into.
    pub fn available(&self) -> bool {
        pack_store().is_some()
    }
}

fn name_of(app: &AulosApp, id: &str) -> String {
    app.packs
        .catalog
        .get(id)
        .map_or_else(|| id.to_owned(), |s| s.name.clone())
}

/// Downloads and installs the catalog pack `id`, or updates it to the catalog's revision.
pub fn install(app: &mut AulosApp, id: &str, cx: &mut Context<AulosApp>) {
    let Some(spec) = app.packs.catalog.get(id).cloned() else {
        return;
    };
    let name = spec.name.clone();
    start(
        app,
        Target::Pack(id.to_owned()),
        name,
        Phase::Download(0, None),
        spec.size,
        cx,
        move |store, progress| {
            store
                .install(&spec, &ReqwestFetch, progress)
                .map(|p| vec![p.id])
        },
    );
}

/// Deletes the installed pack `id`.
pub fn remove(app: &mut AulosApp, id: &str, cx: &mut Context<AulosApp>) {
    let name = name_of(app, id);
    let id = id.to_owned();
    start(
        app,
        Target::Pack(id.clone()),
        name,
        Phase::Removing,
        None,
        cx,
        move |store, _| store.remove(&id).map(|()| Vec::new()),
    );
}

/// Installs the default packs when the visualizer found no presets at all (once per run).
/// The store itself declines when a pack is already installed.
pub fn ensure_defaults(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.packs.defaults_tried
        || !app.packs.available()
        || app
            .packs
            .catalog
            .defaults()
            .any(|s| app.packs.phase(&s.id).is_some())
    {
        return;
    }
    app.packs.defaults_tried = true;
    let catalog = app.packs.catalog.clone();
    let size = catalog.defaults().map(|s| s.size).sum::<Option<u64>>();
    start(
        app,
        Target::Defaults,
        String::new(),
        Phase::Download(0, None),
        size,
        cx,
        move |store, progress| {
            store
                .ensure_defaults(&catalog, false, &ReqwestFetch, progress)
                .map(|ps| ps.into_iter().map(|p| p.id).collect())
        },
    );
}

/// Runs `work` on the blocking pool and feeds its progress and its end back to the app. `size` is
/// the catalog's download size, for the percentage when the server sends no length (codeload
/// streams its archives chunked).
fn start<W>(
    app: &mut AulosApp,
    target: Target,
    name: String,
    phase: Phase,
    size: Option<u64>,
    cx: &mut Context<AulosApp>,
    work: W,
) where
    W: FnOnce(
            &PackStore,
            &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<String>, aulos_core::visualizer::packs::PackError>
        + Send
        + 'static,
{
    let busy = match &target {
        Target::Pack(id) => app.packs.phase(id).is_some(),
        Target::Defaults => app.packs.jobs.contains_key(&target),
    };
    if busy {
        return;
    }
    let Some(store) = pack_store() else {
        return;
    };
    app.packs.jobs.insert(target.clone(), phase);
    sync_status(app, cx);
    cx.notify();

    let (tx, mut rx) = unbounded::<Msg>();
    let job = target.clone();
    app.spawner.spawn_blocking(move || {
        let mut last = Instant::now();
        let progress_tx = tx.clone();
        let progress_target = job.clone();
        let result = work(&store, &mut |done, total| {
            let total = total.or(size);
            // The last chunk always goes through: unpacking follows, and takes a while.
            if last.elapsed() >= PROGRESS_EVERY || total == Some(done) {
                last = Instant::now();
                let _ =
                    progress_tx.unbounded_send(Msg::Progress(progress_target.clone(), done, total));
            }
        });
        let scan = result.is_ok().then(crate::viz::scan);
        let _ = tx.unbounded_send(Msg::Done(
            job,
            name,
            result.map_err(|e| e.to_string()),
            scan,
        ));
    });
    let job = target.clone();
    cx.spawn(async move |this, cx| {
        let mut finished = false;
        while let Some(msg) = rx.next().await {
            finished |= matches!(msg, Msg::Done(..));
            if this.update(cx, |app, cx| on_message(app, msg, cx)).is_err() {
                return;
            }
        }
        if !finished {
            // The job panicked, so no `Done` came: free its slot.
            this.update(cx, |app, cx| {
                app.packs.jobs.remove(&job);
                sync_status(app, cx);
                cx.notify();
            })
            .ok();
        }
    })
    .detach();
}

fn on_message(app: &mut AulosApp, msg: Msg, cx: &mut Context<AulosApp>) {
    match msg {
        Msg::Progress(target, done, total) => {
            if let Some(phase @ Phase::Download(..)) = app.packs.jobs.get_mut(&target) {
                *phase = Phase::Download(done, total);
            }
        }
        Msg::Done(target, name, result, scan) => {
            app.packs.jobs.remove(&target);
            app.packs.refresh();
            let removed =
                matches!(target, Target::Pack(_)) && matches!(&result, Ok(ids) if ids.is_empty());
            match result {
                Ok(ids) => {
                    if let Some(scan) = scan {
                        app.visualizer.update(cx, |v, cx| v.rescan(scan, cx));
                    }
                    if removed {
                        app.toast(aulos_core::fl!("packs-toast-removed", name = name), cx);
                    } else if !ids.is_empty() {
                        let names = ids
                            .iter()
                            .map(|id| name_of(app, id))
                            .collect::<Vec<_>>()
                            .join(", ");
                        app.toast(aulos_core::fl!("packs-toast-installed", name = names), cx);
                    }
                }
                Err(reason) => {
                    let name = if name.is_empty() {
                        aulos_core::fl!("packs-default-name")
                    } else {
                        name
                    };
                    app.toast_error(
                        aulos_core::fl!("packs-toast-failed", name = name, reason = reason),
                        cx,
                    );
                }
            }
        }
    }
    sync_status(app, cx);
    cx.notify();
}

/// Tells the visualizer what the default pack download is doing.
fn sync_status(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let status = match app.packs.jobs.get(&Target::Defaults) {
        Some(Phase::Download(done, Some(total))) if *total > 0 => Some(aulos_core::fl!(
            "viz-downloading-presets-percent",
            percent = (done * 100 / total).min(100).to_string()
        )),
        Some(_) => Some(aulos_core::fl!("viz-downloading-presets")),
        None => None,
    };
    app.visualizer
        .update(cx, |v, cx| v.set_pack_status(status, cx));
}
