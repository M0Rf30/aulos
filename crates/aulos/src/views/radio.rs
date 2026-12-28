//! The radio page (port of `crates/aulos/src/views/radio.rs`): saved stations and the station
//! directory (Discover), with search, presets, tag chips, a sort menu, add-by-URL, inline rename,
//! save / remove (with an Undo toast) and a "now playing" line from the stream's ICY metadata.

use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use web_time::{Duration, Instant};

use aulos_core::online::UrlError;
use aulos_core::online::radio::{
    DISCOVER_LIMIT, DiscoverPreset, QUICK_TAGS, SortOrder, StationQuery, format_label, tag_list,
};
use aulos_core::session::RadioState;
use gpui::ColorExt as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    ScrollStrategy, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    Window, div, relative, uniform_list,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::{PageKey, sidebar};
use crate::app::AulosApp;
use crate::overlay::Menu;
use crate::theme::dp;
use crate::toast::ToastAction;
use crate::widgets::{
    Chip, ContextMenuExt, ControlExt, Dropdown, EmptyState, Icon, IconButton, InputField, Pill,
    PillKind, Seg, Segmented, TextField, avatar_tile, cover, ellipsis, page_title, skeleton,
    tag_badge,
};

/// How long an empty saved list counts as "still loading".
const LOADING_GRACE: Duration = Duration::from_millis(700);
const ROW_H: f32 = 58.0;
const TAB_SAVED: usize = 0;
const TAB_DISCOVER: usize = 1;

fn mode_labels() -> [String; 3] {
    [
        aulos_core::fl!("radio-mode-name"),
        aulos_core::fl!("radio-mode-tag"),
        aulos_core::fl!("radio-mode-country"),
    ]
}

/// What the Discover list currently shows, so Retry can repeat it.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Last {
    #[default]
    Query,
    Preset(PresetKind),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresetKind {
    Popular,
    TopVoted,
}

/// The page's text fields, created on first use (they need the app context).
struct Fields {
    filter: InputField,
    search: InputField,
    name: InputField,
    url: InputField,
    rename: InputField,
    _subscriptions: Vec<Subscription>,
}

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    tab: usize,
    mode: usize,
    sort: Option<SortOrder>,
    tag: Option<usize>,
    last: Last,
    discover_started: bool,
    add_open: bool,
    add_error: Option<String>,
    /// The saved station being renamed inline, and whether its editor has had focus yet (losing
    /// it afterwards commits the edit).
    renaming: Option<i64>,
    rename_focused: bool,
    entered: Option<Instant>,
    cache_key: u64,
    cache_idx: Rc<Vec<usize>>,
    saved_scroll: UniformListScrollHandle,
    discover_scroll: UniformListScrollHandle,
    fields: Option<Fields>,
}

#[derive(Clone)]
enum Target {
    Saved(i64),
    Result(String),
}

/// Row content shared by saved stations and directory results.
struct RowData {
    name: String,
    meta: String,
    format: String,
    icon_url: String,
    current: bool,
    saved: bool,
    target: Target,
    /// Id of the saved station behind the row (rename / remove).
    saved_id: Option<i64>,
}

fn ensure_fields(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.radio.fields.is_some() {
        return;
    }
    let (filter, search, name, url, rename) = (
        InputField::new(cx),
        InputField::new(cx),
        InputField::new(cx),
        InputField::new(cx),
        InputField::new(cx),
    );
    let mut subscriptions: Vec<Subscription> = [&filter, &search, &name, &rename]
        .into_iter()
        .map(|f| cx.subscribe(&f.state(), |_, _, _: &TextChanged, cx| cx.notify()))
        .collect();
    subscriptions.push(cx.subscribe(&url.state(), |app, _, _: &TextChanged, cx| {
        app.views.radio.add_error = None;
        cx.notify();
    }));
    app.views.radio.fields = Some(Fields {
        filter,
        search,
        name,
        url,
        rename,
        _subscriptions: subscriptions,
    });
}

fn fields(app: &AulosApp) -> &Fields {
    app.views
        .radio
        .fields
        .as_ref()
        .expect("fields exist after ensure_fields")
}

/// The route was entered: start loading what the page needs.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    ensure_fields(app, cx);
    let st = &mut app.views.radio;
    st.entered = Some(Instant::now());
    // A rename left open on an earlier visit is dropped, not resumed.
    st.renaming = None;
    st.rename_focused = false;
    let load = app.session.radio.load();
    app.run(load, cx);
    // The empty saved list shows skeletons for a moment: repaint when that moment is over.
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(LOADING_GRACE + Duration::from_millis(50))
            .await;
        this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
}

/// The page has no keyboard navigation of its own.
pub fn on_key(_app: &mut AulosApp, _key: PageKey, _cx: &mut Context<AulosApp>) {}

fn recent(since: Option<Instant>) -> bool {
    since.is_some_and(|t| t.elapsed() < LOADING_GRACE)
}

fn sort_label(order: SortOrder) -> String {
    match order {
        SortOrder::Clickcount => aulos_core::fl!("radio-sort-most-played"),
        SortOrder::Votes => aulos_core::fl!("radio-sort-most-voted"),
        SortOrder::Name => aulos_core::fl!("radio-sort-name"),
        SortOrder::Bitrate => aulos_core::fl!("radio-sort-bitrate"),
    }
}

/// The live ICY line ("artist — title") of the playing station, if any.
fn now_line(app: &AulosApp) -> Option<String> {
    app.session
        .playback
        .current_track
        .as_ref()
        .filter(|c| &*c.provider_id == "radio")
        .map(|c| {
            let title = c.title.replace(" - ", " \u{2014} ");
            if c.artist.is_empty() || title.contains(" \u{2014} ") {
                title
            } else {
                format!("{} \u{2014} {title}", c.artist)
            }
        })
}

fn playing_key(app: &AulosApp) -> Option<String> {
    app.session
        .playback
        .current_track
        .as_ref()
        .filter(|c| &*c.provider_id == "radio")
        .map(|_| app.session.radio.now_playing_key.clone())
}

pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    ensure_fields(app, cx);
    drive_rename(app, window, cx);
    refresh_cache(app, cx);

    let pal = app.pal;
    let pad = app.page_pad();
    let tab = app.views.radio.tab;
    let this = cx.entity();

    // -- header ---------------------------------------------------------------------------
    let saved_label = aulos_core::fl!("radio-tab-saved", count = app.session.radio.stations.len());
    let discover_label = aulos_core::fl!("radio-tab-discover");
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(16.0))
        .px(dp(pad))
        .mt(dp(4.0))
        .child(page_title(aulos_core::fl!("radio"), pal.text).flex_none())
        .child({
            let this = this.clone();
            Segmented::new(
                "radio-tabs",
                [
                    Seg::from(saved_label.as_str()),
                    Seg::from(discover_label.as_str()),
                ],
                tab,
            )
            .height(28.0)
            .on_change(move |i, _, cx| {
                this.update(cx, |app, cx| {
                    app.views.radio.tab = i;
                    if i == TAB_DISCOVER {
                        discover_tab(app, cx);
                    }
                    cx.notify();
                });
            })
        })
        .child(div().flex_1())
        .child(
            Pill::new(
                "radio-add-by-url",
                aulos_core::fl!("radio-add-by-url"),
                PillKind::Secondary,
            )
            .icon(Icon::Plus)
            .height(30.0)
            .on_click(cx.listener(|app, _, _, cx| {
                let st = &mut app.views.radio;
                st.add_open = !st.add_open;
                st.add_error = None;
                cx.notify();
            })),
        );
    // Title, tabs and the add button wrap onto a second line on a phone instead of clipping.
    let header = if app.compact() {
        header.flex_wrap().gap_y(dp(8.0))
    } else {
        header
    };

    let mut page = div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .children(app.views.radio.add_open.then(|| add_form(app, cx)))
        .child(search_box(app, cx).mt(dp(16.0)));
    if tab == TAB_DISCOVER {
        page = page.child(chips(app, cx));
    }
    let body = if tab == TAB_SAVED {
        saved(app, cx)
    } else {
        discover(app, cx)
    };
    page.child(div().flex_1().min_h_0().mt(dp(12.0)).child(body))
        .into_any_element()
}

// -- header and filters ---------------------------------------------------------------------

fn add_form(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let compact = app.compact();
    let f = fields(app);
    let this = cx.entity();
    let on_submit = move |_: &mut Window, cx: &mut gpui::App| {
        this.update(cx, submit_add);
    };
    let name = div()
        .flex_none()
        .w(if compact {
            gpui::Length::from(relative(1.0))
        } else {
            gpui::Length::from(dp(180.0))
        })
        .child(
            TextField::new(&f.name)
                .placeholder(aulos_core::fl!("radio-add-name-placeholder"))
                .on_submit(on_submit.clone()),
        );
    let url = div()
        .flex_none()
        .w(if compact {
            gpui::Length::from(relative(1.0))
        } else {
            gpui::Length::from(dp(320.0))
        })
        .child(
            TextField::new(&f.url)
                .placeholder("https://example.com/stream.mp3")
                .on_submit(on_submit),
        );
    let mut form = div()
        .flex()
        .gap(dp(8.0))
        .px(dp(pad))
        .mt(dp(12.0))
        .child(name)
        .child(url)
        .child(
            Pill::new(
                "radio-add-station",
                aulos_core::fl!("radio-add-station"),
                PillKind::Primary,
            )
            .height(32.0)
            .on_click(cx.listener(|app, _, _, cx| submit_add(app, cx))),
        );
    form = if compact {
        form.flex_col()
    } else {
        form.flex_row().items_center()
    };
    if let Some(err) = &app.views.radio.add_error {
        form = form.child(
            div()
                .text_size(dp(12.5))
                .text_color(pal.danger)
                .child(err.clone()),
        );
    }
    form.into_any_element()
}

/// The search/filter field. On Discover it carries the Name/Tag/Country mode switch.
fn search_box(app: &AulosApp, cx: &mut Context<AulosApp>) -> gpui::Div {
    let pal = app.pal;
    let pad = app.page_pad();
    let st = &app.views.radio;
    let f = fields(app);
    let discover = st.tab == TAB_DISCOVER;
    let this = cx.entity();
    let field = if discover { &f.search } else { &f.filter };
    let hint = if discover {
        match st.mode {
            0 => aulos_core::fl!("radio-search-by-name"),
            1 => aulos_core::fl!("radio-search-by-tag"),
            _ => aulos_core::fl!("radio-search-by-country"),
        }
    } else {
        aulos_core::fl!("radio-filter-saved")
    };
    let mut input = TextField::new(field)
        .placeholder(hint)
        .leading(Icon::MagnifyingGlass);
    if discover {
        let cells = mode_labels()
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let selected = st.mode == i;
                let this = this.clone();
                div()
                    .id(("radio-mode", i))
                    .control(&pal, Role::Button)
                    .aria_label(label.clone())
                    .aria_selected(selected)
                    .flex()
                    .items_center()
                    .h(dp(20.0))
                    .px(dp(8.0))
                    .rounded(dp(4.0))
                    .text_size(dp(12.0))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if selected { pal.text } else { pal.text_2 })
                    .cursor_pointer()
                    .when_selected(selected, pal.seg_sel, pal.text)
                    .child(label)
                    .on_click(move |_, _, cx| {
                        this.update(cx, |app, cx| {
                            app.views.radio.mode = i;
                            cx.notify();
                        });
                    })
            })
            .collect::<Vec<_>>();
        input = input
            .trailing(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .p(dp(2.0))
                    .rounded(dp(5.0))
                    .bg(pal.bg)
                    .children(cells),
            )
            .on_submit(move |_, cx| {
                this.update(cx, search);
            });
    }
    div()
        .px(dp(pad))
        .child(div().w_full().max_w(dp(420.0)).child(input))
}

/// Selected-cell background, hover tint for the others.
trait SegCell: Sized {
    fn when_selected(self, selected: bool, bg: gpui::Rgba, hover_text: gpui::Rgba) -> Self;
}

impl SegCell for gpui::Stateful<gpui::Div> {
    fn when_selected(self, selected: bool, bg: gpui::Rgba, hover_text: gpui::Rgba) -> Self {
        if selected {
            self.bg(bg)
        } else {
            self.hover_style(move |s| s.text_color(hover_text))
        }
    }
}

fn chips(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let st = &app.views.radio;
    let pad = app.page_pad();
    let this = cx.entity();
    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(dp(6.0))
        .px(dp(pad))
        .mt(dp(10.0))
        .child(
            Chip::new(
                "radio-preset-popular",
                aulos_core::fl!("radio-preset-popular"),
                st.last == Last::Preset(PresetKind::Popular),
            )
            .on_click(cx.listener(|app, _, _, cx| preset(app, PresetKind::Popular, cx))),
        )
        .child(
            Chip::new(
                "radio-preset-top-voted",
                aulos_core::fl!("radio-preset-top-voted"),
                st.last == Last::Preset(PresetKind::TopVoted),
            )
            .on_click(cx.listener(|app, _, _, cx| preset(app, PresetKind::TopVoted, cx))),
        );
    for (i, tag) in QUICK_TAGS.iter().enumerate() {
        row = row.child(
            Chip::new(
                ("radio-tag", i),
                *tag,
                st.last == Last::Query && st.tag == Some(i),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                let st = &mut app.views.radio;
                st.tag = if st.tag == Some(i) { None } else { Some(i) };
                search(app, cx);
            })),
        );
    }
    let order = st.sort.unwrap_or_default();
    // The label is "Sort: <order>": the part before the order is the dropdown's prefix.
    const MARK: &str = "\u{1}";
    let label = aulos_core::fl!("radio-sort-label", order = MARK);
    let prefix = label
        .split_once(MARK)
        .map_or(label.as_str(), |(p, _)| p)
        .trim_start_matches('\u{2068}')
        .trim()
        .to_owned();
    let position = SortOrder::ALL
        .iter()
        .position(|o| *o == order)
        .unwrap_or_default();
    row = row.child(
        Dropdown::new(
            "radio-sort",
            SortOrder::ALL.iter().map(|o| sort_label(*o)),
            position,
            this,
            |app, i, _, cx| {
                if let Some(o) = SortOrder::ALL.get(i) {
                    app.views.radio.sort = Some(*o);
                    search(app, cx);
                }
            },
        )
        .prefix(prefix),
    );
    row.into_any_element()
}

// -- saved ------------------------------------------------------------------------------------

fn refresh_cache(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let filter = fields(app).filter.text(cx);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    filter.hash(&mut h);
    app.session.radio.stations_generation.hash(&mut h);
    let key = h.finish();
    let st = &mut app.views.radio;
    if key == st.cache_key {
        return;
    }
    st.cache_key = key;
    let needle = filter.trim().to_lowercase();
    st.cache_idx = Rc::new(
        app.session
            .radio
            .stations
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                needle.is_empty()
                    || s.name.to_lowercase().contains(&needle)
                    || s.tags.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect(),
    );
}

fn saved(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let radio = &app.session.radio;
    if radio.stations.is_empty() {
        if recent(app.views.radio.entered) {
            return skeleton_rows(app, 6, cx);
        }
        return EmptyState::new(
            Icon::Radio,
            aulos_core::fl!("radio-saved-empty-title"),
            aulos_core::fl!("radio-saved-empty-body"),
        )
        .action(
            Pill::new(
                "radio-open-discover",
                aulos_core::fl!("radio-open-discover"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.radio.tab = TAB_DISCOVER;
                discover_tab(app, cx);
                cx.notify();
            })),
        )
        .into_any_element();
    }
    let idx = Rc::clone(&app.views.radio.cache_idx);
    if idx.is_empty() {
        return EmptyState::new(
            Icon::MagnifyingGlass,
            aulos_core::fl!("radio-no-filter-matches"),
            aulos_core::fl!("radio-no-filter-matches-hint"),
        )
        .into_any_element();
    }
    let wide = content_width(app, pad) > 520.0;
    let count = idx.len();
    uniform_list(
        "radio-saved",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            let key = playing_key(app);
            let now = now_line(app);
            range
                .filter_map(|n| {
                    let i = *idx.get(n)?;
                    let data = saved_row(app, i, key.as_deref())?;
                    Some(station_row(app, n, data, now.as_deref(), pad, wide, cx))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.radio.saved_scroll)
    .size_full()
    .into_any_element()
}

fn content_width(app: &AulosApp, pad: f32) -> f32 {
    app.width - sidebar::width(app) - 2.0 * pad
}

fn saved_row(app: &AulosApp, i: usize, playing_key: Option<&str>) -> Option<RowData> {
    let s = app.session.radio.stations.get(i)?;
    let mut meta = tag_list(&s.tags, 3).join(", ");
    if meta.is_empty() {
        meta.clone_from(&s.homepage);
    }
    Some(RowData {
        name: s.name.clone(),
        meta,
        format: format_label(&s.codec, s.bitrate_kbps),
        icon_url: s.favicon_url.clone(),
        current: playing_key == Some(s.stream_url.as_str()),
        saved: true,
        target: Target::Saved(s.id),
        saved_id: Some(s.id),
    })
}

// -- discover ---------------------------------------------------------------------------------

fn discover(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let radio = &app.session.radio;
    if radio.search_loading {
        return skeleton_rows(app, 7, cx);
    }
    if radio.search_error.is_some() {
        let body = aulos_core::fl!("radio-unreachable-body", count = radio.stations.len());
        return EmptyState::new(
            Icon::CellSignalX,
            aulos_core::fl!("radio-unreachable-title"),
            body,
        )
        .error()
        .action(
            Pill::new(
                "radio-retry",
                aulos_core::fl!("radio-retry"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| match app.views.radio.last {
                Last::Preset(p) => preset(app, p, cx),
                Last::Query => search(app, cx),
            })),
        )
        .action(
            Pill::new(
                "radio-go-to-saved",
                aulos_core::fl!("radio-go-to-saved"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.radio.tab = TAB_SAVED;
                cx.notify();
            })),
        )
        .into_any_element();
    }
    if radio.search_results.is_empty() {
        if app.views.radio.discover_started {
            return EmptyState::new(
                Icon::Radio,
                aulos_core::fl!("radio-no-results"),
                aulos_core::fl!("radio-no-results-hint"),
            )
            .into_any_element();
        }
        return div().into_any_element();
    }
    let wide = content_width(app, pad) > 520.0;
    let count = radio.search_results.len();
    uniform_list(
        "radio-discover",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            let key = playing_key(app);
            let now = now_line(app);
            range
                .filter_map(|n| {
                    let data = result_row(app, n, key.as_deref())?;
                    Some(station_row(app, n, data, now.as_deref(), pad, wide, cx))
                })
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.radio.discover_scroll)
    .size_full()
    .into_any_element()
}

fn result_row(app: &AulosApp, n: usize, playing_key: Option<&str>) -> Option<RowData> {
    let radio: &RadioState = &app.session.radio;
    let r = radio.search_results.get(n)?;
    let saved = radio.stations.iter().find(|s| s.stream_url == r.url);
    let mut parts: Vec<String> = Vec::new();
    let tags = tag_list(&r.tags, 3).join(", ");
    if !tags.is_empty() {
        parts.push(tags);
    }
    if !r.countrycode.is_empty() {
        parts.push(r.countrycode.clone());
    }
    if r.votes > 0 {
        // Past a thousand the figure reads "1.2k": keep the plural of a round number.
        parts.push(aulos_core::fl!(
            "radio-votes",
            count = r.votes.min(1000),
            votes = compact(r.votes)
        ));
    }
    Some(RowData {
        name: r.name.clone(),
        meta: parts.join(" \u{b7} "),
        format: format_label(&r.codec, r.bitrate),
        icon_url: r.favicon.clone(),
        current: playing_key == Some(r.url.as_str()),
        saved: saved.is_some(),
        target: Target::Result(r.stationuuid.clone()),
        saved_id: saved.map(|s| s.id),
    })
}

fn compact(n: i64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

// -- rows -------------------------------------------------------------------------------------

fn station_row(
    app: &AulosApp,
    n: usize,
    d: RowData,
    now: Option<&str>,
    pad: f32,
    wide: bool,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let (pal, accent) = (app.pal, app.accent);
    let tab = app.views.radio.tab;
    let renaming = d.saved_id.is_some() && app.views.radio.renaming == d.saved_id;
    let id = ("radio-row", tab * 100_000 + n);

    let art = match app.covers.icon(&d.icon_url) {
        Some(image) => cover(Some(image), 40.0, 8.0, &d.name, pal).into_any_element(),
        None => avatar_tile(&d.name, 40.0, pal).into_any_element(),
    };

    let title: AnyElement = if renaming {
        TextField::new(&fields(app).rename)
            .on_submit({
                let this = cx.entity();
                move |_, cx| {
                    this.update(cx, commit_rename);
                }
            })
            .on_cancel({
                let this = cx.entity();
                move |window, cx| {
                    this.update(cx, |app, cx| {
                        app.views.radio.renaming = None;
                        window.focus(&app.focus, cx);
                        cx.notify();
                    });
                }
            })
            .into_any_element()
    } else {
        let mut line = div().flex().flex_row().items_center().gap(dp(8.0)).child(
            ellipsis(
                d.name.clone(),
                13.5,
                if d.current { accent.text } else { pal.text },
            )
            .font_weight(FontWeight::SEMIBOLD),
        );
        if d.current {
            line = line.child(tag_badge(
                aulos_core::fl!("radio-on-air"),
                accent.text,
                accent.fill.opacity(0.16),
                gpui::rgba(0),
            ));
        }
        line.into_any_element()
    };

    let now = now.filter(|n| d.current && !n.is_empty() && *n != d.name);
    let meta = match now {
        Some(n) => ellipsis(aulos_core::fl!("radio-now", title = n), 12.0, accent.text),
        None => ellipsis(
            d.meta.clone(),
            12.0,
            if d.current { pal.text_15 } else { pal.text_2 },
        ),
    };
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(dp(3.0))
        .child(title);
    if !renaming {
        text = text.child(meta);
    }

    let heart_target = d.target.clone();
    let heart_saved = d.saved_id;
    let heart = IconButton::new(
        ("radio-heart", tab * 100_000 + n),
        Icon::Heart,
        if d.saved { pal.text_1 } else { pal.text_4 },
        pal.hover,
    )
    .size(32.0, 16.0)
    .tip(if d.saved {
        aulos_core::fl!("radio-remove-from-saved")
    } else {
        aulos_core::fl!("radio-save-station")
    })
    .on_click(
        cx.listener(move |app, _, _, cx| match (&heart_target, heart_saved) {
            (_, Some(id)) => remove(app, id, cx),
            (Target::Result(uuid), None) => save_result(app, uuid, cx),
            (Target::Saved(_), None) => {}
        }),
    );
    let heart = if d.saved { heart.filled() } else { heart };

    let play_target = d.target.clone();
    let menu_target = d.target.clone();
    let menu_name = d.name.clone();
    let menu_saved_id = d.saved_id;
    let mut row = div()
        .id(id)
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(12.0))
        .px(dp(10.0))
        .rounded(dp(8.0))
        .cursor_pointer();
    row = if d.current {
        row.bg(accent.row_tint)
    } else {
        row.hover_style(move |s| s.bg(pal.hover))
    };
    row = row
        .child(art)
        .child(text)
        .children((wide && !d.format.is_empty()).then(|| {
            div()
                .flex_none()
                .w(dp(80.0))
                .flex()
                .justify_end()
                .font_family(crate::theme::font_mono())
                .text_size(dp(11.0))
                .text_color(pal.text_2)
                .child(d.format.clone())
        }))
        .child(heart)
        .on_context_menu(cx.entity(), move |_app, _cx| {
            row_menu(menu_target.clone(), menu_name.clone(), menu_saved_id)
        });
    if !renaming {
        row = row
            .control(&pal, Role::Button)
            .aria_label(d.name.clone())
            .on_click(cx.listener(move |app, ev: &gpui::ClickEvent, _, cx| {
                if !ev.is_right_click() {
                    play(app, play_target.clone(), cx);
                }
            }));
    }
    div()
        .w_full()
        .h(dp(ROW_H))
        .flex_none()
        .px(dp(pad))
        .py(dp(1.0))
        .child(row)
        .into_any_element()
}

fn row_menu(target: Target, name: String, saved_id: Option<i64>) -> Menu {
    let play_target = target.clone();
    let mut menu = Menu::new().action(Icon::Play, aulos_core::fl!("play"), move |app, _, cx| {
        play(app, play_target, cx);
    });
    match saved_id {
        Some(id) => {
            menu = menu
                .action(
                    Icon::PencilSimple,
                    aulos_core::fl!("radio-rename"),
                    move |app, window, cx| {
                        let f = fields(app);
                        f.rename.set_text(&name, cx);
                        f.rename.focus(window, cx);
                        let st = &mut app.views.radio;
                        st.renaming = Some(id);
                        st.rename_focused = false;
                        cx.notify();
                    },
                )
                .action(
                    Icon::Trash,
                    aulos_core::fl!("radio-remove-from-saved"),
                    move |app, _, cx| remove(app, id, cx),
                );
        }
        None => {
            if let Target::Result(uuid) = target {
                menu = menu.action(
                    Icon::Heart,
                    aulos_core::fl!("radio-save-station"),
                    move |app, _, cx| save_result(app, &uuid, cx),
                );
            }
        }
    }
    menu
}

/// Keeps the inline rename editor focused until the user leaves it; leaving commits.
fn drive_rename(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) {
    if app.views.radio.renaming.is_none() {
        return;
    }
    let field = fields(app).rename.clone();
    if field.is_focused(window, cx) {
        app.views.radio.rename_focused = true;
    } else if app.views.radio.rename_focused {
        commit_rename(app, cx);
    } else {
        field.focus(window, cx);
    }
}

fn commit_rename(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(id) = app.views.radio.renaming.take() else {
        return;
    };
    app.views.radio.rename_focused = false;
    let name = fields(app).rename.text(cx).trim().to_owned();
    if !name.is_empty() {
        let effect = app.session.radio.rename(id, name);
        app.run(effect, cx);
    }
    cx.notify();
}

fn skeleton_rows(app: &AulosApp, n: usize, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    div()
        .size_full()
        .px(dp(pad))
        .children((0..n).map(|i| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(12.0))
                .h(dp(ROW_H))
                .px(dp(10.0))
                .opacity(1.0 - i as f32 * 0.1)
                .child(div().flex_none().w(dp(40.0)).child(skeleton(
                    ("radio-sk-art", i),
                    None,
                    40.0,
                    cx,
                )))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(dp(6.0))
                        .child(skeleton(("radio-sk-a", i), Some(0.3), 12.0, cx))
                        .child(skeleton(("radio-sk-b", i), Some(0.5), 10.0, cx)),
                )
        }))
        .into_any_element()
}

// -- actions ----------------------------------------------------------------------------------

fn discover_tab(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if !app.views.radio.discover_started {
        preset(app, PresetKind::Popular, cx);
    }
}

fn preset(app: &mut AulosApp, kind: PresetKind, cx: &mut Context<AulosApp>) {
    let st = &mut app.views.radio;
    st.discover_started = true;
    st.last = Last::Preset(kind);
    st.tag = None;
    st.discover_scroll.scroll_to_item(0, ScrollStrategy::Top);
    let preset = match kind {
        PresetKind::Popular => DiscoverPreset::Popular,
        PresetKind::TopVoted => DiscoverPreset::TopVoted,
    };
    let effect = app.session.radio.preset(preset);
    app.run(effect, cx);
}

fn search(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let text = fields(app).search.text(cx).trim().to_owned();
    let st = &mut app.views.radio;
    st.discover_started = true;
    st.last = Last::Query;
    st.discover_scroll.scroll_to_item(0, ScrollStrategy::Top);
    let mut query = StationQuery {
        order: st.sort.unwrap_or_default(),
        limit: DISCOVER_LIMIT,
        ..StationQuery::default()
    };
    match st.mode {
        0 => query.name = text,
        1 => query.tag = text,
        _ => query.countrycode = text.to_uppercase(),
    }
    if let Some(tag) = st.tag.and_then(|i| QUICK_TAGS.get(i)) {
        query.tag = (*tag).to_owned();
    }
    let effect = app.session.radio.search(query);
    app.run(effect, cx);
}

fn save_result(app: &mut AulosApp, uuid: &str, cx: &mut Context<AulosApp>) {
    let effect = app.session.radio.save_search_result(uuid);
    app.run(effect, cx);
}

fn remove(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let Some((station, effect)) = app.session.radio.remove(id) else {
        return;
    };
    app.run(effect, cx);
    let name = station.name.clone();
    // Fluent can't split around the bold station name, so format once with a sentinel and cut
    // the message at it.
    const MARK: &str = "\u{1}";
    let msg = aulos_core::fl!("radio-removed-toast", name = MARK);
    let (prefix, suffix) = msg.split_once(MARK).unwrap_or((&msg, ""));
    let prefix = prefix.trim_end_matches('\u{2068}').to_owned();
    let suffix = suffix.trim_start_matches('\u{2069}').to_owned();
    app.toast_rich(
        Icon::Trash,
        prefix,
        name,
        suffix,
        Some(ToastAction::RestoreStation(station)),
        cx,
    );
}

fn submit_add(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let f = fields(app);
    let (name_field, url_field) = (f.name.clone(), f.url.clone());
    let name = name_field.text(cx).trim().to_owned();
    let url = url_field.text(cx).trim().to_owned();
    match app.session.radio.add_by_url(name, url) {
        Ok(effect) => {
            app.run(effect, cx);
            app.toast(aulos_core::fl!("radio-adding-toast"), cx);
            let st = &mut app.views.radio;
            st.add_open = false;
            st.add_error = None;
            name_field.clear(cx);
            url_field.clear(cx);
        }
        Err(UrlError::Empty) => {
            app.views.radio.add_error = Some(aulos_core::fl!("radio-add-url-required"));
        }
        Err(UrlError::NotHttp) => {
            app.views.radio.add_error = Some(aulos_core::fl!("radio-add-url-invalid"));
        }
    }
    cx.notify();
}

/// Starts a station; clicking the one that is already playing toggles pause.
fn play(app: &mut AulosApp, target: Target, cx: &mut Context<AulosApp>) {
    let key = match &target {
        Target::Saved(id) => app
            .session
            .radio
            .stations
            .iter()
            .find(|s| s.id == *id)
            .map(|s| s.stream_url.clone()),
        Target::Result(uuid) => app
            .session
            .radio
            .search_results
            .iter()
            .find(|r| r.stationuuid == *uuid)
            .map(|r| r.url.clone()),
    };
    let current = app
        .session
        .playback
        .current_track
        .as_ref()
        .is_some_and(|c| &*c.provider_id == "radio")
        && key.as_deref() == Some(app.session.radio.now_playing_key.as_str());
    if current {
        app.toggle_play(cx);
        return;
    }
    let effect = match target {
        Target::Saved(id) => app.session.radio.play_saved(id),
        Target::Result(uuid) => app.session.radio.play_search_result(&uuid),
    };
    app.run(effect, cx);
}
