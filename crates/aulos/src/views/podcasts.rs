//! The podcasts page (port of `crates/aulos/src/views/podcasts.rs`): subscriptions, the open
//! show's episodes (filters, play / resume, mark played, offline downloads) and Discover (directory
//! search, subscribe), plus add-by-URL and the "couldn't refresh" banner.

use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;
use web_time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aulos_core::online::UrlError;
use aulos_core::online::podcast::{Cadence, EpisodeFilter, primary_episode};
use aulos_core::online::store::{Episode, Podcast};
use aulos_core::session::{EpisodePlayback, PodcastsState};
use gpui::ColorExt as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window, div,
    uniform_list,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::{PageKey, sidebar};
use crate::app::AulosApp;
use crate::overlay::Menu;
use crate::theme::{dp, font_mono};
use crate::widgets::{
    Chip, ContextMenuExt, EmptyState, Icon, IconButton, InputField, Pill, PillKind, Seg, Segmented,
    TextField, caps_label, cover, ellipsis, icon, page_title, progress_bar, skeleton, tag_badge,
};

/// How long an empty list counts as "still loading" (the session has no loaded flag for the
/// store reads).
const LOADING_GRACE: Duration = Duration::from_millis(700);
const EP_ROW: f32 = 61.0;
const SHOW_ROW: f32 = 72.0;
const RESULT_ROW: f32 = 64.0;
const TAB_SUBSCRIPTIONS: usize = 0;
const TAB_DISCOVER: usize = 1;

/// The page's text fields, created on first use (they need the app context).
struct Fields {
    add_url: InputField,
    search: InputField,
    episodes: InputField,
    _subscriptions: Vec<Subscription>,
}

/// UI-only state of the page.
#[derive(Default)]
pub struct State {
    tab: usize,
    add_open: bool,
    add_error: Option<String>,
    searched: bool,
    filter: usize,
    desc_open: bool,
    pending_unsub: Option<i64>,
    /// The user went back to the list of shows; until then the first show's detail opens by
    /// itself.
    browsing_list: bool,
    entered: Option<Instant>,
    selected_at: Option<Instant>,
    /// The open show's id and description, and its plain text.
    desc: (i64, String, String),
    /// Episode indices passing the filters, with the key they were built for.
    cache_key: u64,
    cache_idx: Rc<Vec<usize>>,
    cache_unplayed: usize,
    cache_downloaded: usize,
    shows_scroll: UniformListScrollHandle,
    episodes_scroll: UniformListScrollHandle,
    results_scroll: UniformListScrollHandle,
    fields: Option<Fields>,
}

fn ensure_fields(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    if app.views.podcasts.fields.is_some() {
        return;
    }
    let (add_url, search, episodes) = (
        InputField::new(cx),
        InputField::new(cx),
        InputField::new(cx),
    );
    let subscriptions = vec![
        cx.subscribe(&add_url.state(), |app, _, _: &TextChanged, cx| {
            app.views.podcasts.add_error = None;
            cx.notify();
        }),
        cx.subscribe(&search.state(), |_, _, _: &TextChanged, cx| cx.notify()),
        cx.subscribe(&episodes.state(), |_, _, _: &TextChanged, cx| cx.notify()),
    ];
    app.views.podcasts.fields = Some(Fields {
        add_url,
        search,
        episodes,
        _subscriptions: subscriptions,
    });
}

fn fields(app: &AulosApp) -> &Fields {
    app.views
        .podcasts
        .fields
        .as_ref()
        .expect("fields exist after ensure_fields")
}

/// The route was entered: start loading what the page needs.
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    ensure_fields(app, cx);
    let st = &mut app.views.podcasts;
    st.entered = Some(Instant::now());
    st.browsing_list = false;
    // An unsubscribe armed on an earlier visit must be armed again.
    st.pending_unsub = None;
    let load = app.session.podcasts.load();
    app.run(load, cx);
    // Empty lists show skeletons for a moment: repaint when that moment is over.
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

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn selected_show(pod: &PodcastsState) -> Option<&Podcast> {
    pod.selected
        .and_then(|id| pod.podcasts.iter().find(|p| p.id == id))
}

pub fn render(app: &mut AulosApp, _window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement {
    ensure_fields(app, cx);
    // The page opens on the first show's episodes; Back reaches the list.
    let st = &app.views.podcasts;
    if st.tab == TAB_SUBSCRIPTIONS
        && !st.browsing_list
        && app.session.podcasts.selected.is_none()
        && let Some(first) = app.session.podcasts.podcasts.first().map(|p| p.id)
    {
        select(app, first, cx);
    }

    let pal = app.pal;
    let pad = app.page_pad();
    let tab = app.views.podcasts.tab;
    let detail = tab == TAB_SUBSCRIPTIONS && selected_show(&app.session.podcasts).is_some();
    let this = cx.entity();

    // -- header -----------------------------------------------------------------------------
    let tab_labels = [
        aulos_core::fl!("subscriptions"),
        aulos_core::fl!("podcast-tab-discover"),
    ];
    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(16.0))
        .px(dp(pad))
        .mt(dp(4.0));
    if detail && !app.compact() {
        header = header.child(
            IconButton::ghost("pod-back", Icon::CaretLeft, cx)
                .size(30.0, 17.0)
                .tip(aulos_core::fl!("podcasts-all-shows"))
                .on_click(cx.listener(|app, _, _, cx| back(app, cx))),
        );
    }
    header = header
        .child(page_title(aulos_core::fl!("podcasts"), pal.text).flex_none())
        .child({
            let this = this.clone();
            Segmented::new(
                "pod-tabs",
                [
                    Seg::from(tab_labels[0].as_str()),
                    Seg::from(tab_labels[1].as_str()),
                ],
                tab,
            )
            .height(28.0)
            .on_change(move |i, _, cx| {
                this.update(cx, |app, cx| {
                    app.views.podcasts.tab = i;
                    if detail && i == TAB_DISCOVER {
                        back(app, cx);
                    }
                    cx.notify();
                });
            })
        })
        .child(div().flex_1());
    if !app.session.podcasts.podcasts.is_empty() {
        header = header.child(
            IconButton::ghost("pod-refresh-all", Icon::ArrowClockwise, cx)
                .size(30.0, 16.0)
                .tip(aulos_core::fl!("podcasts-refresh-all-feeds"))
                .on_click(cx.listener(|app, _, _, cx| {
                    let effect = app.session.podcasts.refresh_all();
                    app.run(effect, cx);
                })),
        );
    }
    header = header.child(
        Pill::new(
            "pod-add-by-url",
            aulos_core::fl!("podcast-add-by-url"),
            PillKind::Secondary,
        )
        .icon(Icon::Rss)
        .height(30.0)
        .on_click(cx.listener(|app, _, _, cx| {
            let st = &mut app.views.podcasts;
            st.add_open = !st.add_open;
            st.add_error = None;
            cx.notify();
        })),
    );

    // Title, tabs and buttons wrap onto a second line on a phone instead of clipping.
    let header = if app.compact() {
        header.flex_wrap().gap_y(dp(8.0))
    } else {
        header
    };

    let body = if tab == TAB_DISCOVER {
        discover(app, cx)
    } else if detail {
        show_detail(app, cx)
    } else {
        subscriptions(app, cx)
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(header)
        .children(app.views.podcasts.add_open.then(|| add_form(app, cx)))
        .children(refresh_banner(app, cx))
        .child(div().flex_1().min_h_0().mt(dp(18.0)).child(body))
        .into_any_element()
}

fn add_form(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let compact = app.compact();
    let this = cx.entity();
    let url = div()
        .flex_none()
        .w(if compact {
            gpui::Length::from(gpui::relative(1.0))
        } else {
            gpui::Length::from(dp(380.0))
        })
        .child(
            TextField::new(&fields(app).add_url)
                .placeholder("https://example.com/feed.xml")
                .on_submit(move |_, cx| {
                    this.update(cx, submit_add);
                }),
        );
    let mut form = div()
        .flex()
        .gap(dp(8.0))
        .px(dp(pad))
        .mt(dp(12.0))
        .child(url)
        .child(
            Pill::new(
                "pod-add-subscribe",
                aulos_core::fl!("subscribe"),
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
    if let Some(err) = &app.views.podcasts.add_error {
        form = form.child(
            div()
                .text_size(dp(12.5))
                .text_color(pal.danger)
                .child(err.clone()),
        );
    }
    form.into_any_element()
}

/// "Couldn't refresh N feeds" card with a Retry action, while any subscription's last refresh
/// failed.
fn refresh_banner(app: &AulosApp, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    let pod = &app.session.podcasts;
    let failures = pod.refresh_failures();
    if failures.is_empty() {
        return None;
    }
    let pal = app.pal;
    let n = failures.len();
    let title = aulos_core::fl!("podcasts-refresh-failed-title", count = n);
    let names: Vec<&str> = failures.iter().map(|f| f.podcast.title.as_str()).collect();
    let names = match names.as_slice() {
        [one] => (*one).to_owned(),
        [a, b] => aulos_core::fl!(
            "podcasts-names-two",
            a = (*a).to_owned(),
            b = (*b).to_owned()
        ),
        [a, b, rest @ ..] => aulos_core::fl!(
            "podcasts-names-many",
            a = (*a).to_owned(),
            b = (*b).to_owned(),
            more = (rest.len())
        ),
        [] => String::new(),
    };
    let first = failures[0].reason;
    let mut detail = if failures.iter().all(|f| f.reason == first) {
        aulos_core::fl!(
            "podcasts-refresh-failed-detail",
            names = names.as_str(),
            reason = first
        )
    } else {
        aulos_core::fl!(
            "podcasts-refresh-failed-unreachable",
            names = names.as_str()
        )
    };
    let oldest = failures
        .iter()
        .map(|f| f.podcast.last_refreshed)
        .filter(|t| *t > 0)
        .min();
    if let Some(oldest) = oldest {
        detail.push(' ');
        detail.push_str(&aulos_core::fl!(
            "podcasts-cached-ago",
            age = age_label((now_secs() - oldest).max(0))
        ));
    }
    let retrying = failures
        .iter()
        .any(|f| pod.refreshing.contains(&f.podcast.id));
    let label = if retrying {
        aulos_core::fl!("podcasts-retrying")
    } else {
        aulos_core::fl!("podcast-retry")
    };
    let pad = app.page_pad();
    Some(
        div()
            .px(dp(pad))
            .mt(dp(12.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(dp(12.0))
                    .p(dp(14.0))
                    .rounded(dp(10.0))
                    .bg(pal.danger.opacity(0.08))
                    .border_1()
                    .border_color(pal.danger.opacity(0.3))
                    .child(icon(Icon::WarningCircle, 18.0, false, pal.danger))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(dp(3.0))
                            .child(
                                div()
                                    .text_size(dp(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(dp(13.0))
                                    .text_color(pal.text_2)
                                    .child(detail),
                            ),
                    )
                    .child(
                        Pill::new("pod-retry-refresh", label, PillKind::Secondary)
                            .icon(Icon::ArrowClockwise)
                            .height(30.0)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !retrying {
                                    let effect = app.session.podcasts.retry_failed_refreshes();
                                    app.run(effect, cx);
                                }
                            })),
                    )
                    .child(
                        IconButton::ghost("pod-dismiss-refresh", Icon::X, cx)
                            .size(30.0, 14.0)
                            .tip(aulos_core::fl!("podcasts-dismiss"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.session.podcasts.dismiss_refresh_errors();
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),
    )
}

/// "45 minutes", "3 hours", "2 days": how long ago something was.
fn age_label(secs: i64) -> String {
    match secs {
        s if s < 3_600 => aulos_core::fl!("podcasts-age-minutes", count = (s / 60).max(1)),
        s if s < 86_400 => aulos_core::fl!("podcasts-age-hours", count = (s / 3_600)),
        s => aulos_core::fl!("podcasts-age-days", count = (s / 86_400)),
    }
}

// -- subscriptions ----------------------------------------------------------------------------

fn subscriptions(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let count = app.session.podcasts.podcasts.len();
    if count == 0 {
        if recent(app.views.podcasts.entered) {
            return skeleton_rows(app, 5, 56.0, SHOW_ROW, cx);
        }
        return EmptyState::new(
            Icon::MicrophoneStage,
            aulos_core::fl!("podcasts-none-title"),
            aulos_core::fl!("podcasts-none-body"),
        )
        .action(
            Pill::new(
                "pod-open-discover",
                aulos_core::fl!("podcasts-open-discover"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.podcasts.tab = TAB_DISCOVER;
                cx.notify();
            })),
        )
        .action(
            Pill::new(
                "pod-empty-add",
                aulos_core::fl!("podcast-add-by-url"),
                PillKind::Secondary,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.views.podcasts.add_open = true;
                cx.notify();
            })),
        )
        .into_any_element();
    }
    uniform_list(
        "pod-shows",
        count,
        cx.processor(move |app, range: Range<usize>, _window, cx| {
            range
                .filter_map(|i| show_row(app, i, pad, cx))
                .collect::<Vec<_>>()
        }),
    )
    .track_scroll(&app.views.podcasts.shows_scroll)
    .size_full()
    .into_any_element()
}

fn meta_line(show: &Podcast) -> String {
    let mut meta = show.author.clone();
    if let Some(cadence) = show.cadence {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&cadence_label(cadence));
    }
    meta
}

fn show_row(app: &AulosApp, i: usize, pad: f32, cx: &mut Context<AulosApp>) -> Option<AnyElement> {
    let pal = app.pal;
    let pod = &app.session.podcasts;
    let show = pod.podcasts.get(i)?;
    let id = show.id;
    let mut meta = meta_line(show);
    if show.unplayed_count > 0 {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&aulos_core::fl!(
            "podcast-unplayed-badge",
            count = show.unplayed_count
        ));
    }
    let art = cover(
        app.covers.icon(&show.image_url),
        56.0,
        10.0,
        &show.title,
        pal,
    );
    let trailing = if pod.refreshing.contains(&id) {
        icon(Icon::CircleNotch, 16.0, false, pal.text_3)
    } else {
        icon(Icon::CaretRight, 15.0, false, pal.text_4)
    };
    let row = div()
        .id(("pod-show", i))
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(10.0))
        .cursor_pointer()
        .hover(move |s| s.bg(pal.hover))
        .child(art)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(4.0))
                .child(
                    ellipsis(show.title.clone(), 14.0, pal.text).font_weight(FontWeight::SEMIBOLD),
                )
                .child(ellipsis(meta, 12.5, pal.text_2)),
        )
        .child(
            div()
                .flex_none()
                .w(dp(32.0))
                .flex()
                .justify_center()
                .child(trailing),
        )
        .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
            if !ev.is_right_click() {
                select(app, id, cx);
            }
        }))
        .on_context_menu(cx.entity(), move |_app, _cx| {
            Menu::new()
                .action(
                    Icon::FolderOpen,
                    aulos_core::fl!("podcasts-menu-open"),
                    move |app, _, cx| select(app, id, cx),
                )
                .action(
                    Icon::ArrowClockwise,
                    aulos_core::fl!("podcast-refresh"),
                    move |app, _, cx| {
                        let effect = app.session.podcasts.refresh(id);
                        app.run(effect, cx);
                    },
                )
                .action(
                    Icon::Trash,
                    aulos_core::fl!("podcasts-menu-unsubscribe"),
                    move |app, _, cx| {
                        select(app, id, cx);
                        app.views.podcasts.pending_unsub = Some(id);
                        cx.notify();
                    },
                )
        });
    Some(
        div()
            .w_full()
            .h(dp(SHOW_ROW))
            .flex_none()
            .px(dp(pad))
            .py(dp(2.0))
            .child(row)
            .into_any_element(),
    )
}

// -- show detail ------------------------------------------------------------------------------

fn show_detail(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let Some(show) = selected_show(&app.session.podcasts) else {
        return div().into_any_element();
    };
    let (show_id, description) = (show.id, show.description.clone());
    {
        let st = &mut app.views.podcasts;
        if st.desc.0 != show_id || st.desc.1 != description {
            let plain = plain_text(&description);
            st.desc = (show_id, description, plain);
        }
    }
    refresh_cache(app, cx);

    let pal = app.pal;
    let pad = app.page_pad();
    let compact = app.compact();
    let st = &app.views.podcasts;
    let pod = &app.session.podcasts;

    let labels = [
        aulos_core::fl!("podcast-filter-all"),
        aulos_core::fl!("podcasts-filter-unplayed-count", count = st.cache_unplayed),
        aulos_core::fl!(
            "podcasts-filter-downloaded-count",
            count = st.cache_downloaded
        ),
    ];
    let chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(dp(6.0))
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            Chip::new(("pod-filter", i), label, st.filter == i).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.views.podcasts.filter = i;
                    cx.notify();
                },
            ))
        }));
    let filter_field = div()
        .flex_none()
        .w(if compact {
            gpui::Length::from(gpui::relative(1.0))
        } else {
            gpui::Length::from(dp(220.0))
        })
        .child(
            TextField::new(&fields(app).episodes)
                .placeholder(aulos_core::fl!("podcasts-filter-episodes")),
        );
    let mut filter_row = div()
        .flex()
        .gap(dp(6.0))
        .px(dp(pad))
        .mt(dp(18.0))
        .child(chips);
    filter_row = if compact {
        filter_row.flex_col()
    } else {
        filter_row.flex_row().items_center().child(div().flex_1())
    }
    .child(filter_field);

    let episodes: AnyElement = if pod.episodes.is_empty() {
        if recent(st.selected_at) || pod.refreshing.contains(&show_id) {
            skeleton_rows(app, 5, 36.0, EP_ROW, cx)
        } else {
            EmptyState::new(
                Icon::MicrophoneStage,
                aulos_core::fl!("podcasts-no-episodes-title"),
                aulos_core::fl!("podcasts-no-episodes-body"),
            )
            .action(
                Pill::new(
                    "pod-no-episodes-refresh",
                    aulos_core::fl!("podcast-refresh"),
                    PillKind::Primary,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    let effect = app.session.podcasts.refresh(show_id);
                    app.run(effect, cx);
                })),
            )
            .into_any_element()
        }
    } else if st.cache_idx.is_empty() {
        div()
            .pt(dp(24.0))
            .flex()
            .justify_center()
            .text_size(dp(13.5))
            .text_color(pal.text_2)
            .child(aulos_core::fl!("podcasts-no-episodes-match"))
            .into_any_element()
    } else {
        let idx = Rc::clone(&st.cache_idx);
        let wide = app.width - sidebar::width(app) - 2.0 * pad > 560.0;
        uniform_list(
            "pod-episodes",
            idx.len(),
            cx.processor(move |app, range: Range<usize>, _window, cx| {
                let now = now_secs();
                range
                    .filter_map(|n| episode_row(app, *idx.get(n)?, n, pad, wide, now, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&st.episodes_scroll)
        .size_full()
        .into_any_element()
    };

    div()
        .size_full()
        .flex()
        .flex_col()
        .child(hero(app, cx))
        .child(filter_row)
        .child(div().flex_1().min_h_0().mt(dp(10.0)).child(episodes))
        .into_any_element()
}

/// Rebuilds the filtered episode list when the episodes or filters changed.
fn refresh_cache(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let text = fields(app).episodes.text(cx);
    let pod = &app.session.podcasts;
    let st = &mut app.views.podcasts;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pod.selected.hash(&mut h);
    st.filter.hash(&mut h);
    text.hash(&mut h);
    pod.episodes_generation.hash(&mut h);
    let key = h.finish();
    if key == st.cache_key {
        return;
    }
    st.cache_key = key;
    let filter = match st.filter {
        1 => EpisodeFilter::Unplayed,
        2 => EpisodeFilter::Downloaded,
        _ => EpisodeFilter::All,
    };
    st.cache_idx = Rc::new(
        pod.episodes
            .iter()
            .enumerate()
            .filter(|(_, e)| e.matches(filter, &text))
            .map(|(i, _)| i)
            .collect(),
    );
    st.cache_unplayed = pod.episodes.iter().filter(|e| !e.played).count();
    st.cache_downloaded = pod
        .episodes
        .iter()
        .filter(|e| !e.downloaded_path.is_empty())
        .count();
}

fn hero(app: &AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pal = app.pal;
    let pad = app.page_pad();
    let st = &app.views.podcasts;
    let pod = &app.session.podcasts;
    let Some(show) = selected_show(pod) else {
        return div().into_any_element();
    };
    let id = show.id;
    let art = cover(
        app.covers.icon(&show.image_url),
        132.0,
        10.0,
        &show.title,
        pal,
    );

    let mut meta = meta_line(show);
    if !meta.is_empty() {
        meta.push_str(" \u{b7} ");
    }
    meta.push_str(&aulos_core::fl!(
        "podcast-episode-count",
        count = pod.episodes.len()
    ));
    if pod.refreshing.contains(&id) {
        meta.push_str(" \u{b7} ");
        meta.push_str(&aulos_core::fl!("podcast-refreshing"));
    }

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(8.0))
        .mt(dp(2.0));
    if let Some((ep, resume)) = primary_episode(&pod.episodes) {
        let label = if resume {
            aulos_core::fl!("podcasts-continue")
        } else {
            aulos_core::fl!("podcasts-latest")
        };
        let ep_id = ep.id;
        actions = actions.child(
            Pill::new("pod-primary", label, PillKind::Primary)
                .icon(Icon::Play)
                .height(30.0)
                .on_click(cx.listener(move |app, _, _, cx| play_episode(app, ep_id, cx))),
        );
    }
    if st.pending_unsub == Some(id) {
        actions = actions
            .child(
                div()
                    .id("pod-unsub-tip")
                    .tooltip(crate::widgets::tip(aulos_core::fl!(
                        "podcasts-unsubscribe-hover"
                    )))
                    .child(
                        Pill::new(
                            "pod-unsubscribe",
                            aulos_core::fl!("podcast-unsubscribe"),
                            PillKind::Danger,
                        )
                        .icon(Icon::Trash)
                        .height(30.0)
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let st = &mut app.views.podcasts;
                            st.pending_unsub = None;
                            // Land on the list, not on another show, after unsubscribing.
                            st.browsing_list = true;
                            if let Some(effect) = app.session.podcasts.unsubscribe(id) {
                                app.run(effect, cx);
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                Pill::new(
                    "pod-unsub-cancel",
                    aulos_core::fl!("podcast-cancel"),
                    PillKind::Ghost,
                )
                .height(30.0)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.views.podcasts.pending_unsub = None;
                    cx.notify();
                })),
            );
    } else {
        actions = actions.child(
            Pill::new(
                "pod-subscribed",
                aulos_core::fl!("podcast-subscribed-badge"),
                PillKind::Secondary,
            )
            .icon(Icon::Check)
            .height(30.0)
            .on_click(cx.listener(move |app, _, _, cx| {
                app.views.podcasts.pending_unsub = Some(id);
                cx.notify();
            })),
        );
    }
    actions = actions.child(
        IconButton::ghost("pod-refresh-this", Icon::ArrowClockwise, cx)
            .size(30.0, 16.0)
            .tip(aulos_core::fl!("podcasts-refresh-this-feed"))
            .on_click(cx.listener(move |app, _, _, cx| {
                let effect = app.session.podcasts.refresh(id);
                app.run(effect, cx);
            })),
    );

    let mut info = div()
        .flex_1()
        .min_w_0()
        .max_w(dp(620.0))
        .flex()
        .flex_col()
        .gap(dp(6.0))
        .child(caps_label(
            aulos_core::fl!("podcasts-show-caps"),
            pal.text_3,
        ))
        .child(
            div()
                .text_size(dp(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
                .child(show.title.clone()),
        )
        .child(div().text_size(dp(13.0)).text_color(pal.text_2).child(meta));
    if !st.desc.2.is_empty() {
        let mut description = div()
            .id("pod-description")
            .text_size(dp(13.0))
            .line_height(dp(19.0))
            .text_color(pal.text_15)
            .cursor_pointer()
            .child(st.desc.2.clone())
            .on_click(cx.listener(|app, _, _, cx| {
                let st = &mut app.views.podcasts;
                st.desc_open = !st.desc_open;
                cx.notify();
            }));
        if !st.desc_open {
            description = description.line_clamp(3);
        }
        info = info.child(description);
    }
    info = info.child(actions);

    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(dp(22.0))
        .px(dp(pad))
        .child(art)
        .child(info)
        .into_any_element()
}

fn episode_row(
    app: &AulosApp,
    i: usize,
    n: usize,
    pad: f32,
    wide: bool,
    now: i64,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let (pal, accent) = (app.pal, app.accent);
    let pod = &app.session.podcasts;
    let e: &Episode = pod.episodes.get(i)?;
    let id = e.id;
    let is_podcast = app
        .session
        .playback
        .current_track
        .as_ref()
        .is_some_and(|c| &*c.provider_id == "podcast");
    let current = pod
        .current_episode_id
        .filter(|cur| is_podcast && *cur == id)
        .map(|_| app.session.playback.is_playing());
    let download = pod.downloading.get(&id);
    let downloading = download.is_some();
    let downloaded = !e.downloaded_path.is_empty();
    let started = !e.played && e.position_ms > 0;
    let fresh = !e.played && e.position_ms == 0 && e.pub_date > 0 && now - e.pub_date < 14 * 86_400;

    // The play disc.
    let play_btn = match current {
        Some(is_playing) => IconButton::new(
            ("pod-ep-play", n),
            if is_playing { Icon::Pause } else { Icon::Play },
            accent.on_fill,
            pal.hover,
        )
        .disc(accent.fill)
        .filled(),
        None if e.played => IconButton::new(
            ("pod-ep-play", n),
            Icon::ArrowCounterClockwise,
            pal.text_3,
            pal.hover,
        )
        .round(),
        None => IconButton::new(("pod-ep-play", n), Icon::Play, pal.text, pal.hover)
            .disc(pal.surface_3)
            .filled(),
    }
    .size(36.0, 14.0)
    .on_click(cx.listener(move |app, _, _, cx| play_episode(app, id, cx)));

    // The title line.
    let title_color = if current.is_some() {
        accent.text
    } else if e.played {
        pal.text_2
    } else {
        pal.text
    };
    let mut title = div().flex().flex_row().items_center().gap(dp(8.0));
    if fresh {
        title = title.child(tag_badge(
            aulos_core::fl!("podcasts-new-badge"),
            accent.on_fill,
            pal.reed,
            gpui::rgba(0),
        ));
    }
    title =
        title.child(ellipsis(e.title.clone(), 13.0, title_color).font_weight(FontWeight::SEMIBOLD));
    let mut meta = e.formatted_pub_date();
    if e.duration_secs > 0 {
        if !meta.is_empty() {
            meta.push_str(" \u{b7} ");
        }
        meta.push_str(&fmt_dur(e.duration_secs));
    }
    let text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(dp(3.0))
        .child(title)
        .child(ellipsis(meta, 12.0, pal.text_2));

    // The status column with its progress rail.
    let status = wide.then(|| {
        let (label, color) = if let Some(dl) = download {
            let text = match dl.fraction() {
                _ if dl.is_cancelling() => aulos_core::fl!("podcasts-ep-cancelling"),
                Some(f) => aulos_core::fl!(
                    "podcasts-ep-downloading-pct",
                    pct = ((f * 100.0).floor() as u32)
                ),
                None => aulos_core::fl!("podcasts-ep-downloading"),
            };
            (text, pal.reed)
        } else if e.played {
            (aulos_core::fl!("podcasts-ep-played"), pal.text_3)
        } else if started {
            let left = (e.duration_secs - e.position_ms / 1000).max(0);
            (
                if e.duration_secs > 0 {
                    aulos_core::fl!("podcast-time-left", time = fmt_dur(left))
                } else {
                    aulos_core::fl!("podcasts-ep-in-progress")
                },
                accent.text,
            )
        } else if e.duration_secs > 0 {
            (
                aulos_core::fl!("podcasts-ep-unplayed-dur", time = fmt_dur(e.duration_secs)),
                pal.text_2,
            )
        } else {
            (aulos_core::fl!("podcasts-ep-unplayed"), pal.text_2)
        };
        let mut col = div()
            .flex_none()
            .w(dp(160.0))
            .flex()
            .flex_col()
            .gap(dp(6.0))
            .child(
                div()
                    .truncate()
                    .font_family(font_mono())
                    .text_size(dp(11.5))
                    .text_color(color)
                    .child(label),
            );
        if downloading || started || e.played {
            let (frac, fill) = if let Some(dl) = download {
                (dl.fraction().unwrap_or(0.0), pal.reed)
            } else if e.played {
                (e.progress_fraction(), pal.text_5)
            } else {
                (e.progress_fraction(), accent.fill)
            };
            col = col.child(progress_bar(frac, 3.0, fill, pal.track));
        } else {
            col = col.child(div().h(dp(3.0)));
        }
        col
    });

    // The download column.
    let (dl_icon, dl_color, dl_filled, dl_tip) = if downloading {
        (
            Icon::XCircle,
            pal.reed,
            false,
            aulos_core::fl!("podcasts-cancel-download"),
        )
    } else if downloaded {
        (
            Icon::CheckCircle,
            pal.text_2,
            true,
            aulos_core::fl!("podcasts-downloaded-remove"),
        )
    } else {
        (
            Icon::DownloadSimple,
            pal.text_3,
            false,
            aulos_core::fl!("podcasts-download-offline"),
        )
    };
    let dl_btn = IconButton::new(("pod-ep-dl", n), dl_icon, dl_color, pal.text.opacity(0.06))
        .size(36.0, 17.0)
        .round()
        .tip(dl_tip)
        .on_click(cx.listener(move |app, _, _, cx| {
            if downloading {
                app.session.podcasts.cancel_download(id);
                cx.notify();
            } else if downloaded {
                delete_download(app, id, cx);
            } else {
                start_download(app, id, cx);
            }
        }));
    let dl_btn = if dl_filled { dl_btn.filled() } else { dl_btn };

    let played = e.played;
    let row = div()
        .id(("pod-ep", n))
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(8.0))
        .cursor_pointer()
        .hover(move |s| s.bg(pal.hover))
        .child(play_btn)
        .child(text)
        .children(status)
        .child(dl_btn)
        .on_click(cx.listener(move |app, ev: &ClickEvent, _, cx| {
            if !ev.is_right_click() {
                play_episode(app, id, cx);
            }
        }))
        .on_context_menu(cx.entity(), move |_app, _cx| {
            let mut menu = Menu::new()
                .action(
                    Icon::Play,
                    if current.is_some() {
                        aulos_core::fl!("podcasts-play-pause")
                    } else {
                        aulos_core::fl!("play")
                    },
                    move |app, _, cx| play_episode(app, id, cx),
                )
                .action(
                    if played {
                        Icon::ArrowCounterClockwise
                    } else {
                        Icon::Check
                    },
                    if played {
                        aulos_core::fl!("podcasts-mark-unplayed")
                    } else {
                        aulos_core::fl!("podcasts-mark-played")
                    },
                    move |app, _, cx| {
                        let effect = app.session.podcasts.toggle_played(id);
                        app.run(effect, cx);
                    },
                );
            menu = if downloading {
                menu.action(
                    Icon::XCircle,
                    aulos_core::fl!("podcasts-cancel-download"),
                    move |app, _, cx| {
                        app.session.podcasts.cancel_download(id);
                        cx.notify();
                    },
                )
            } else if downloaded {
                menu.action(
                    Icon::Trash,
                    aulos_core::fl!("podcasts-remove-download"),
                    move |app, _, cx| delete_download(app, id, cx),
                )
            } else {
                menu.action(
                    Icon::DownloadSimple,
                    aulos_core::fl!("podcasts-download"),
                    move |app, _, cx| start_download(app, id, cx),
                )
            };
            menu
        });

    Some(
        div()
            .w_full()
            .h(dp(EP_ROW))
            .flex_none()
            .px(dp(pad))
            .border_t_1()
            .border_color(pal.stroke.opacity(0.6))
            .py(dp(1.0))
            .child(row)
            .into_any_element(),
    )
}

// -- discover ---------------------------------------------------------------------------------

fn discover(app: &mut AulosApp, cx: &mut Context<AulosApp>) -> AnyElement {
    let pad = app.page_pad();
    let this = cx.entity();
    let search = div().px(dp(pad)).child(
        div().w_full().max_w(dp(420.0)).child(
            TextField::new(&fields(app).search)
                .placeholder(aulos_core::fl!("podcasts-search-hint"))
                .leading(Icon::MagnifyingGlass)
                .on_submit(move |_, cx| {
                    this.update(cx, submit_search);
                }),
        ),
    );

    let pod = &app.session.podcasts;
    let results: AnyElement = if pod.search_loading {
        skeleton_rows(app, 6, 48.0, RESULT_ROW, cx)
    } else if let Some(err) = &pod.search_error {
        EmptyState::new(
            Icon::WarningCircle,
            aulos_core::fl!("podcasts-search-failed"),
            err.clone(),
        )
        .error()
        .action(
            Pill::new(
                "pod-search-retry",
                aulos_core::fl!("podcast-retry"),
                PillKind::Primary,
            )
            .on_click(cx.listener(|app, _, _, cx| submit_search(app, cx))),
        )
        .into_any_element()
    } else if pod.search_results.is_empty() {
        if app.views.podcasts.searched {
            EmptyState::new(
                Icon::MagnifyingGlass,
                aulos_core::fl!("podcast-no-results"),
                aulos_core::fl!("podcasts-no-shows-body"),
            )
            .into_any_element()
        } else {
            EmptyState::new(
                Icon::MicrophoneStage,
                aulos_core::fl!("podcasts-discover-title"),
                aulos_core::fl!("podcasts-discover-body"),
            )
            .into_any_element()
        }
    } else {
        let count = pod.search_results.len();
        uniform_list(
            "pod-results",
            count,
            cx.processor(move |app, range: Range<usize>, _window, cx| {
                range
                    .filter_map(|i| result_row(app, i, pad, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&app.views.podcasts.results_scroll)
        .size_full()
        .into_any_element()
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(search)
        .child(div().flex_1().min_h_0().mt(dp(14.0)).child(results))
        .into_any_element()
}

fn result_row(
    app: &AulosApp,
    i: usize,
    pad: f32,
    cx: &mut Context<AulosApp>,
) -> Option<AnyElement> {
    let pal = app.pal;
    let pod = &app.session.podcasts;
    let r = pod.search_results.get(i)?;
    let subscribed = pod.podcasts.iter().any(|s| s.feed_url == r.feed_url);
    let art = cover(app.covers.icon(&r.image), 48.0, 8.0, &r.title, pal);
    let button = if subscribed {
        Pill::new(
            ("pod-result-sub", i),
            aulos_core::fl!("podcast-subscribed-badge"),
            PillKind::Secondary,
        )
        .icon(Icon::Check)
        .height(30.0)
    } else {
        let url = r.feed_url.clone();
        Pill::new(
            ("pod-result-sub", i),
            aulos_core::fl!("subscribe"),
            PillKind::Primary,
        )
        .icon(Icon::Plus)
        .height(30.0)
        .on_click(cx.listener(move |app, _, _, cx| subscribe(app, url.clone(), cx)))
    };
    let row = div()
        .size_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(dp(14.0))
        .px(dp(8.0))
        .rounded(dp(10.0))
        .hover(move |s| s.bg(pal.hover))
        .child(art)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(dp(3.0))
                .child(ellipsis(r.title.clone(), 13.5, pal.text).font_weight(FontWeight::SEMIBOLD))
                .child(ellipsis(r.author.clone(), 12.0, pal.text_2)),
        )
        .child(button);
    Some(
        div()
            .w_full()
            .h(dp(RESULT_ROW))
            .flex_none()
            .px(dp(pad))
            .py(dp(2.0))
            .child(row)
            .into_any_element(),
    )
}

// -- shared bits ------------------------------------------------------------------------------

/// Loading placeholders: `n` rows of `art`-sized discs/blocks and two text bars.
fn skeleton_rows(
    app: &AulosApp,
    n: usize,
    art: f32,
    row_h: f32,
    cx: &mut Context<AulosApp>,
) -> AnyElement {
    let pad = app.page_pad();
    let radius = if art <= 36.0 { art / 2.0 } else { 10.0 };
    div()
        .size_full()
        .px(dp(pad))
        .children((0..n).map(|i| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(dp(14.0))
                .h(dp(row_h))
                .px(dp(8.0))
                .opacity(1.0 - i as f32 * 0.12)
                .child(
                    div()
                        .flex_none()
                        .w(dp(art))
                        .h(dp(art))
                        .rounded(dp(radius))
                        .overflow_hidden()
                        .child(skeleton(("pod-sk-art", i), None, art, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(dp(6.0))
                        .child(skeleton(("pod-sk-a", i), Some(0.5), 12.0, cx))
                        .child(skeleton(("pod-sk-b", i), Some(0.28), 10.0, cx)),
                )
        }))
        .into_any_element()
}

fn cadence_label(cadence: Cadence) -> String {
    match cadence {
        Cadence::Daily => aulos_core::fl!("podcasts-cadence-daily"),
        Cadence::TwiceWeekly => aulos_core::fl!("podcasts-cadence-twice-weekly"),
        Cadence::Weekly => aulos_core::fl!("podcasts-cadence-weekly"),
        Cadence::Biweekly => aulos_core::fl!("podcasts-cadence-biweekly"),
        Cadence::Monthly => aulos_core::fl!("podcasts-cadence-monthly"),
    }
}

fn fmt_dur(secs: i64) -> String {
    let mins = secs / 60;
    if mins >= 60 {
        aulos_core::fl!(
            "podcasts-dur-hm",
            h = (mins / 60),
            m = format!("{:02}", mins % 60)
        )
    } else if mins > 0 {
        aulos_core::fl!("podcasts-dur-m", m = mins)
    } else {
        aulos_core::fl!("podcasts-dur-s", s = secs)
    }
}

/// Feed descriptions are often HTML: drop tags and decode the common entities.
fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut chars = html.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // A lone "<" ("a < b") is text; a tag starts with a letter, "/" or "!".
            '<' if !in_tag
                && chars
                    .peek()
                    .is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!')) =>
            {
                in_tag = true
            }
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let mut decoded = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(at) = rest.find('&') {
        decoded.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest
            .find(';')
            .filter(|&end| end <= 10)
            .and_then(|end| entity_char(&rest[1..end]).map(|c| (c, end)));
        match entity {
            Some((c, end)) => {
                decoded.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                decoded.push('&');
                rest = &rest[1..];
            }
        }
    }
    decoded.push_str(rest);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The character a named or numeric entity (without `&` and `;`) stands for.
fn entity_char(name: &str) -> Option<char> {
    match name {
        "nbsp" => Some(' '),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "amp" => Some('&'),
        _ => {
            let num = name.strip_prefix('#')?;
            let code = match num.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => num.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

// -- actions ----------------------------------------------------------------------------------

fn reset_show_ui(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.views.podcasts.filter = 0;
    app.views.podcasts.desc_open = false;
    app.views.podcasts.pending_unsub = None;
    fields(app).episodes.clear(cx);
}

fn select(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    app.views.podcasts.tab = TAB_SUBSCRIPTIONS;
    reset_show_ui(app, cx);
    app.views.podcasts.selected_at = Some(Instant::now());
    let effect = app.session.podcasts.select(id);
    app.run(effect, cx);
}

/// Whether a show's episode list is open (phone: the toolbar's back chevron closes it).
pub fn detail_open(app: &AulosApp) -> bool {
    app.views.podcasts.tab == TAB_SUBSCRIPTIONS && selected_show(&app.session.podcasts).is_some()
}

pub fn close_detail(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    back(app, cx);
}

fn back(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    app.session.podcasts.close_show();
    app.views.podcasts.browsing_list = true;
    reset_show_ui(app, cx);
    cx.notify();
}

fn start_download(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let effect = app.session.podcasts.download(id);
    app.run(effect, cx);
}

fn delete_download(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let effect = app.session.podcasts.delete_download(id);
    app.run(effect, cx);
}

fn submit_search(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let query = fields(app).search.text(cx).trim().to_owned();
    if query.is_empty() {
        return;
    }
    if super::home::url_has_scheme(&query, "http") || super::home::url_has_scheme(&query, "https") {
        subscribe(app, query, cx);
        return;
    }
    app.views.podcasts.searched = true;
    let effect = app.session.podcasts.search(query);
    app.run(effect, cx);
}

fn submit_add(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let url = fields(app).add_url.text(cx).trim().to_owned();
    subscribe(app, url, cx);
}

fn subscribe(app: &mut AulosApp, url: String, cx: &mut Context<AulosApp>) {
    match app.session.podcasts.subscribe(url) {
        Ok(effect) => {
            app.run(effect, cx);
            app.toast(aulos_core::fl!("podcasts-subscribing-toast"), cx);
            let st = &mut app.views.podcasts;
            st.add_open = false;
            st.add_error = None;
            fields(app).add_url.clear(cx);
        }
        Err(UrlError::Empty) => {
            app.views.podcasts.add_error = Some(aulos_core::fl!("podcast-add-url-required"));
        }
        Err(UrlError::NotHttp) => {
            app.views.podcasts.add_error = Some(aulos_core::fl!("podcast-add-url-invalid"));
        }
    }
    cx.notify();
}

/// Plays an episode of the open show (toggling it when already current), resuming from its
/// saved position.
fn play_episode(app: &mut AulosApp, id: i64, cx: &mut Context<AulosApp>) {
    let decision = app
        .session
        .podcasts
        .episode_playback(id, app.session.playback.current_track.as_ref());
    match decision {
        None => {}
        Some(EpisodePlayback::Toggle) => app.toggle_play(cx),
        Some(EpisodePlayback::Play {
            episode_id,
            track,
            resume,
        }) => {
            let play = app.session.play_tracks(vec![*track], 0);
            app.run(play, cx);
            app.session.podcasts.start_episode(episode_id, resume);
            if let Some(at) = resume {
                let seek = app.session.seek_to(at);
                app.run(seek, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn plain_text_strips_tags_and_keeps_lone_angle() {
        assert_eq!(plain_text("<p>a < b</p><br/>c"), "a < b c");
        assert_eq!(plain_text("1<2 and 3>2"), "1<2 and 3>2");
    }

    #[test]
    fn plain_text_decodes_entities() {
        assert_eq!(
            plain_text("Tom &amp; Jerry&#39;s &#x41;&#66; &lt;b&gt;"),
            "Tom & Jerry's AB <b>"
        );
        assert_eq!(plain_text("&amp;lt; &bogus; &"), "&lt; &bogus; &");
    }
}
