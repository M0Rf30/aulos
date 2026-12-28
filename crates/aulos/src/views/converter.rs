//! The converter page (port of `crates/aulos/src/views/converter.rs`): the job queue on the left
//! and the output card on the right (one pane at a time, behind a switch, on phones).
//!
//! Everything the page decides lives in `aulos_core::session::ConvertState` (queue, start, pause,
//! cancel, retry) and in the persisted `Config` (format, sample rate, channels, file name pattern,
//! CUE/tag switches, output folder, encoder options); this module draws them and routes the
//! user's clicks as [`Intent`]s.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use aulos_core::config::Config;
use aulos_core::convert::encoder::{FlacBitDepth, FlacOptions, LossyOptions, Mp3Mode};
use aulos_core::convert::estimate::{self, Target};
use aulos_core::convert::options::{
    BITRATE_KBPS_OPTIONS, FLAC_BIT_DEPTH_OPTIONS, FLAC_COMPRESSION_OPTIONS, MP3_MODE_OPTIONS,
    OPUS_BITRATE_KBPS_OPTIONS, SAMPLE_RATE_OPTIONS, VORBIS_QUALITY_OPTIONS, bitrate_kbps_label,
    flac_bit_depth_label, format_short_label, mp3_mode_label, rate_label,
};
use aulos_core::convert::source::khz;
use aulos_core::convert::{
    self, BuiltinPreset, ChannelMode, ConvertJob, ConvertPreset, CoverMode, DitherMode,
    ExistingPolicy, GainMode, JobCounts, JobId, JobKind, JobState, OutputFormat, PregapMode,
    PresetError, ResamplerSetting, naming,
};
use aulos_core::session::ConvertState;
use gpui::{
    AnyElement, App, ClickEvent, ColorExt as _, Context, Div, Entity, ExternalPaths, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Rgba, Role, StatefulInteractiveElement, Styled,
    Task, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _,
};

use super::PageKey;
use crate::app::AulosApp;
#[cfg(not(target_arch = "wasm32"))]
use crate::dialogs::Filter;
use crate::overlay::{Menu, MenuAnchor, MenuItem};
use crate::route::Route;
use crate::theme::{Palette, dp, font_mono, lerp_color, radius};
use crate::widgets::{
    AnchorProbe, ContextMenuExt, ControlExt as _, EmptyState, Icon, IconButton, InputField, Pill,
    PillKind, Seg, Segmented, TextField, Toggle, icon, page_title, progress_bar, tag_badge,
};

/// Height of one job row (10 dp padding, two text lines, 1 dp border) and the gap under it.
const ROW_H: f32 = 54.0;
const ROW_GAP: f32 = 6.0;
/// Width of the progress/status column of a job row.
const STATUS_W: f32 = 150.0;
/// Formats shown in the segmented control, in the design's order.
const MAIN_FORMATS: [(OutputFormat, &str); 5] = [
    (OutputFormat::Flac, "FLAC"),
    (OutputFormat::Alac, "ALAC"),
    (OutputFormat::Opus, "Opus"),
    (OutputFormat::Mp3, "MP3"),
    (OutputFormat::Aac, "AAC"),
];
/// Every other format the core can write, offered in a dropdown.
const OTHER_FORMATS: [OutputFormat; 6] = [
    OutputFormat::Wav16,
    OutputFormat::Wav24,
    OutputFormat::Wav32Float,
    OutputFormat::Aiff16,
    OutputFormat::Aiff24,
    OutputFormat::OggVorbis,
];

/// The browser build: no file manager to show outputs in (they are written into a picked folder
/// or downloaded, see `aulos_core::convert::web`) and no tags copied.
const IN_BROWSER: bool = cfg!(target_arch = "wasm32");

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    /// The file name pattern field (created on first entry).
    pattern: Option<InputField>,
    /// Whether the field had focus last frame: losing it commits the draft.
    pattern_focused: bool,
    /// Phones: 0 shows the queue, 1 the output card.
    pane: usize,
    scroll: UniformListScrollHandle,
    /// Repaints the page while jobs run (progress lives in atomics the jobs update).
    _tick: Option<Task<()>>,
    /// The preset name field (created on first use).
    preset_name: Option<InputField>,
    /// The saved preset the name field and the Rename / Delete buttons act on.
    selected_preset: Option<String>,
    /// The ffmpeg path field and whether it had focus last frame (losing it commits the draft).
    ffmpeg_path: Option<InputField>,
    ffmpeg_focused: bool,
    /// Whether the advanced options are unfolded.
    advanced: bool,
    /// The finished job whose details are shown under the queue.
    detail: Option<JobId>,
}

/// What the preset dropdown can pick.
#[derive(Clone)]
enum PresetPick {
    Builtin(BuiltinPreset),
    /// A saved preset, by name.
    User(String),
}

/// What the user asked for while the page was drawn.
#[derive(Clone)]
enum Intent {
    AddFiles,
    AddFolder,
    Existing(ExistingPolicy),
    Resampler(ResamplerSetting),
    Gain(GainMode),
    Pregap(PregapMode),
    Strict(bool),
    ChangeDir,
    OpenDir(PathBuf),
    Format(OutputFormat),
    Rate(Option<u32>),
    Channels(ChannelMode),
    Pattern(String),
    SplitCue(bool),
    CopyTags(bool),
    Pause,
    Resume,
    FlacCompression(u8),
    FlacDepth(FlacBitDepth),
    Mp3Mode(Mp3Mode),
    Bitrate(u32),
    VorbisQuality(f32),
    Preset(PresetPick),
    SavePreset,
    RenamePreset,
    DeletePreset,
    Dither(DitherMode),
    DsdRate(u32),
    TargetLufs(i32),
    Limiter(bool),
    Cover(CoverMode),
    Gapless(bool),
    FfmpegPath(String),
    #[cfg(not(target_arch = "wasm32"))]
    PickFfmpeg,
    RecheckFfmpeg,
    Advanced,
    Detail(JobId),
    CopyReport(JobId),
    Start,
    CancelAll,
    ClearFinished,
    Cancel(JobId),
    Retry(JobId),
    Remove(JobId),
    Pane(usize),
}

/// The route was entered: probe for ffmpeg (a no-op once known) and keep the progress moving. A
/// format this platform cannot write (an `ffmpeg` one where none can run) falls back to FLAC.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if !app.session.config.config.convert_format.is_available() {
        set_config(app, cx, |c| c.convert_format = OutputFormat::Flac);
    }
    let probe = ConvertState::detect_ffmpeg(
        app.session
            .config
            .config
            .convert_options
            .ffmpeg_path
            .clone(),
    );
    app.run(probe, cx);
    let probes = app.session.convert.probe_missing();
    app.run(probes, cx);
    pattern_field(app, cx);
    app.views.converter._tick = Some(cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let alive = this.update(cx, |app, cx| {
                if !matches!(app.route, Route::Converter) {
                    return false;
                }
                if app
                    .session
                    .convert
                    .jobs
                    .iter()
                    .any(|j| j.state == JobState::Running)
                {
                    cx.notify();
                }
                true
            });
            if !matches!(alive, Ok(true)) {
                break;
            }
        }
    }));
}

/// Up / Down / Enter: the page has no keyboard selection.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

/// Adds the local files of `tracks` to the input list and opens the converter (the library's
/// "Convert" row).
pub fn enqueue_tracks(
    app: &mut AulosApp,
    tracks: &[aulos_core::library::Track],
    cx: &mut Context<AulosApp>,
) {
    let files: Vec<PathBuf> = tracks
        .iter()
        .filter(|t| &*t.provider_id == "local")
        .map(|t| t.path.clone())
        .collect();
    if files.is_empty() {
        return;
    }
    let probes = app.session.convert.enqueue(files);
    app.run(probes, cx);
    app.navigate(Route::Converter, cx);
}

/// Queues the audio files at and under `paths`. The walk reads folders and CUE sheets, so it
/// runs off the UI thread.
fn enqueue_paths(paths: Vec<PathBuf>, cx: &mut Context<AulosApp>) {
    let walk = cx.background_executor().spawn(async move {
        convert::source::collect_sources(
            paths
                .into_iter()
                .filter(|p| p.is_file() || p.is_dir())
                .collect(),
        )
    });
    cx.spawn(async move |this, cx| {
        let files = walk.await;
        this.update(cx, |app, cx| {
            if !files.is_empty() {
                let probes = app.session.convert.enqueue(files);
                app.run(probes, cx);
            }
        })
        .ok();
    })
    .detach();
}

/// Saves what the pattern and ffmpeg fields hold. A click on a button leaves the keyboard focus
/// in a field, so its commit on blur has not run when the button acts.
fn commit_drafts(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.converter.pattern_focused {
        let draft = pattern_field(app, cx).text(cx);
        if draft != app.session.config.config.convert_name_pattern {
            apply(app, Intent::Pattern(draft), cx);
        }
    }
    if app.views.converter.ffmpeg_focused {
        let draft = ffmpeg_field(app, cx).text(cx);
        if draft.trim() != ffmpeg_path_text(&app.session.config.config) {
            apply(app, Intent::FfmpegPath(draft), cx);
        }
    }
}

fn pattern_field(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> InputField {
    if let Some(field) = &app.views.converter.pattern {
        return field.clone();
    }
    let field = InputField::new(cx);
    field.set_text(&app.session.config.config.convert_name_pattern, cx);
    app.views.converter.pattern = Some(field.clone());
    field
}

fn preset_field(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> InputField {
    if let Some(field) = &app.views.converter.preset_name {
        return field.clone();
    }
    let field = InputField::new(cx);
    app.views.converter.preset_name = Some(field.clone());
    field
}

fn ffmpeg_field(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> InputField {
    if let Some(field) = &app.views.converter.ffmpeg_path {
        return field.clone();
    }
    let field = InputField::new(cx);
    field.set_text(&ffmpeg_path_text(&app.session.config.config), cx);
    app.views.converter.ffmpeg_path = Some(field.clone());
    field
}

fn ffmpeg_path_text(config: &Config) -> String {
    config
        .convert_options
        .ffmpeg_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

/// The text fields of the output card.
struct Fields {
    pattern: InputField,
    preset: InputField,
    ffmpeg: InputField,
}

/// What the page needs to draw and to act on the app.
#[derive(Clone)]
struct Env {
    pal: Palette,
    accent: crate::theme::Accent,
    app: Entity<AulosApp>,
}

impl Env {
    /// A click handler that applies `intent`.
    fn click(&self, intent: Intent) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let app = self.app.clone();
        move |_, _, cx| {
            let intent = intent.clone();
            app.update(cx, |app, cx| apply(app, intent, cx));
        }
    }
}

// ---------------------------------------------------------------- page

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    // The pattern field commits when it loses focus and mirrors the saved setting otherwise.
    let field = pattern_field(app, cx);
    let focused = field.is_focused(window, cx);
    if app.views.converter.pattern_focused && !focused {
        let draft = field.text(cx);
        if draft != app.session.config.config.convert_name_pattern {
            apply(app, Intent::Pattern(draft), cx);
        }
    }
    app.views.converter.pattern_focused = focused;
    if !focused {
        let saved = &app.session.config.config.convert_name_pattern;
        if field.text(cx) != *saved {
            field.set_text(saved, cx);
        }
    }

    // The ffmpeg path field works the same way.
    let ffmpeg = ffmpeg_field(app, cx);
    let focused = ffmpeg.is_focused(window, cx);
    if app.views.converter.ffmpeg_focused && !focused {
        let draft = ffmpeg.text(cx);
        if draft.trim() != ffmpeg_path_text(&app.session.config.config) {
            apply(app, Intent::FfmpegPath(draft), cx);
        }
    }
    app.views.converter.ffmpeg_focused = focused;
    let saved = ffmpeg_path_text(&app.session.config.config);
    if !focused && ffmpeg.text(cx) != saved {
        ffmpeg.set_text(&saved, cx);
    }
    let preset = preset_field(app, cx);
    let fields = Fields {
        pattern: field,
        preset,
        ffmpeg,
    };

    let env = Env {
        pal: app.pal,
        accent: app.accent,
        app: cx.entity(),
    };
    let pal = env.pal;
    let pad = app.page_pad();
    let config = &app.session.config.config;

    let mut page = div()
        .size_full()
        .flex()
        .flex_col()
        .gap(dp(14.0))
        .px(dp(pad))
        .pt(dp(4.0))
        .pb(dp(16.0))
        .on_drop(cx.listener(|_, paths: &ExternalPaths, _, cx| {
            enqueue_paths(paths.paths().to_vec(), cx);
        }))
        .child(header(&env, config, app.compact()));

    if let Some(error) = &app.session.convert.dir_error {
        let text = aulos_core::fl!("converter-dir-error", error = error.to_string());
        page = page.child(banner(
            &env,
            pal.danger,
            Icon::WarningCircle,
            text,
            Some((
                aulos_core::fl!("converter-change-folder"),
                Intent::ChangeDir,
            )),
        ));
    }
    if config.convert_format.requires_ffmpeg() {
        match convert::ffmpeg::cached(config.convert_options.ffmpeg_path.as_deref()).map(|caps| {
            caps.as_ref()
                .is_some_and(|c| c.supports(config.convert_format))
        }) {
            Some(true) => {}
            Some(false) => {
                let text = aulos_core::fl!(
                    "converter-ffmpeg-missing",
                    format = format_short_label(config.convert_format)
                );
                page = page.child(banner(&env, pal.warn, Icon::Warning, text, None));
            }
            None => {
                page = page.child(banner(
                    &env,
                    pal.text_2,
                    Icon::Info,
                    aulos_core::fl!("converter-checking-ffmpeg"),
                    None,
                ));
            }
        }
    }

    let body = div().flex_1().min_h_0().w_full().flex().min_w_0();
    let body = if app.compact() {
        let pane = app.views.converter.pane;
        let switch = Segmented::new(
            "converter-pane",
            [
                Seg::from(aulos_core::fl!("converter-queue-title")),
                Seg::from(aulos_core::fl!("converter-pane-output")),
            ],
            pane,
        )
        .height(34.0)
        .on_change({
            let app = env.app.clone();
            move |i, _, cx| {
                app.update(cx, |app, cx| apply(app, Intent::Pane(i), cx));
            }
        });
        page = page.child(div().flex().child(switch));
        if pane == 0 {
            body.child(queue(app, &env))
        } else {
            body.child(output_card(app, &env, &fields, true))
        }
    } else {
        // The card gives up width before the queue is squeezed under ~half.
        let content = app.width - super::sidebar::width(app) - 2.0 * pad;
        let card_w = (if app.narrow() { 300.0_f32 } else { 340.0 }).min(content * 0.48);
        body.gap(dp(20.0))
            .child(queue(app, &env))
            .child(output_card(app, &env, &fields, false).w(dp(card_w)))
    };
    page.child(body).into_any_element()
}

fn header(env: &Env, config: &Config, compact: bool) -> Div {
    let pal = env.pal;
    let dir = output_label(config);
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap_x(dp(12.0))
        .gap_y(dp(4.0))
        .min_w_0()
        .child(page_title(aulos_core::fl!("converter-title"), pal.text).flex_none())
        .child(tag_badge(
            aulos_core::fl!("converter-lab-badge"),
            pal.text_1,
            gpui::rgba(0),
            pal.text_5,
        ));
    if !compact {
        row = row
            // The title keeps its size; when the note (long in some languages) and folder do not
            // fit beside it, the row wraps them onto a line of their own.
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(dp(14.0))
                    .text_color(pal.text_2)
                    .child(aulos_core::fl!("converter-experimental-note")),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(dp(240.0))
                    .min_w_0()
                    .truncate()
                    .font_family(font_mono())
                    .text_size(dp(12.0))
                    .text_color(pal.text_1)
                    .child(dir),
            );
    }
    row
}

/// A tinted notice bar with an optional underlined action link.
fn banner(
    env: &Env,
    tone: Rgba,
    glyph: Icon,
    text: String,
    action: Option<(String, Intent)>,
) -> Div {
    let pal = env.pal;
    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .w_full()
        .px(dp(12.0))
        .py(dp(8.0))
        .rounded(dp(radius::MD))
        .bg(tone.opacity(0.08))
        .border_1()
        .border_color(tone.opacity(0.28))
        .child(icon(glyph, 15.0, false, tone))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(dp(12.5))
                .text_color(pal.text)
                .child(text),
        );
    if let Some((label, intent)) = action {
        bar = bar.child(
            div()
                .id("converter-banner-action")
                .control(&pal, Role::Button)
                .aria_label(label.clone())
                .flex_none()
                .text_size(dp(13.0))
                .text_color(pal.text_1)
                .underline()
                .cursor_pointer()
                .hover_style(move |s| s.text_color(pal.text))
                .child(label)
                .on_click(env.click(intent)),
        );
    }
    bar
}

// ---------------------------------------------------------------- queue

/// The design's 28 dp "Clear finished" button.
fn ghost_button(env: &Env, id: &'static str, label: String, intent: Intent) -> impl IntoElement {
    Pill::new(id, label, PillKind::Ghost)
        .height(28.0)
        .on_click(env.click(intent))
}

/// The design's 28 dp "Pause" pill; reads "Resume" with a play glyph while the queue is paused.
fn pause_pill(env: &Env, paused: bool) -> impl IntoElement {
    let (label, glyph, tip, intent) = if paused {
        (
            aulos_core::fl!("converter-resume"),
            Icon::Play,
            aulos_core::fl!("converter-resume-tooltip"),
            Intent::Resume,
        )
    } else {
        (
            aulos_core::fl!("pause"),
            Icon::Pause,
            aulos_core::fl!("converter-pause-tooltip"),
            Intent::Pause,
        )
    };
    Pill::new("converter-pause", label, PillKind::Secondary)
        .icon(glyph)
        .height(28.0)
        .tip(tip)
        .on_click(env.click(intent))
}

/// Whether the chosen format needs an ffmpeg that is missing (or not checked yet).
fn ffmpeg_blocked(config: &Config) -> bool {
    config.convert_format.requires_ffmpeg()
        && convert::ffmpeg::cached(config.convert_options.ffmpeg_path.as_deref())
            .is_none_or(|caps| !caps.is_some_and(|c| c.supports(config.convert_format)))
}

/// The button that starts the queued jobs.
fn start_pill(env: &Env, ready: bool) -> Pill {
    Pill::new(
        "converter-start",
        aulos_core::fl!("convert"),
        PillKind::Primary,
    )
    .icon(Icon::ArrowsLeftRight)
    .enabled(ready)
    .on_click(env.click(Intent::Start))
}

/// Everything a job row draws, copied out of the job so the list closure can own it.
struct RowModel {
    id: JobId,
    glyph: Icon,
    glyph_filled: bool,
    glyph_color: Rgba,
    status_color: Rgba,
    bar_fill: Rgba,
    bg: Rgba,
    border: Rgba,
    frac: f32,
    name: String,
    meta: String,
    status: String,
    action: Icon,
    tip: String,
    intent: Intent,
    menu: Vec<(Icon, String, Intent)>,
    /// Finished jobs can show what happened; whether that panel is open.
    detail: Option<bool>,
}

/// The "FLAC 24/96 → Opus 160" tag of a format with its quality option.
fn format_tag(format: OutputFormat, flac: FlacOptions, lossy: LossyOptions) -> String {
    match format {
        OutputFormat::Opus => format!("Opus {}", lossy.opus_bitrate_kbps),
        OutputFormat::Aac => format!("AAC {}", lossy.aac_bitrate_kbps),
        OutputFormat::Mp3 => format!("MP3 {}", mp3_mode_label(lossy.mp3_mode)),
        OutputFormat::OggVorbis => format!("Vorbis q{}", quality_text(lossy.vorbis_quality)),
        OutputFormat::Flac => match flac.bit_depth {
            FlacBitDepth::Auto => "FLAC".to_owned(),
            depth => format!("FLAC {}", flac_bit_depth_label(depth)),
        },
        other => format_short_label(other),
    }
}

fn quality_text(q: f32) -> String {
    if q.fract() == 0.0 {
        format!("{}", q as i32)
    } else {
        format!("{q}")
    }
}

fn extension_upper(path: &Path) -> String {
    path.extension().and_then(OsStr::to_str).map_or_else(
        || aulos_core::fl!("converter-file-fallback"),
        str::to_uppercase,
    )
}

/// The source's `FLAC 24/96` label, or its upper-cased extension until the probe has reported
/// (or when it failed).
fn source_label(job: &ConvertJob) -> String {
    job.source_info
        .as_ref()
        .map_or_else(|| extension_upper(&job.source), |info| info.label())
}

/// `62% · 00:41 left`, `18% · 3/14` for a CUE rip, `Paused · 62%` while held.
fn running_status(job: &ConvertJob) -> String {
    let percent = job.progress_permille() / 10;
    if job.is_paused() {
        return aulos_core::fl!("converter-paused-percent", percent = percent);
    }
    let total = job.cue_total.load(Ordering::Relaxed);
    if job.kind == JobKind::CueSplit && total > 0 {
        let current = job.cue_track.load(Ordering::Relaxed).max(1);
        return aulos_core::fl!(
            "converter-progress-cue",
            percent = percent,
            current = current,
            total = total
        );
    }
    match job.eta() {
        Some(eta) => aulos_core::fl!(
            "converter-progress-eta",
            percent = percent,
            time = estimate::format_clock(eta)
        ),
        None => format!("{percent}%"),
    }
}

fn row_model(pal: &Palette, config: &Config, job: &ConvertJob, detail_open: bool) -> RowModel {
    let transparent = gpui::rgba(0);
    let fail_ink = if pal.dark {
        lerp_color(pal.danger, gpui::rgb(0xFFFFFF), 0.37)
    } else {
        pal.danger
    };
    let (glyph, glyph_filled, glyph_color, status_color, bar_fill, action) = match &job.state {
        JobState::Done => (
            Icon::CheckCircle,
            true,
            pal.ok,
            pal.text_2,
            pal.ok,
            if IN_BROWSER {
                Icon::X
            } else {
                Icon::FolderOpen
            },
        ),
        JobState::Running if job.is_paused() => (
            Icon::PauseCircle,
            false,
            pal.text_2,
            pal.text_2,
            pal.text_3,
            Icon::X,
        ),
        JobState::Running => (
            Icon::CircleNotch,
            false,
            pal.text_1,
            pal.text_1,
            pal.text_1,
            Icon::X,
        ),
        JobState::Queued => (
            Icon::Clock,
            false,
            pal.text_4,
            pal.text_2,
            transparent,
            Icon::X,
        ),
        JobState::Failed(_) => (
            Icon::WarningCircle,
            true,
            fail_ink,
            fail_ink,
            pal.danger,
            Icon::ArrowClockwise,
        ),
        JobState::Cancelled => (
            Icon::Prohibit,
            false,
            pal.text_3,
            pal.text_3,
            transparent,
            Icon::ArrowClockwise,
        ),
    };
    let (bg, border) = match &job.state {
        JobState::Running => (pal.surface_1, pal.stroke),
        JobState::Failed(_) => (transparent, pal.danger.opacity(0.3)),
        _ => (transparent, transparent),
    };
    let frac = match &job.state {
        JobState::Running => job.progress_permille() as f32 / 1000.0,
        JobState::Done | JobState::Failed(_) => 1.0,
        JobState::Queued | JobState::Cancelled => 0.0,
    };
    let status = match &job.state {
        JobState::Running => running_status(job),
        JobState::Done => {
            let mut status = if job.outputs.is_empty() && job.skipped > 0 {
                aulos_core::fl!("converter-skipped")
            } else {
                job.output_bytes.map_or_else(
                    || aulos_core::fl!("convert-state-done"),
                    |bytes| {
                        aulos_core::fl!("converter-done-size", size = estimate::format_bytes(bytes))
                    },
                )
            };
            if !job.warnings.is_empty() {
                status.push_str(&format!(" · ⚠ {}", job.warnings.len()));
            }
            status
        }
        JobState::Queued => aulos_core::fl!("convert-state-queued"),
        JobState::Failed(reason) => reason.clone(),
        JobState::Cancelled => aulos_core::fl!("convert-state-cancelled"),
    };

    let name = job.source.file_name().map_or_else(
        || job.source.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let settings = job.settings.as_ref();
    let format = settings.map_or(config.convert_format, |s| s.format);
    let flac = settings.map_or(config.flac_options, |s| s.flac_options);
    let lossy = settings.map_or(config.lossy_options, |s| s.lossy_options);
    let rate = format
        .fixed_rate()
        .or(settings.map_or(config.convert_sample_rate, |s| s.target_rate));
    let channels = settings.map_or(config.convert_channels, |s| s.channels);
    let split_cue = settings.map_or(config.convert_split_cue, |s| s.split_cue);
    let target = format_tag(format, flac, lossy);
    let mut meta = match job.kind {
        JobKind::Convert => aulos_core::fl!(
            "converter-meta-convert",
            source = source_label(job),
            target = target.as_str()
        ),
        JobKind::CueSplit if !split_cue => {
            aulos_core::fl!("converter-meta-cue-one-file", target = target.as_str())
        }
        JobKind::CueSplit => {
            let total = job.cue_total.load(Ordering::Relaxed);
            let current = job.cue_track.load(Ordering::Relaxed);
            let known = job.source_info.as_ref().and_then(|i| i.cue_tracks);
            match (
                matches!(job.state, JobState::Running),
                total.max(known.unwrap_or(0)),
            ) {
                (true, total) if total > 0 && current > 0 => aulos_core::fl!(
                    "converter-meta-cue-track",
                    current = current,
                    total = total,
                    target = target.as_str()
                ),
                (_, total) if total > 0 => aulos_core::fl!(
                    "converter-meta-cue-tracks",
                    total = total,
                    target = target.as_str()
                ),
                _ => aulos_core::fl!("converter-meta-cue-split", target = target.as_str()),
            }
        }
    };
    if let Some(hz) = rate {
        meta.push_str(" · ");
        meta.push_str(&aulos_core::fl!("converter-meta-khz", khz = khz(hz)));
    }
    match channels {
        ChannelMode::Source => {}
        ChannelMode::Mono => {
            meta.push_str(" · ");
            meta.push_str(&aulos_core::fl!("converter-meta-mono"));
        }
        ChannelMode::Stereo => {
            meta.push_str(" · ");
            meta.push_str(&aulos_core::fl!("converter-meta-stereo"));
        }
    }

    let job_dir = settings.map_or_else(|| convert::out_dir(config), |s| s.out_dir.clone());
    let (tip, intent) = match &job.state {
        JobState::Done if !IN_BROWSER => (
            aulos_core::fl!("converter-show-in-folder"),
            Intent::OpenDir(job_dir),
        ),
        JobState::Done => (
            aulos_core::fl!("converter-remove-from-list"),
            Intent::Remove(job.id),
        ),
        JobState::Running => (
            aulos_core::fl!("convert-cancel-tooltip"),
            Intent::Cancel(job.id),
        ),
        JobState::Queued => (
            aulos_core::fl!("converter-remove-from-queue"),
            Intent::Remove(job.id),
        ),
        JobState::Failed(_) | JobState::Cancelled => (
            aulos_core::fl!("convert-retry-tooltip"),
            Intent::Retry(job.id),
        ),
    };
    let mut menu = Vec::new();
    match &job.state {
        JobState::Done if !IN_BROWSER => {
            menu.push((Icon::FolderOpen, tip.clone(), intent.clone()));
        }
        JobState::Done => {}
        JobState::Running => menu.push((Icon::X, tip.clone(), intent.clone())),
        JobState::Failed(_) | JobState::Cancelled => {
            menu.push((Icon::ArrowClockwise, tip.clone(), intent.clone()));
        }
        JobState::Queued => {}
    }
    if matches!(job.state, JobState::Done | JobState::Failed(_)) {
        menu.push((
            Icon::Info,
            aulos_core::fl!("converter-details"),
            Intent::Detail(job.id),
        ));
    }
    if !matches!(job.state, JobState::Running) {
        menu.push((
            Icon::Trash,
            aulos_core::fl!("converter-remove-from-list"),
            Intent::Remove(job.id),
        ));
    }

    RowModel {
        id: job.id,
        glyph,
        glyph_filled,
        glyph_color,
        status_color,
        bar_fill,
        bg,
        border,
        frac,
        name,
        meta,
        status,
        action,
        tip,
        intent,
        menu,
        detail: matches!(job.state, JobState::Done | JobState::Failed(_)).then_some(detail_open),
    }
}

fn job_row(env: &Env, row: &RowModel) -> AnyElement {
    let pal = env.pal;
    let app = env.app.clone();
    let menu_rows: Vec<(Icon, String, Intent)> = row.menu.clone();
    let intent = row.intent.clone();
    let body = div()
        .id(("converter-job", row.id))
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .w_full()
        .h(dp(ROW_H))
        .px(dp(11.0))
        .rounded(dp(radius::MD))
        .bg(row.bg)
        .border_1()
        .border_color(row.border)
        .child(icon(row.glyph, 17.0, row.glyph_filled, row.glyph_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(2.0))
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(row.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(font_mono())
                        .text_size(dp(11.0))
                        .text_color(pal.text_2)
                        .child(row.meta.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .w(dp(STATUS_W))
                .flex()
                .flex_col()
                .gap(dp(5.0))
                .child(
                    div()
                        .truncate()
                        .font_family(font_mono())
                        .text_size(dp(11.5))
                        .text_color(row.status_color)
                        .child(row.status.clone()),
                )
                .child(progress_bar(row.frac, 3.0, row.bar_fill, pal.track)),
        )
        .children(row.detail.map(|open| {
            IconButton::new(
                ("converter-job-detail", row.id),
                Icon::Info,
                if open { pal.text } else { pal.text_3 },
                pal.text.opacity(0.07),
            )
            .size(28.0, 15.0)
            .tip(aulos_core::fl!("converter-details"))
            .on_click(env.click(Intent::Detail(row.id)))
        }))
        .child(
            IconButton::new(
                ("converter-job-action", row.id),
                row.action,
                pal.text_2,
                pal.text.opacity(0.07),
            )
            .size(28.0, 15.0)
            .tip(row.tip.clone())
            .on_click({
                let app = app.clone();
                move |_, _, cx| {
                    let intent = intent.clone();
                    app.update(cx, |app, cx| apply(app, intent, cx));
                }
            }),
        );
    if menu_rows.is_empty() {
        return div().h(dp(ROW_H + ROW_GAP)).child(body).into_any_element();
    }
    let menu_rows = Rc::new(menu_rows);
    div()
        .h(dp(ROW_H + ROW_GAP))
        .child(body.on_context_menu(app, move |_, _| {
            let mut menu = Menu::new();
            for (glyph, label, intent) in menu_rows.iter() {
                let intent = intent.clone();
                menu = menu.action(*glyph, label.clone(), move |app, _, cx| {
                    apply(app, intent, cx)
                });
            }
            menu
        }))
        .into_any_element()
}

fn queue(app: &AulosApp, env: &Env) -> Div {
    let pal = env.pal;
    let accent = env.accent;
    let jobs = &app.session.convert.jobs;
    let counts = JobCounts::compute(jobs);
    let active = counts.queued + counts.running > 0;

    let mut summary = aulos_core::fl!("converter-summary", jobs = jobs.len(), done = counts.done);
    if counts.failed > 0 {
        summary.push_str(" · ");
        summary.push_str(&aulos_core::fl!(
            "converter-summary-failed",
            failed = counts.failed
        ));
    }

    let mut head = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_x(dp(8.0))
        .gap_y(dp(6.0))
        .w_full()
        .child(
            div()
                .flex_none()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("converter-queue-title")),
        )
        .child(
            // The buttons go on another line rather than cut it.
            div()
                .flex_none()
                .mr_auto()
                .text_size(dp(13.0))
                .text_color(pal.text_2)
                .child(summary),
        );
    if counts.done + counts.failed > 0 {
        head = head.child(ghost_button(
            env,
            "converter-clear",
            aulos_core::fl!("convert-clear-finished"),
            Intent::ClearFinished,
        ));
    }
    if active {
        head = head.child(
            Pill::new(
                "converter-cancel-all",
                aulos_core::fl!("convert-cancel-all"),
                PillKind::Danger,
            )
            .height(28.0)
            .on_click(env.click(Intent::CancelAll)),
        );
        // While work is queued the header action is Pause/Resume; adding more files stays one
        // click away as an icon.
        head = head
            .child(
                IconButton::new(
                    "converter-add-icon",
                    Icon::Plus,
                    pal.text_1,
                    pal.text.opacity(0.07),
                )
                .size(28.0, 16.0)
                .tip(aulos_core::fl!("convert-add-files"))
                .on_click(env.click(Intent::AddFiles)),
            )
            .when(!IN_BROWSER, |d| {
                d.child(
                    IconButton::new(
                        "converter-add-folder-icon",
                        Icon::FolderOpen,
                        pal.text_1,
                        pal.text.opacity(0.07),
                    )
                    .size(28.0, 16.0)
                    .tip(aulos_core::fl!("convert-add-folder"))
                    .on_click(env.click(Intent::AddFolder)),
                )
            });
        // Nothing to pause until the queue was started.
        let paused = app.session.convert.is_paused();
        if counts.running > 0 || paused {
            head = head.child(pause_pill(env, paused));
        }
    } else {
        // The pair moves to another line together.
        head = head.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .max_w_full()
                .gap(dp(8.0))
                .child(
                    Pill::new(
                        "converter-add",
                        aulos_core::fl!("convert-add-files"),
                        PillKind::Secondary,
                    )
                    .icon(Icon::Plus)
                    .height(28.0)
                    .on_click(env.click(Intent::AddFiles)),
                )
                .when(!IN_BROWSER, |d| {
                    d.child(
                        Pill::new(
                            "converter-add-folder",
                            aulos_core::fl!("convert-add-folder"),
                            PillKind::Secondary,
                        )
                        .icon(Icon::FolderOpen)
                        .height(28.0)
                        .on_click(env.click(Intent::AddFolder)),
                    )
                }),
        );
    }

    let mut col = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(dp(ROW_GAP))
        .p(dp(4.0))
        .rounded(dp(radius::LG))
        .border_1()
        .border_color(gpui::rgba(0))
        .on_drag_over::<ExternalPaths>(move |s, _, _, _| {
            s.border_color(accent.fill.opacity(0.7))
                .bg(accent.fill.opacity(0.05))
        })
        .child(head);

    if jobs.is_empty() {
        return col.child(
            div().flex_1().min_h_0().child(
                EmptyState::new(
                    Icon::ArrowsLeftRight,
                    aulos_core::fl!("converter-empty-title"),
                    aulos_core::fl!("converter-empty-body"),
                )
                .action(
                    Pill::new(
                        "converter-empty-add",
                        aulos_core::fl!("convert-add-files"),
                        PillKind::Primary,
                    )
                    .on_click(env.click(Intent::AddFiles)),
                ),
            ),
        );
    }

    if counts.running > 0 {
        col = col.child(progress_bar(
            convert::overall_progress(jobs),
            3.0,
            accent.fill,
            pal.track,
        ));
    }

    let detail = app.views.converter.detail;
    let panel = detail
        .and_then(|id| jobs.iter().find(|j| j.id == id))
        .map(|job| detail_panel(env, job));
    let env_start = env;
    let env = env.clone();
    // Only the rows in view are formatted: the page repaints ten times a second while the
    // queue runs.
    let list = crate::widgets::uniform_rows(
        "converter-queue",
        jobs.len(),
        &app.views.converter.scroll,
        move |range, _, cx| {
            let app = env.app.read(cx);
            let config = &app.session.config.config;
            range
                .filter_map(|i| app.session.convert.jobs.get(i))
                .map(|job| {
                    let row = row_model(&env.pal, config, job, detail == Some(job.id));
                    job_row(&env, &row)
                })
                .collect::<Vec<_>>()
        },
    );
    // A phone shows the Output pane, and its Convert button, apart from the queue.
    let start = (app.compact() && counts.queued > 0).then(|| {
        div().flex().flex_none().justify_end().child(start_pill(
            env_start,
            !ffmpeg_blocked(&app.session.config.config),
        ))
    });
    col.child(div().flex_1().min_h_0().child(list))
        .children(panel)
        .children(start)
}

// ---------------------------------------------------------------- presets

fn builtin_label(preset: BuiltinPreset) -> String {
    match preset {
        BuiltinPreset::FlacArchive => aulos_core::fl!("converter-preset-flac-archive"),
        BuiltinPreset::FlacCd => aulos_core::fl!("converter-preset-flac-cd"),
        BuiltinPreset::OpusSpeech => aulos_core::fl!("converter-preset-opus-speech"),
        BuiltinPreset::OpusPhone => aulos_core::fl!("converter-preset-opus-phone"),
        BuiltinPreset::OpusMusic => aulos_core::fl!("converter-preset-opus-music"),
        BuiltinPreset::Mp3Portable => aulos_core::fl!("converter-preset-mp3-portable"),
    }
}

fn preset_error_text(error: PresetError) -> String {
    match error {
        PresetError::EmptyName | PresetError::Missing => {
            aulos_core::fl!("converter-preset-empty-name")
        }
        PresetError::NameTaken => aulos_core::fl!("converter-preset-name-taken"),
    }
}

/// Ready-made and saved presets: pick one to apply it, name the current settings to save them.
fn preset_section(app: &AulosApp, env: &Env, name_field: &InputField) -> Div {
    let config = &app.session.config.config;
    let selected = app
        .views
        .converter
        .selected_preset
        .as_ref()
        .filter(|name| config.convert_presets.iter().any(|p| &p.name == *name));
    let mut choices: Vec<Choice> = BuiltinPreset::ALL
        .iter()
        .map(|b| {
            (
                builtin_label(*b),
                false,
                Intent::Preset(PresetPick::Builtin(*b)),
            )
        })
        .collect();
    choices.extend(config.convert_presets.iter().map(|p| {
        (
            p.name.clone(),
            selected == Some(&p.name),
            Intent::Preset(PresetPick::User(p.name.clone())),
        )
    }));
    let value = selected
        .cloned()
        .unwrap_or_else(|| aulos_core::fl!("converter-preset-pick"));
    let pill = |id: &'static str, label: String, intent: Intent, kind: PillKind| {
        Pill::new(id, label, kind)
            .height(28.0)
            .on_click(env.click(intent))
    };
    let submit = {
        let app = env.app.clone();
        move |_: &mut Window, cx: &mut App| {
            app.update(cx, |app, cx| apply(app, Intent::SavePreset, cx));
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(8.0))
        .child(labelled(
            &env.pal,
            aulos_core::fl!("converter-presets"),
            false,
            dropdown(env, "converter-presets", value, true, choices),
        ))
        .child(
            TextField::new(name_field)
                .placeholder(aulos_core::fl!("converter-preset-name"))
                .on_submit(submit),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(dp(8.0))
                .child(pill(
                    "converter-preset-save",
                    aulos_core::fl!("converter-preset-save"),
                    Intent::SavePreset,
                    PillKind::Secondary,
                ))
                .when(selected.is_some(), |d| {
                    d.child(pill(
                        "converter-preset-rename",
                        aulos_core::fl!("converter-preset-rename"),
                        Intent::RenamePreset,
                        PillKind::Secondary,
                    ))
                    .child(pill(
                        "converter-preset-delete",
                        aulos_core::fl!("converter-preset-delete"),
                        Intent::DeletePreset,
                        PillKind::Danger,
                    ))
                }),
        )
}

// ---------------------------------------------------------------- advanced options

fn dither_label(mode: DitherMode) -> String {
    match mode {
        DitherMode::Auto => aulos_core::fl!("converter-dither-auto"),
        DitherMode::Off => aulos_core::fl!("converter-dither-off"),
        DitherMode::On => aulos_core::fl!("converter-dither-on"),
    }
}

fn cover_label(mode: CoverMode) -> String {
    match mode {
        CoverMode::Front => aulos_core::fl!("converter-cover-front"),
        CoverMode::All => aulos_core::fl!("converter-cover-all"),
        CoverMode::None => aulos_core::fl!("converter-cover-none"),
    }
}

fn dsd_rate_label(hz: u32) -> String {
    aulos_core::fl!("converter-meta-khz", khz = khz(hz))
}

fn lufs_label(lufs: i32) -> String {
    aulos_core::fl!("converter-lufs", value = lufs)
}

/// Dither, DSD rate, loudness target, limiter, cover art, gapless and the ffmpeg program: folded
/// away until asked for.
fn advanced_section(app: &AulosApp, env: &Env, config: &Config, ffmpeg: &InputField) -> Div {
    let open = app.views.converter.advanced;
    let o = &config.convert_options;
    let line = || div().flex().flex_row().gap(dp(10.0)).w_full();
    let mut section = div().flex().flex_col().gap(dp(14.0)).child(
        div().flex().child(
            Pill::new(
                "converter-advanced",
                aulos_core::fl!("converter-advanced"),
                PillKind::Ghost,
            )
            .icon(if open { Icon::CaretUp } else { Icon::CaretDown })
            .height(28.0)
            .on_click(env.click(Intent::Advanced)),
        ),
    );
    if !open {
        return section;
    }
    section = section
        .child(
            line()
                .child(option_dropdown(
                    env,
                    "converter-dither",
                    aulos_core::fl!("converter-dither"),
                    o.dither,
                    &[DitherMode::Auto, DitherMode::Off, DitherMode::On],
                    dither_label,
                    Intent::Dither,
                ))
                .child(option_dropdown(
                    env,
                    "converter-dsd-rate",
                    aulos_core::fl!("converter-dsd-rate"),
                    o.dsd_rate,
                    &[44_100, 88_200, 176_400, 352_800],
                    dsd_rate_label,
                    Intent::DsdRate,
                )),
        )
        .child(
            line()
                .child(option_dropdown(
                    env,
                    "converter-cover",
                    aulos_core::fl!("converter-cover"),
                    o.cover,
                    &[CoverMode::Front, CoverMode::All, CoverMode::None],
                    cover_label,
                    Intent::Cover,
                ))
                .child(option_dropdown(
                    env,
                    "converter-target-loudness",
                    aulos_core::fl!("converter-target-loudness"),
                    o.target_lufs.round() as i32,
                    &[-23, -18, -16, -14],
                    lufs_label,
                    Intent::TargetLufs,
                )),
        )
        .child(switch_row(
            env,
            "converter-limiter",
            aulos_core::fl!("converter-limiter"),
            aulos_core::fl!("converter-limiter-hint"),
            o.limiter,
            Intent::Limiter,
        ))
        .child(switch_row(
            env,
            "converter-gapless",
            aulos_core::fl!("converter-gapless"),
            aulos_core::fl!("converter-gapless-hint"),
            o.gapless,
            Intent::Gapless,
        ));
    if convert::ffmpeg::SUPPORTED {
        section = section.child(ffmpeg_section(env, config, ffmpeg));
    }
    section
}

/// Where the ffmpeg program is, with what was found there.
fn ffmpeg_section(env: &Env, config: &Config, field: &InputField) -> Div {
    let pal = env.pal;
    let status = match convert::ffmpeg::cached(config.convert_options.ffmpeg_path.as_deref()) {
        None => (pal.text_2, aulos_core::fl!("converter-checking-ffmpeg")),
        Some(Some(caps)) => (
            pal.text_2,
            aulos_core::fl!("converter-ffmpeg-found", version = caps.version),
        ),
        Some(None) => (pal.warn, aulos_core::fl!("converter-ffmpeg-not-found")),
    };
    let row = div().flex().flex_row().items_center().gap(dp(8.0));
    let browse = {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Some(
                Pill::new(
                    "converter-ffmpeg-browse",
                    aulos_core::fl!("converter-ffmpeg-browse"),
                    PillKind::Secondary,
                )
                .height(28.0)
                .on_click(env.click(Intent::PickFfmpeg)),
            )
        }
        #[cfg(target_arch = "wasm32")]
        {
            None::<Pill>
        }
    };
    div()
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(field_label(
            &pal,
            aulos_core::fl!("converter-ffmpeg-path"),
            false,
        ))
        .child(
            row.child(
                div().flex_1().min_w_0().child(
                    TextField::new(field)
                        .placeholder(aulos_core::fl!("converter-ffmpeg-auto"))
                        .on_submit(|window, cx| window.blur(cx)),
                ),
            )
            .children(browse),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(dp(11.0))
                        .text_color(status.0)
                        .child(status.1),
                )
                .child(
                    Pill::new(
                        "converter-ffmpeg-recheck",
                        aulos_core::fl!("converter-ffmpeg-recheck"),
                        PillKind::Ghost,
                    )
                    .height(28.0)
                    .on_click(env.click(Intent::RecheckFfmpeg)),
                ),
        )
}

// ---------------------------------------------------------------- job details

/// How a finished job ended, as text: what the Copy button puts on the clipboard.
fn report_text(job: &ConvertJob) -> String {
    let mut out = job.source.display().to_string();
    if let JobState::Failed(reason) = &job.state {
        out.push_str(&format!(
            "\n{}: {reason}",
            aulos_core::fl!("converter-details-error")
        ));
    }
    if let Some(detail) = job.error_detail.as_deref().filter(|d| !d.is_empty()) {
        out.push_str(&format!("\n{detail}"));
    }
    if !job.warnings.is_empty() {
        out.push_str(&format!(
            "\n{}:",
            aulos_core::fl!("converter-details-warnings")
        ));
        for warning in &job.warnings {
            out.push_str(&format!("\n- {}", warning.message()));
        }
    }
    if job.skipped > 0 {
        out.push_str(&format!(
            "\n{}",
            aulos_core::fl!("converter-details-skipped", count = job.skipped)
        ));
    }
    if !job.outputs.is_empty() {
        out.push_str(&format!(
            "\n{}:",
            aulos_core::fl!("converter-details-outputs")
        ));
        for path in &job.outputs {
            out.push_str(&format!("\n- {}", path.display()));
        }
    }
    out
}

/// Most files listed in the details before "and N more".
const DETAIL_FILES: usize = 20;

/// The error, warnings and files of one finished job, under the queue.
fn detail_panel(env: &Env, job: &ConvertJob) -> Div {
    let pal = env.pal;
    let name = job.source.file_name().map_or_else(
        || job.source.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let heading = |text: String| {
        div()
            .text_size(dp(12.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text_2)
            .child(text)
    };
    let mono = |text: String, color: Rgba| {
        div()
            .font_family(font_mono())
            .text_size(dp(11.5))
            .text_color(color)
            .child(text)
    };
    let mut body = div()
        .id("converter-detail-body")
        .flex()
        .flex_col()
        .gap(dp(8.0))
        .max_h(dp(220.0))
        .overflow_y_scroll();
    let mut empty = true;
    if let JobState::Failed(reason) = &job.state {
        empty = false;
        let text = job
            .error_detail
            .as_deref()
            .filter(|d| !d.is_empty() && d != reason)
            .map_or_else(|| reason.clone(), |d| format!("{reason}\n{d}"));
        body = body
            .child(heading(aulos_core::fl!("converter-details-error")))
            .child(mono(text, pal.danger));
    }
    if !job.warnings.is_empty() {
        empty = false;
        body = body.child(heading(aulos_core::fl!("converter-details-warnings")));
        for warning in &job.warnings {
            body = body.child(
                div()
                    .text_size(dp(12.0))
                    .text_color(pal.warn)
                    .child(warning.message()),
            );
        }
    }
    if job.skipped > 0 {
        empty = false;
        body = body.child(
            div()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(aulos_core::fl!(
                    "converter-details-skipped",
                    count = job.skipped
                )),
        );
    }
    if !job.outputs.is_empty() {
        empty = false;
        body = body.child(heading(aulos_core::fl!("converter-details-outputs")));
        for (i, path) in job.outputs.iter().take(DETAIL_FILES).enumerate() {
            let open = path.parent().map(Path::to_path_buf);
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(dp(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(mono(path.display().to_string(), pal.text_1)),
                    )
                    .when_some(open.filter(|_| !IN_BROWSER), |d, dir| {
                        d.child(
                            IconButton::new(
                                ("converter-detail-open", i as u64),
                                Icon::FolderOpen,
                                pal.text_2,
                                pal.text.opacity(0.07),
                            )
                            .size(24.0, 14.0)
                            .tip(aulos_core::fl!("converter-show-in-folder"))
                            .on_click(env.click(Intent::OpenDir(dir))),
                        )
                    }),
            );
        }
        if job.outputs.len() > DETAIL_FILES {
            let more = job.outputs.len() - DETAIL_FILES;
            body = body.child(mono(
                aulos_core::fl!("converter-details-more", count = more),
                pal.text_3,
            ));
        }
    }
    if empty {
        body = body.child(
            div()
                .text_size(dp(12.0))
                .text_color(pal.text_3)
                .child(aulos_core::fl!("converter-details-nothing")),
        );
    }
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(dp(8.0))
        .p(dp(12.0))
        .rounded(dp(radius::MD))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(name),
                )
                .child(
                    Pill::new(
                        "converter-detail-copy",
                        aulos_core::fl!("converter-details-copy"),
                        PillKind::Secondary,
                    )
                    .height(26.0)
                    .on_click(env.click(Intent::CopyReport(job.id))),
                )
                .child(
                    IconButton::new(
                        "converter-detail-close",
                        Icon::X,
                        pal.text_2,
                        pal.text.opacity(0.07),
                    )
                    .size(26.0, 14.0)
                    .tip(aulos_core::fl!("converter-details-close"))
                    .on_click(env.click(Intent::Detail(job.id))),
                ),
        )
        .child(body)
}

// ---------------------------------------------------------------- output card

fn field_label(pal: &Palette, text: String, dim: bool) -> Div {
    div()
        .text_size(dp(12.0))
        .text_color(if dim {
            pal.text_2.opacity(0.38)
        } else {
            pal.text_2
        })
        .child(text)
}

/// A labelled column of the settings grid. The control sits at the bottom, so the controls of a
/// row line up when one label wraps (long translations: "Frequenza di campionamento").
fn labelled(pal: &Palette, label: String, dim: bool, control: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_between()
        .gap(dp(6.0))
        .child(field_label(pal, label, dim))
        .child(control)
}

/// One option of a [`dropdown`]: its label, whether it is current and what picking it does.
type Choice = (String, bool, Intent);

/// A 32 dp dropdown field showing `value`; a click opens a menu under it.
fn dropdown(
    env: &Env,
    id: &'static str,
    value: String,
    enabled: bool,
    choices: Vec<Choice>,
) -> impl IntoElement {
    let pal = env.pal;
    let probe = AnchorProbe::new();
    let app = env.app.clone();
    let opacity = if enabled { 1.0 } else { 0.38 };
    let has_menu = enabled && !choices.is_empty();
    let name = value.clone();
    let field = div()
        .id(id)
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(dp(32.0))
        .pl(dp(10.0))
        .pr(dp(8.0))
        .gap(dp(6.0))
        .rounded(dp(radius::SM))
        .bg(pal.bg)
        .border_1()
        .border_color(pal.input_bd.opacity(opacity))
        .text_size(dp(13.0))
        .text_color(pal.text.opacity(opacity))
        .child(probe.element())
        .child(div().flex_1().min_w_0().truncate().child(value))
        .children(has_menu.then(|| icon(Icon::CaretDown, 11.0, false, pal.text_3)));
    if !has_menu {
        return field;
    }
    field
        .control(&pal, Role::ComboBox)
        .aria_label(name)
        .cursor_pointer()
        .hover_style(move |s| s.border_color(pal.stroke_strong))
        .on_click(move |_, window, cx| {
            let bounds = probe.bounds();
            let width = (bounds.size.width / window.rem_size()) * 16.0;
            let choices: Vec<Choice> = choices.clone();
            app.update(cx, |app, cx| {
                let mut menu = Menu::new().width(width);
                for (label, current, intent) in choices {
                    menu = menu.item(
                        MenuItem::new(None, label)
                            .checked(current)
                            .on_select(move |app, _, cx| apply(app, intent, cx)),
                    );
                }
                app.open_menu(menu, MenuAnchor::Below(bounds), window, cx);
            });
        })
}

/// A title + description on the left and an on/off switch on the right.
fn switch_row(
    env: &Env,
    id: &'static str,
    title: String,
    desc: String,
    value: bool,
    intent: fn(bool) -> Intent,
) -> Div {
    let pal = env.pal;
    let app = env.app.clone();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .min_h(dp(36.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(1.0))
                .child(
                    div()
                        .truncate()
                        .text_size(dp(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(dp(12.0))
                        .text_color(pal.text_2)
                        .child(desc),
                ),
        )
        .child(Toggle::new(id, value).on_change(move |on, _, cx| {
            app.update(cx, |app, cx| apply(app, intent(on), cx));
        }))
}

/// "Live at Harbour Hall.cue · 14 tracks found" for the first CUE sheet in the queue, or a hint
/// when there is none.
fn cue_summary(jobs: &[ConvertJob]) -> String {
    let Some(job) = jobs
        .iter()
        .find(|j| j.kind == JobKind::CueSplit && j.state.is_active())
    else {
        return aulos_core::fl!("converter-cue-hint");
    };
    let name = job
        .source
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match job.source_info.as_ref().and_then(|i| i.cue_tracks) {
        Some(n) => aulos_core::fl!("converter-cue-found", name = name.as_str(), count = n),
        None => name,
    }
}

fn channels_label(mode: ChannelMode) -> String {
    match mode {
        ChannelMode::Source => aulos_core::fl!("converter-channels-keep"),
        ChannelMode::Mono => aulos_core::fl!("converter-channels-mono"),
        ChannelMode::Stereo => aulos_core::fl!("converter-channels-stereo"),
    }
}

fn format_section(env: &Env, current: OutputFormat) -> Div {
    let pal = env.pal;
    let mut track = div()
        .flex()
        .flex_row()
        .gap(dp(2.0))
        .w_full()
        .h(dp(34.0))
        .p(dp(4.0))
        .rounded(dp(radius::MD))
        .bg(pal.bg)
        .border_1()
        .border_color(pal.stroke);
    let main = MAIN_FORMATS
        .iter()
        .filter(|(format, _)| format.is_available());
    for (i, (format, label)) in main.enumerate() {
        let selected = *format == current;
        let cell = div()
            .id(("converter-format", i))
            .control(&pal, Role::RadioButton)
            .aria_label(*label)
            .aria_selected(selected)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(dp(5.0))
            .text_size(dp(13.0))
            .cursor_pointer()
            .child(*label)
            .on_click(env.click(Intent::Format(*format)));
        track = track.child(if selected {
            cell.bg(pal.text)
                .text_color(pal.bg)
                .font_weight(FontWeight::SEMIBOLD)
        } else {
            cell.text_color(pal.text_1)
                .font_weight(FontWeight::MEDIUM)
                .hover_style(move |s| s.bg(pal.hover))
        });
    }

    let other = OTHER_FORMATS.iter().position(|f| *f == current);
    let value = other.map_or_else(
        || aulos_core::fl!("converter-more-formats"),
        |i| format_short_label(OTHER_FORMATS[i]),
    );
    let choices: Vec<Choice> = OTHER_FORMATS
        .iter()
        .filter(|f| f.is_available())
        .map(|f| (format_short_label(*f), *f == current, Intent::Format(*f)))
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(field_label(&pal, aulos_core::fl!("convert-format"), false))
        .child(track)
        .child(dropdown(
            env,
            "converter-more-formats",
            value,
            true,
            choices,
        ))
}

/// The format-specific quality control: FLAC compression, MP3 mode, AAC/Opus bitrate, Vorbis
/// quality; lossless PCM-style formats have none.
fn quality_cell(env: &Env, config: &Config) -> Div {
    let pal = env.pal;
    let (flac, lossy) = (config.flac_options, config.lossy_options);
    match config.convert_format {
        OutputFormat::Flac => {
            let value = aulos_core::fl!(
                "converter-compression-level",
                level = flac.compression_level
            );
            let choices: Vec<Choice> = FLAC_COMPRESSION_OPTIONS
                .iter()
                .map(|&level| {
                    (
                        aulos_core::fl!("converter-compression-level", level = level),
                        level == flac.compression_level,
                        Intent::FlacCompression(level),
                    )
                })
                .collect();
            labelled(
                &pal,
                aulos_core::fl!("converter-compression"),
                false,
                dropdown(env, "converter-quality", value, true, choices),
            )
        }
        OutputFormat::Mp3 => {
            let choices: Vec<Choice> = MP3_MODE_OPTIONS
                .iter()
                .map(|m| {
                    (
                        mp3_mode_label(*m),
                        *m == lossy.mp3_mode,
                        Intent::Mp3Mode(*m),
                    )
                })
                .collect();
            labelled(
                &pal,
                aulos_core::fl!("convert-mp3-mode"),
                false,
                dropdown(
                    env,
                    "converter-quality",
                    mp3_mode_label(lossy.mp3_mode),
                    true,
                    choices,
                ),
            )
        }
        format @ (OutputFormat::Aac | OutputFormat::Opus) => {
            let current = if format == OutputFormat::Aac {
                lossy.aac_bitrate_kbps
            } else {
                lossy.opus_bitrate_kbps
            };
            let options: &[u32] = if format == OutputFormat::Aac {
                &BITRATE_KBPS_OPTIONS
            } else {
                &OPUS_BITRATE_KBPS_OPTIONS
            };
            let choices: Vec<Choice> = options
                .iter()
                .map(|b| (bitrate_kbps_label(*b), *b == current, Intent::Bitrate(*b)))
                .collect();
            labelled(
                &pal,
                aulos_core::fl!("convert-bitrate"),
                false,
                dropdown(
                    env,
                    "converter-quality",
                    bitrate_kbps_label(current),
                    true,
                    choices,
                ),
            )
        }
        OutputFormat::OggVorbis => {
            let value = aulos_core::fl!(
                "converter-quality-value",
                q = quality_text(lossy.vorbis_quality)
            );
            let choices: Vec<Choice> = VORBIS_QUALITY_OPTIONS
                .iter()
                .map(|q| {
                    (
                        aulos_core::fl!("converter-quality-value", q = quality_text(*q)),
                        (*q - lossy.vorbis_quality).abs() < 0.01,
                        Intent::VorbisQuality(*q),
                    )
                })
                .collect();
            labelled(
                &pal,
                aulos_core::fl!("convert-vorbis-quality"),
                false,
                dropdown(env, "converter-quality", value, true, choices),
            )
        }
        OutputFormat::Wav16
        | OutputFormat::Wav24
        | OutputFormat::Wav32Float
        | OutputFormat::Aiff16
        | OutputFormat::Aiff24
        | OutputFormat::Alac => labelled(
            &pal,
            aulos_core::fl!("convert-mp3-mode"),
            true,
            dropdown(
                env,
                "converter-quality",
                aulos_core::fl!("converter-lossless"),
                false,
                Vec::new(),
            ),
        ),
    }
}

fn settings_grid(env: &Env, config: &Config) -> Div {
    let pal = env.pal;
    let format = config.convert_format;
    let flac = config.flac_options;

    let rate_choices: Vec<Choice> = SAMPLE_RATE_OPTIONS
        .iter()
        .map(|r| {
            (
                rate_label(*r),
                *r == config.convert_sample_rate,
                Intent::Rate(*r),
            )
        })
        .collect();
    // Opus is always 48 kHz: shown, not chosen.
    let fixed_rate = format.fixed_rate();
    let rate = labelled(
        &pal,
        aulos_core::fl!("convert-sample-rate"),
        fixed_rate.is_some(),
        dropdown(
            env,
            "converter-rate",
            rate_label(fixed_rate.or(config.convert_sample_rate)),
            fixed_rate.is_none(),
            rate_choices,
        ),
    );

    let depth_enabled = format == OutputFormat::Flac;
    let depth_value = if depth_enabled {
        flac_bit_depth_label(flac.bit_depth)
    } else {
        aulos_core::fl!("converter-depth-na", format = format_short_label(format))
    };
    let depth_choices: Vec<Choice> = FLAC_BIT_DEPTH_OPTIONS
        .iter()
        .map(|d| {
            (
                flac_bit_depth_label(*d),
                *d == flac.bit_depth,
                Intent::FlacDepth(*d),
            )
        })
        .collect();
    let depth = labelled(
        &pal,
        aulos_core::fl!("convert-flac-bitdepth"),
        !depth_enabled,
        dropdown(
            env,
            "converter-depth",
            depth_value,
            depth_enabled,
            depth_choices,
        ),
    );

    let channel_choices: Vec<Choice> = ChannelMode::ALL
        .iter()
        .map(|c| {
            (
                channels_label(*c),
                *c == config.convert_channels,
                Intent::Channels(*c),
            )
        })
        .collect();
    let channels = labelled(
        &pal,
        aulos_core::fl!("converter-channels"),
        false,
        dropdown(
            env,
            "converter-channels",
            channels_label(config.convert_channels),
            true,
            channel_choices,
        ),
    );

    let line = || div().flex().flex_row().gap(dp(10.0)).w_full();
    div()
        .flex()
        .flex_col()
        .gap(dp(14.0))
        .child(line().child(quality_cell(env, config)).child(rate))
        .child(line().child(depth).child(channels))
}

/// A labelled dropdown over every value of a converter option.
fn option_dropdown<T: Copy + PartialEq>(
    env: &Env,
    id: &'static str,
    label: String,
    current: T,
    all: &[T],
    text: fn(T) -> String,
    intent: fn(T) -> Intent,
) -> Div {
    let choices: Vec<Choice> = all
        .iter()
        .map(|v| (text(*v), *v == current, intent(*v)))
        .collect();
    labelled(
        &env.pal,
        label,
        false,
        dropdown(env, id, text(current), true, choices),
    )
}

fn existing_label(policy: ExistingPolicy) -> String {
    match policy {
        ExistingPolicy::Rename => aulos_core::fl!("converter-existing-rename"),
        ExistingPolicy::Skip => aulos_core::fl!("converter-existing-skip"),
        ExistingPolicy::Overwrite => aulos_core::fl!("converter-existing-overwrite"),
    }
}

fn resampler_label(q: ResamplerSetting) -> String {
    match q {
        ResamplerSetting::Fast => aulos_core::fl!("converter-resampler-fast"),
        ResamplerSetting::Balanced => aulos_core::fl!("converter-resampler-balanced"),
        ResamplerSetting::Best => aulos_core::fl!("converter-resampler-best"),
    }
}

fn gain_label(mode: GainMode) -> String {
    match mode {
        GainMode::Keep => aulos_core::fl!("converter-gain-keep"),
        GainMode::Apply => aulos_core::fl!("converter-gain-apply"),
        GainMode::Scan => aulos_core::fl!("converter-gain-scan"),
        GainMode::Normalize => aulos_core::fl!("converter-gain-normalize"),
    }
}

fn pregap_label(mode: PregapMode) -> String {
    match mode {
        PregapMode::Append => aulos_core::fl!("converter-pregap-append"),
        PregapMode::Prepend => aulos_core::fl!("converter-pregap-prepend"),
        PregapMode::Discard => aulos_core::fl!("converter-pregap-discard"),
    }
}

/// What happens to existing files, resampling quality, loudness, CUE gaps and how strictly
/// damaged sources are treated.
fn options_section(env: &Env, config: &Config) -> Div {
    let o = &config.convert_options;
    let line = || div().flex().flex_row().gap(dp(10.0)).w_full();
    div()
        .flex()
        .flex_col()
        .gap(dp(14.0))
        .child(
            line()
                .child(option_dropdown(
                    env,
                    "converter-existing",
                    aulos_core::fl!("converter-existing"),
                    o.existing,
                    &[
                        ExistingPolicy::Rename,
                        ExistingPolicy::Skip,
                        ExistingPolicy::Overwrite,
                    ],
                    existing_label,
                    Intent::Existing,
                ))
                .child(option_dropdown(
                    env,
                    "converter-resampler",
                    aulos_core::fl!("converter-resampler"),
                    o.resampler,
                    &[
                        ResamplerSetting::Fast,
                        ResamplerSetting::Balanced,
                        ResamplerSetting::Best,
                    ],
                    resampler_label,
                    Intent::Resampler,
                )),
        )
        .child(
            line()
                .child(option_dropdown(
                    env,
                    "converter-gain",
                    aulos_core::fl!("converter-gain"),
                    o.gain,
                    &[
                        GainMode::Keep,
                        GainMode::Apply,
                        GainMode::Scan,
                        GainMode::Normalize,
                    ],
                    gain_label,
                    Intent::Gain,
                ))
                .child(option_dropdown(
                    env,
                    "converter-pregap",
                    aulos_core::fl!("converter-pregap"),
                    o.pregap,
                    &[PregapMode::Append, PregapMode::Prepend, PregapMode::Discard],
                    pregap_label,
                    Intent::Pregap,
                )),
        )
        .child(switch_row(
            env,
            "converter-strict",
            aulos_core::fl!("converter-strict"),
            aulos_core::fl!("converter-strict-hint"),
            o.strict,
            Intent::Strict,
        ))
}

/// The file name pattern field (committed on Enter / focus loss) with a token reminder.
fn pattern_section(env: &Env, field: &InputField) -> Div {
    let pal = env.pal;
    div()
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(field_label(
            &pal,
            aulos_core::fl!("converter-pattern-label"),
            false,
        ))
        .child(
            TextField::new(field)
                .placeholder(naming::DEFAULT_PATTERN)
                .on_submit(|window, cx| window.blur(cx)),
        )
        .child(
            div()
                .text_size(dp(11.0))
                .text_color(pal.text_3)
                .child(aulos_core::fl!(
                    "converter-pattern-hint",
                    tokens = "{artist} {album_artist} {album} {title} {track:02} {disc} {year} {genre} {filename}"
                )),
        )
}

/// Where finished files go, as shown on the page: the output folder, or in the browser the picked
/// folder's name or the downloads.
#[cfg(not(target_arch = "wasm32"))]
fn output_label(config: &Config) -> String {
    convert::out_dir(config).display().to_string()
}

#[cfg(target_arch = "wasm32")]
fn output_label(_config: &Config) -> String {
    aulos_core::web_fs::output_folder_name()
        .unwrap_or_else(|| aulos_core::fl!("converter-web-downloads"))
}

fn folder_section(env: &Env, config: &Config) -> Div {
    let pal = env.pal;
    let dir = convert::out_dir(config);
    // A zero-width space after each separator lets a long path wrap.
    let shown = output_label(config).replace('/', "/\u{200B}");
    // The browser writes into a folder only where it has a folder picker, and has no file
    // manager to open.
    #[cfg(target_arch = "wasm32")]
    let can_change = aulos_core::web_fs::can_pick_output_folder();
    #[cfg(not(target_arch = "wasm32"))]
    let can_change = true;
    div()
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(field_label(
            &pal,
            aulos_core::fl!("converter-output-folder"),
            false,
        ))
        .child(
            div()
                .w_full()
                .min_h(dp(32.0))
                .flex()
                .items_center()
                .px(dp(10.0))
                .py(dp(6.0))
                .rounded(dp(radius::SM))
                .bg(pal.bg)
                .border_1()
                .border_color(pal.input_bd)
                .child(
                    div()
                        .min_w_0()
                        .w_full()
                        .font_family(font_mono())
                        .text_size(dp(11.5))
                        .text_color(pal.text)
                        .child(shown),
                ),
        )
        .when(IN_BROWSER, |d| {
            d.child(
                div()
                    .text_size(dp(11.0))
                    .text_color(pal.text_3)
                    .child(aulos_core::fl!("converter-web-output-hint")),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(dp(8.0))
                .when(can_change, |d| {
                    d.child(
                        Pill::new(
                            "converter-change-dir",
                            aulos_core::fl!("convert-dir-change"),
                            PillKind::Secondary,
                        )
                        .icon(Icon::PencilSimple)
                        .height(28.0)
                        .on_click(env.click(Intent::ChangeDir)),
                    )
                })
                .when(!IN_BROWSER, |d| {
                    d.child(
                        Pill::new(
                            "converter-open-dir",
                            aulos_core::fl!("converter-open"),
                            PillKind::Ghost,
                        )
                        .icon(Icon::FolderOpen)
                        .height(28.0)
                        .on_click(env.click(Intent::OpenDir(dir))),
                    )
                }),
        )
}

fn output_card(app: &AulosApp, env: &Env, fields: &Fields, full: bool) -> Div {
    let pal = env.pal;
    let config = &app.session.config.config;
    let jobs = &app.session.convert.jobs;

    let content = div()
        .id("converter-output")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(dp(14.0))
        .child(
            div()
                .text_size(dp(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(aulos_core::fl!("convert-output-section")),
        )
        .child(preset_section(app, env, &fields.preset))
        .child(format_section(env, config.convert_format))
        .child(settings_grid(env, config))
        .child(pattern_section(env, &fields.pattern))
        .child(options_section(env, config))
        .child(switch_row(
            env,
            "converter-split-cue",
            aulos_core::fl!("converter-split-cue"),
            cue_summary(jobs),
            config.convert_split_cue,
            Intent::SplitCue,
        ))
        // The browser cannot read or write tags (see `aulos_core::convert::pipeline`).
        .when(!IN_BROWSER, |d| {
            d.child(switch_row(
                env,
                "converter-copy-tags",
                aulos_core::fl!("converter-copy-tags"),
                aulos_core::fl!("converter-copy-tags-hint"),
                config.convert_copy_tags,
                Intent::CopyTags,
            ))
        })
        .child(advanced_section(app, env, config, &fields.ffmpeg))
        .child(folder_section(env, config));

    let counts = JobCounts::compute(jobs);
    let ready = counts.queued > 0 && !ffmpeg_blocked(config);
    let summary = if counts.queued == 0 {
        aulos_core::fl!("converter-nothing-queued")
    } else {
        let files = aulos_core::fl!("converter-queued-files", count = counts.queued);
        let target = Target {
            format: config.convert_format,
            target_rate: config.convert_sample_rate,
            channels: config.convert_channels,
            flac: config.flac_options,
            lossy: config.lossy_options,
        };
        let queued = jobs
            .iter()
            .filter(|j| j.state == JobState::Queued)
            .filter_map(|j| j.source_info.as_ref());
        match estimate::queue_estimate(queued, target) {
            Some(est) => aulos_core::fl!(
                "converter-queue-estimate",
                files = files.as_str(),
                from = estimate::format_bytes(est.source_bytes),
                to = estimate::format_bytes(est.output_bytes)
            ),
            None => aulos_core::fl!(
                "converter-queue-target",
                files = files.as_str(),
                target = format_tag(
                    config.convert_format,
                    config.flac_options,
                    config.lossy_options
                )
            ),
        }
    };
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(10.0))
        .min_h(dp(34.0))
        .flex_none()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(dp(12.0))
                .text_color(pal.text_2)
                .child(summary),
        )
        .child(start_pill(env, ready));

    let card = div()
        .flex_none()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(dp(14.0))
        .p(dp(16.0))
        .rounded(dp(radius::LG))
        .bg(pal.surface_1)
        .border_1()
        .border_color(pal.stroke)
        .child(content)
        .child(footer);
    if full { card.flex_1().min_w_0() } else { card }
}

// ---------------------------------------------------------------- intents

fn apply(app: &mut AulosApp, intent: Intent, cx: &mut Context<AulosApp>) {
    match intent {
        #[cfg(target_arch = "wasm32")]
        Intent::AddFiles => {
            cx.spawn(async move |this, cx| {
                let picked = aulos_core::convert::web::pick_sources().await;
                this.update(cx, |app, cx| match picked {
                    Ok(picked) => {
                        if picked.too_large > 0 {
                            app.toast_error(
                                aulos_core::fl!(
                                    "converter-web-too-large",
                                    count = picked.too_large
                                ),
                                cx,
                            );
                        }
                        if !picked.paths.is_empty() {
                            let probes = app.session.convert.enqueue(picked.paths);
                            app.run(probes, cx);
                        }
                    }
                    Err(reason) => app.toast_error(reason, cx),
                })
                .ok();
            })
            .detach();
        }
        #[cfg(target_arch = "wasm32")]
        Intent::ChangeDir => {
            cx.spawn(async move |this, cx| {
                let picked = aulos_core::web_fs::pick_output_folder().await;
                this.update(cx, |app, cx| match picked {
                    Ok(_) => cx.notify(),
                    Err(reason) => app.toast_error(reason, cx),
                })
                .ok();
            })
            .detach();
        }
        #[cfg(not(target_arch = "wasm32"))]
        Intent::AddFiles => {
            let filter = Filter::new(
                aulos_core::fl!("converter-filter-name"),
                playcore::format::SUPPORTED_EXTENSIONS
                    .iter()
                    .chain(convert::source::EXTRA_EXTENSIONS.iter())
                    .copied(),
            );
            app.pick_files(
                aulos_core::fl!("converter-pick-files-title"),
                Some(filter),
                cx,
                |app, files, cx| {
                    let probes = app.session.convert.enqueue(files);
                    app.run(probes, cx);
                },
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        Intent::ChangeDir => {
            app.pick_folder(
                aulos_core::fl!("converter-pick-folder-title"),
                cx,
                |app, dir, cx| set_config(app, cx, |c| c.convert_out_dir = Some(dir)),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        Intent::AddFolder => {
            app.pick_folder(
                aulos_core::fl!("converter-pick-source-folder-title"),
                cx,
                |_, dir, cx| enqueue_paths(vec![dir], cx),
            );
        }
        #[cfg(target_arch = "wasm32")]
        Intent::AddFolder => {}
        Intent::Existing(policy) => set_config(app, cx, |c| c.convert_options.existing = policy),
        Intent::Resampler(q) => set_config(app, cx, |c| c.convert_options.resampler = q),
        Intent::Gain(mode) => set_config(app, cx, |c| c.convert_options.gain = mode),
        Intent::Pregap(mode) => set_config(app, cx, |c| c.convert_options.pregap = mode),
        Intent::Strict(on) => set_config(app, cx, |c| c.convert_options.strict = on),
        Intent::OpenDir(dir) => {
            if let Err(error) = aulos_core::desktop::browser::open_path(&dir) {
                app.toast_error(error, cx);
            }
        }
        Intent::Format(format) => set_config(app, cx, |c| c.convert_format = format),
        Intent::Rate(rate) => set_config(app, cx, |c| c.convert_sample_rate = rate),
        Intent::Channels(mode) => set_config(app, cx, |c| c.convert_channels = mode),
        Intent::Pattern(pattern) => {
            // An emptied field goes back to the default instead of naming every file after its
            // source.
            let pattern = pattern.trim();
            let pattern = if pattern.is_empty() {
                naming::DEFAULT_PATTERN
            } else {
                pattern
            };
            set_config(app, cx, |c| c.convert_name_pattern = pattern.to_owned());
        }
        Intent::SplitCue(on) => set_config(app, cx, |c| c.convert_split_cue = on),
        Intent::CopyTags(on) => set_config(app, cx, |c| c.convert_copy_tags = on),
        Intent::Pause => {
            app.session.convert.pause();
            cx.notify();
        }
        Intent::Resume => {
            let effect = app.session.convert.resume();
            app.run(effect, cx);
        }
        Intent::FlacCompression(level) => {
            set_config(app, cx, |c| c.flac_options.compression_level = level);
        }
        Intent::FlacDepth(depth) => set_config(app, cx, |c| c.flac_options.bit_depth = depth),
        Intent::Mp3Mode(mode) => set_config(app, cx, |c| c.lossy_options.mp3_mode = mode),
        Intent::Bitrate(kbps) => set_config(app, cx, |c| match c.convert_format {
            OutputFormat::Aac => c.lossy_options.aac_bitrate_kbps = kbps,
            _ => c.lossy_options.opus_bitrate_kbps = kbps,
        }),
        Intent::VorbisQuality(q) => set_config(app, cx, |c| c.lossy_options.vorbis_quality = q),
        Intent::Start => {
            commit_drafts(app, cx);
            let effect = app.session.convert.start_queue(&app.session.config.config);
            app.run(effect, cx);
        }
        Intent::CancelAll => {
            app.session.convert.cancel_all();
            cx.notify();
        }
        Intent::ClearFinished => {
            app.session.convert.clear_finished();
            cx.notify();
        }
        Intent::Cancel(id) => {
            app.session.convert.cancel(id);
            cx.notify();
        }
        Intent::Retry(id) => {
            app.session.convert.retry(id);
            cx.notify();
        }
        Intent::Remove(id) => {
            app.session.convert.remove(id);
            cx.notify();
        }
        Intent::Preset(pick) => apply_preset(app, pick, cx),
        Intent::SavePreset => {
            commit_drafts(app, cx);
            let name = preset_field(app, cx).text(cx);
            let preset = ConvertPreset::capture(name, &app.session.config.config);
            let saved_as = preset.name.trim().to_owned();
            match convert::save_preset(&mut app.session.config.config.convert_presets, preset) {
                Ok(_) => {
                    app.session.config.save();
                    app.views.converter.selected_preset = Some(saved_as);
                    cx.notify();
                }
                Err(error) => app.toast_error(preset_error_text(error), cx),
            }
        }
        Intent::RenamePreset => {
            let Some(old) = app.views.converter.selected_preset.clone() else {
                return;
            };
            let name = preset_field(app, cx).text(cx);
            let presets = &mut app.session.config.config.convert_presets;
            let Some(index) = presets.iter().position(|p| p.name == old) else {
                return;
            };
            match convert::rename_preset(presets, index, &name) {
                Ok(()) => {
                    app.session.config.save();
                    app.views.converter.selected_preset = Some(name.trim().to_owned());
                    cx.notify();
                }
                Err(error) => app.toast_error(preset_error_text(error), cx),
            }
        }
        Intent::DeletePreset => {
            let Some(old) = app.views.converter.selected_preset.take() else {
                return;
            };
            let presets = &mut app.session.config.config.convert_presets;
            if let Some(index) = presets.iter().position(|p| p.name == old) {
                // The index was just found, so this cannot fail.
                let _ = convert::delete_preset(presets, index);
                app.session.config.save();
            }
            cx.notify();
        }
        Intent::Dither(mode) => set_config(app, cx, |c| c.convert_options.dither = mode),
        Intent::DsdRate(hz) => set_config(app, cx, |c| c.convert_options.dsd_rate = hz),
        Intent::TargetLufs(lufs) => {
            set_config(app, cx, |c| c.convert_options.target_lufs = lufs as f32);
        }
        Intent::Limiter(on) => set_config(app, cx, |c| c.convert_options.limiter = on),
        Intent::Cover(mode) => set_config(app, cx, |c| c.convert_options.cover = mode),
        Intent::Gapless(on) => set_config(app, cx, |c| c.convert_options.gapless = on),
        Intent::FfmpegPath(text) => {
            let text = text.trim();
            let path = (!text.is_empty()).then(|| PathBuf::from(text));
            set_config(app, cx, |c| c.convert_options.ffmpeg_path = path);
            probe_ffmpeg(app, false, cx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        Intent::PickFfmpeg => {
            app.pick_files(
                aulos_core::fl!("converter-pick-ffmpeg-title"),
                None,
                cx,
                |app, files, cx| {
                    if let Some(path) = files.into_iter().next() {
                        // The focus may still be in the field: left with its old text, it
                        // would save that over the pick when it loses the focus.
                        let text = path.display().to_string();
                        ffmpeg_field(app, cx).set_text(&text, cx);
                        apply(app, Intent::FfmpegPath(text), cx);
                    }
                },
            );
        }
        Intent::RecheckFfmpeg => {
            commit_drafts(app, cx);
            probe_ffmpeg(app, true, cx);
        }
        Intent::Advanced => {
            app.views.converter.advanced = !app.views.converter.advanced;
            cx.notify();
        }
        Intent::Detail(id) => {
            let detail = &mut app.views.converter.detail;
            *detail = if *detail == Some(id) { None } else { Some(id) };
            cx.notify();
        }
        Intent::CopyReport(id) => {
            if let Some(job) = app.session.convert.jobs.iter().find(|j| j.id == id) {
                let text = report_text(job);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                app.toast(aulos_core::fl!("converter-details-copied"), cx);
            }
        }
        Intent::Pane(pane) => {
            app.views.converter.pane = pane;
            cx.notify();
        }
    }
}

/// Applies a ready-made or saved preset to the converter settings.
fn apply_preset(app: &mut AulosApp, pick: PresetPick, cx: &mut Context<AulosApp>) {
    match pick {
        PresetPick::Builtin(builtin) => {
            set_config(app, cx, |c| builtin.apply(c));
            app.views.converter.selected_preset = None;
        }
        PresetPick::User(name) => {
            let preset = app
                .session
                .config
                .config
                .convert_presets
                .iter()
                .find(|p| p.name == name)
                .cloned();
            let Some(preset) = preset else {
                return;
            };
            set_config(app, cx, |c| preset.apply(c));
            preset_field(app, cx).set_text(&name, cx);
            app.views.converter.selected_preset = Some(name);
        }
    }
    // A preset saved on a machine with ffmpeg may name a format this one cannot write.
    if !app.session.config.config.convert_format.is_available() {
        set_config(app, cx, |c| c.convert_format = OutputFormat::Flac);
    }
}

/// Probes the configured ffmpeg; `force` forgets an earlier result first.
fn probe_ffmpeg(app: &mut AulosApp, force: bool, cx: &mut Context<AulosApp>) {
    let path = app
        .session
        .config
        .config
        .convert_options
        .ffmpeg_path
        .clone();
    if force {
        convert::ffmpeg::forget(path.as_deref());
    }
    let effect = ConvertState::detect_ffmpeg(path);
    app.run(effect, cx);
    cx.notify();
}

/// Changes the persisted converter settings.
fn set_config(app: &mut AulosApp, cx: &mut Context<AulosApp>, change: impl FnOnce(&mut Config)) {
    change(&mut app.session.config.config);
    app.session.config.save();
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_text_drops_a_zero_fraction() {
        assert_eq!(quality_text(4.0), "4");
        assert_eq!(quality_text(-1.0), "-1");
        assert_eq!(quality_text(2.5), "2.5");
    }

    #[test]
    fn the_report_holds_the_error_warnings_and_files() {
        use aulos_core::convert::{JobWarning, WarningKind};
        let mut job = ConvertJob::new(1, PathBuf::from("/m/a.flac"), JobKind::Convert);
        job.state = JobState::Failed("disk full".into());
        job.error_detail = Some("write failed: No space left on device".into());
        job.warnings = vec![JobWarning {
            track: None,
            kind: WarningKind::Clipped { samples: 3 },
        }];
        job.outputs = vec![PathBuf::from("/out/a.opus")];
        let text = report_text(&job);
        assert!(text.starts_with("/m/a.flac"), "{text}");
        assert!(text.contains("disk full"), "{text}");
        assert!(text.contains("No space left on device"), "{text}");
        assert!(text.contains(&job.warnings[0].message()), "{text}");
        assert!(text.contains("/out/a.opus"), "{text}");
    }

    #[test]
    fn extension_label_is_upper_case() {
        assert_eq!(extension_upper(Path::new("/a/b.flac")), "FLAC");
    }
}
