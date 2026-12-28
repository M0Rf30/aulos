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
    Role, ScrollStrategy, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window, div, uniform_list,
};
use gpui_ce_elements::editable_text::TextChanged;

use super::{PageKey, sidebar};
use crate::app::AulosApp;
use crate::overlay::{Menu, MenuAnchor};
use crate::theme::{dp, font_mono};
use crate::widgets::{
    Chip, ContextMenuExt, ControlExt, EmptyState, Icon, IconButton, InputField, Pill, PillKind,
    Seg, Segmented, TextField, caps_label, cover, ellipsis, icon, page_title, progress_bar,
    skeleton, tag_badge,
};

mod actions;
mod detail;
mod discover;
mod subscriptions;

use actions::*;
pub use actions::{close_detail, detail_open};
use detail::*;
use discover::*;
use subscriptions::*;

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
