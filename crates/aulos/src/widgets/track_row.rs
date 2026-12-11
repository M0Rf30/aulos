//! The 36 dp track row shared by every track list (songs, album/artist/genre detail, playlists,
//! folders...) and its 32 dp column header.
//!
//! ```ignore
//! TrackHeader::new(Columns::songs(app.class), "#", pal).sorted(Some(SortField::Title))
//!     .on_sort(cx.processor(|app, f, _, cx| ...));
//! TrackRow::new(("song", i), &track, (i + 1).to_string(), cols, pal, accent)
//!     .current(is_current).selected(is_selected)
//!     .on_click(cx.listener(move |app, e: &ClickEvent, window, cx| {
//!         if e.click_count() >= 2 { app.play_... }
//!     }))
//!     .on_favorite(...).on_rate(...).on_more(...)
//! ```
//! Put the rows in a `list::uniform_rows` for long lists.

use aulos_core::format::format_duration;
use aulos_core::library::Track;
use aulos_core::library::state::SortField;
use gpui::ColorExt as _;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, RenderOnce, Rgba, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use super::badge::quality_badge;
use super::gesture;
use super::icon::{Icon, icon};
use crate::theme::{Accent, FiguresExt, Palette, Quality, WidthClass, dp, font_mono, radius, size};

pub const ROW_HEIGHT: f32 = 36.0;
/// The two-line phone row.
pub const PHONE_ROW_HEIGHT: f32 = size::TRACK_ROW_COMPACT;
pub const PHONE_THUMB: f32 = 44.0;
pub const HEADER_HEIGHT: f32 = 32.0;
const NUM_W: f32 = 28.0;
const QUALITY_W: f32 = 54.0;
const HEART_W: f32 = 20.0;
const RATING_W: f32 = 72.0;
const TIME_W: f32 = 56.0;
const GAP: f32 = 12.0;
const PAD: f32 = 10.0;

/// Height of a track row for a layout class (two lines on compact/touch layouts).
pub fn row_height(touch: bool) -> f32 {
    if touch { PHONE_ROW_HEIGHT } else { ROW_HEIGHT }
}

/// What leads a phone track row and what its second line says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phone {
    /// A cover thumbnail, then "Artist · Album" (library lists).
    Cover,
    /// The track number, then the artist (an album's own track list).
    Numbered,
}

/// Which columns a list shows. The number is always the first (28 dp) column.
#[derive(Clone, Copy, Debug)]
pub struct Columns {
    pub artist: bool,
    pub album: bool,
    pub quality: bool,
    pub rating: bool,
    /// The phone layout's row shape.
    pub phone: Phone,
}

impl Columns {
    /// The Songs layout: everything on wide windows; no artist/rating when narrow; on phones
    /// just title, heart and time.
    pub fn songs(class: WidthClass) -> Self {
        Self {
            artist: class == WidthClass::Expanded,
            album: class != WidthClass::Compact,
            quality: class != WidthClass::Compact,
            rating: class == WidthClass::Expanded,
            phone: Phone::Cover,
        }
    }

    /// Track lists inside an album detail (title, quality, heart, rating, time).
    pub fn album_detail(class: WidthClass) -> Self {
        Self {
            artist: false,
            album: false,
            quality: class != WidthClass::Compact,
            rating: class == WidthClass::Expanded,
            phone: Phone::Numbered,
        }
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type PressHandler = Box<dyn Fn(Point<Pixels>, &mut Window, &mut App) + 'static>;
type RateHandler = Box<dyn Fn(u8, &mut Window, &mut App) + 'static>;
type SortHandler = Box<dyn Fn(SortField, &mut Window, &mut App) + 'static>;

/// A flexible column: `grow` shares the row's spare width in proportion.
fn flex_cell(grow: f32) -> gpui::Div {
    let mut cell = div()
        .min_w_0()
        .flex_basis(gpui::relative(0.0))
        .overflow_hidden();
    cell.style().flex_grow = Some(grow);
    cell.style().flex_shrink = Some(1.0);
    cell
}

fn fixed_cell(width: f32) -> gpui::Div {
    div().flex_none().w(dp(width))
}

fn column_grows(cols: Columns) -> (f32, f32, f32) {
    let both = cols.artist && cols.album;
    (1.6, 1.1, if both { 1.1 } else { 1.0 })
}

/// The column header; `sorted` makes TITLE / ARTIST / ALBUM / clock clickable (the active
/// one is marked with a caret).
#[derive(IntoElement)]
pub struct TrackHeader {
    cols: Columns,
    number: SharedString,
    pal: Palette,
    sorted: Option<SortField>,
    on_sort: Option<SortHandler>,
}

impl TrackHeader {
    pub fn new(cols: Columns, number_label: impl Into<SharedString>, pal: Palette) -> Self {
        Self {
            cols,
            number: number_label.into(),
            pal,
            sorted: None,
            on_sort: None,
        }
    }

    pub fn sorted(mut self, field: Option<SortField>) -> Self {
        self.sorted = field;
        self
    }

    pub fn on_sort(mut self, handler: impl Fn(SortField, &mut Window, &mut App) + 'static) -> Self {
        self.on_sort = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for TrackHeader {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let pal = self.pal;
        let sortable = self.sorted.is_some() && self.on_sort.is_some();
        let on_sort = std::rc::Rc::new(self.on_sort);
        let sorted = self.sorted;
        // A header cell; clickable (and caret-marked when active) on a sortable header.
        let cell = move |base: gpui::Div, content: AnyElement, field: SortField| -> AnyElement {
            let active = sorted.map_or(field == SortField::Title, |s| s == field);
            let handler = on_sort.clone();
            let el = base
                .id(("sort", field as usize))
                .flex()
                .items_center()
                .gap(dp(4.0))
                .text_color(if active { pal.text } else { pal.text_3 })
                .child(content)
                .children((sortable && active).then(|| icon(Icon::CaretUp, 10.0, false, pal.text)));
            if sortable {
                el.cursor_pointer()
                    .hover(move |s| s.text_color(pal.text))
                    .on_click(move |_, window, cx| {
                        if let Some(h) = handler.as_ref() {
                            h(field, window, cx);
                        }
                    })
                    .into_any_element()
            } else {
                el.into_any_element()
            }
        };
        let text = |t: String| t.into_any_element();
        let (g_title, g_artist, g_album) = column_grows(self.cols);
        let plain = |base: gpui::Div, text: String| {
            base.flex()
                .items_center()
                .text_color(pal.text_3)
                .child(text)
        };
        let clock_active = sorted == Some(SortField::Duration);
        let time = cell(
            fixed_cell(TIME_W).justify_end(),
            icon(
                Icon::Clock,
                13.0,
                false,
                if clock_active { pal.text } else { pal.text_3 },
            )
            .into_any_element(),
            SortField::Duration,
        );
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(dp(HEADER_HEIGHT))
            .px(dp(PAD))
            .gap(dp(GAP))
            .border_b_1()
            .border_color(pal.line)
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(dp(11.0))
            .child(
                fixed_cell(NUM_W)
                    .flex()
                    .justify_end()
                    .text_color(pal.text_3)
                    .child(self.number),
            )
            .child(cell(
                flex_cell(g_title),
                text(aulos_core::fl!("widgets-column-title").to_uppercase()),
                SortField::Title,
            ))
            .children(self.cols.artist.then(|| {
                cell(
                    flex_cell(g_artist),
                    text(aulos_core::fl!("widgets-column-artist").to_uppercase()),
                    SortField::Artist,
                )
            }))
            .children(self.cols.album.then(|| {
                cell(
                    flex_cell(g_album),
                    text(aulos_core::fl!("widgets-column-album").to_uppercase()),
                    SortField::Album,
                )
            }))
            .children(self.cols.quality.then(|| {
                plain(
                    fixed_cell(QUALITY_W),
                    aulos_core::fl!("widgets-column-quality").to_uppercase(),
                )
            }))
            .child(fixed_cell(HEART_W))
            .children(self.cols.rating.then(|| {
                plain(
                    fixed_cell(RATING_W),
                    aulos_core::fl!("widgets-column-rating").to_uppercase(),
                )
            }))
            .child(time)
    }
}

/// One track row. Clicks: `on_click` gets every click (check `click_count()` for double-click
/// play); the heart, stars and "..." have their own handlers; a right click calls
/// `on_context_menu`.
#[derive(IntoElement)]
pub struct TrackRow {
    id: ElementId,
    number: SharedString,
    title: SharedString,
    artist: SharedString,
    album: SharedString,
    quality: Option<Quality>,
    favorite: bool,
    rating: u8,
    duration: String,
    cols: Columns,
    pal: Palette,
    accent: Accent,
    height: f32,
    current: bool,
    selected: bool,
    on_click: Option<ClickHandler>,
    on_favorite: Option<ClickHandler>,
    on_rate: Option<RateHandler>,
    on_more: Option<ClickHandler>,
    on_context_menu: Option<PressHandler>,
    phone: Option<PhoneRow>,
}

/// The phone layout's content of a row: the lead (cover) and the second line.
struct PhoneRow {
    thumb: Option<AnyElement>,
    subtitle: SharedString,
}

impl TrackRow {
    pub fn new(
        id: impl Into<ElementId>,
        track: &Track,
        number: impl Into<SharedString>,
        cols: Columns,
        pal: Palette,
        accent: Accent,
    ) -> Self {
        Self {
            id: id.into(),
            number: number.into(),
            title: track.title.clone().into(),
            artist: track.artist.clone().into(),
            album: track.album.clone().into(),
            quality: Quality::of(track),
            favorite: track.is_favorite,
            rating: track.rating.unwrap_or(0),
            duration: format_duration(track.duration.as_secs()),
            cols,
            pal,
            accent,
            height: ROW_HEIGHT,
            current: false,
            selected: false,
            on_click: None,
            on_favorite: None,
            on_rate: None,
            on_more: None,
            on_context_menu: None,
            phone: None,
        }
    }

    /// The two-line phone row: `thumb` (or the track number when `None`) leads, `subtitle`
    /// is the second line, and a 48 dp "⋮" opens the track menu (`on_more`).
    pub fn phone(mut self, thumb: Option<AnyElement>, subtitle: impl Into<SharedString>) -> Self {
        self.phone = Some(PhoneRow {
            thumb,
            subtitle: subtitle.into(),
        });
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// The playing track: accent tint, note instead of the number.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, h: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(h));
        self
    }

    pub fn on_favorite(mut self, h: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_favorite = Some(Box::new(h));
        self
    }

    pub fn on_rate(mut self, h: impl Fn(u8, &mut Window, &mut App) + 'static) -> Self {
        self.on_rate = Some(Box::new(h));
        self
    }

    /// The "..." trigger (shown on hover).
    pub fn on_more(mut self, h: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_more = Some(Box::new(h));
        self
    }

    /// Right click or long press on the row (open the track menu at that point).
    pub fn on_context_menu(
        mut self,
        h: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_context_menu = Some(Box::new(h));
        self
    }
}

/// A small icon-sized click target that does not let the row below it see the click.
fn hit(id: impl Into<ElementId>, width: f32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(dp(width))
        .h_full()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl TrackRow {
    /// The two-line phone row (no table columns, a visible "⋮").
    fn render_phone(mut self, phone: PhoneRow) -> AnyElement {
        let (pal, accent) = (self.pal, self.accent);
        let current = self.current;
        let rid = self.id.clone();
        let lead = match phone.thumb {
            Some(thumb) => thumb,
            None => {
                let color = if current { accent.text } else { pal.text_3 };
                div()
                    .flex_none()
                    .w(dp(28.0))
                    .flex()
                    .justify_center()
                    .text_size(dp(13.0))
                    .text_color(color)
                    .figures(true)
                    .child(self.number.clone())
                    .into_any_element()
            }
        };
        let more = {
            let el = hit((rid.clone(), "more"), size::TOUCH)
                .h(dp(size::TOUCH))
                .rounded(dp(size::TOUCH / 2.0))
                .child(icon(Icon::DotsThreeVertical, 22.0, false, pal.text_2));
            match self.on_more.take() {
                Some(h) => el.on_click(h),
                None => el,
            }
        };
        let title_color: Rgba = if current { accent.text } else { pal.text };
        let row = div()
            .id(rid)
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(dp(self.height))
            .pl(dp(PAD))
            .pr(dp(2.0))
            .gap(dp(12.0))
            .rounded(dp(radius::SM))
            .cursor_pointer()
            .child(lead)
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
                            .text_size(dp(15.0))
                            .font_weight(if current {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(title_color)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(dp(13.0))
                            .text_color(pal.text_2)
                            .child(phone.subtitle),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(dp(12.0))
                    .text_color(pal.text_2)
                    .figures(true)
                    .child(self.duration.clone()),
            )
            .child(more);
        Self::finish(
            row,
            (pal, accent),
            current,
            self.selected,
            self.on_click,
            self.on_context_menu,
        )
    }

    /// The row's state tint and its click and context-menu handlers.
    #[allow(clippy::too_many_arguments)]
    fn finish(
        mut row: gpui::Stateful<gpui::Div>,
        (pal, accent): (Palette, Accent),
        current: bool,
        selected: bool,
        on_click: Option<ClickHandler>,
        on_context_menu: Option<PressHandler>,
    ) -> AnyElement {
        row = if current {
            row.bg(accent.row_tint)
        } else if selected {
            row.bg(pal.row_sel)
        } else {
            row.hover(move |s| s.bg(pal.hover))
        };
        if let Some(h) = on_click {
            row = row.on_click(h);
        }
        if let Some(h) = on_context_menu {
            let h = std::rc::Rc::new(h);
            let long = h.clone();
            row = row
                .on_mouse_down(MouseButton::Right, move |e, window, cx| {
                    h(e.position, window, cx);
                })
                .child(gesture::long_press_zone(
                    "row-press",
                    radius::SM,
                    move |at, window, cx| long(at, window, cx),
                ));
        }
        row.into_any_element()
    }
}

impl RenderOnce for TrackRow {
    fn render(mut self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        if let Some(phone) = self.phone.take() {
            return self.render_phone(phone);
        }
        let (pal, accent) = (self.pal, self.accent);
        let (g_title, g_artist, g_album) = column_grows(self.cols);
        let current = self.current;
        let rid = self.id.clone();

        let number = div()
            .relative()
            .flex()
            .items_center()
            .justify_end()
            .child(if current {
                icon(Icon::MusicNotesSimple, 13.0, true, accent.fill).into_any_element()
            } else {
                div()
                    .font_family(font_mono())
                    .text_size(dp(12.0))
                    .text_color(pal.text_3)
                    .group_hover("trk", |s| s.invisible())
                    .child(self.number)
                    .into_any_element()
            })
            .children((!current).then(|| {
                div()
                    .absolute()
                    .right(dp(0.0))
                    .invisible()
                    .group_hover("trk", |s| s.visible())
                    .child(icon(Icon::Play, 12.0, true, pal.text))
            }));

        let favorite = {
            let color = if self.favorite {
                if current { accent.fill } else { pal.text }
            } else {
                pal.text_4
            };
            let el = hit((rid.clone(), "heart"), HEART_W + 6.0)
                .mx(dp(-3.0))
                .child(icon(Icon::Heart, 15.0, self.favorite, color));
            match self.on_favorite {
                Some(h) => el.on_click(h),
                None => el,
            }
        };

        let rating = self.cols.rating.then(|| {
            let on_rate = std::rc::Rc::new(self.on_rate);
            let mut row = fixed_cell(RATING_W).flex().items_center();
            for i in 0..5u8 {
                let on = i < self.rating;
                let current_rating = self.rating;
                let on_rate = on_rate.clone();
                row = row.child(
                    hit((rid.clone(), format!("star-{i}")), 13.0)
                        .text_color(if on { pal.text } else { pal.text_5 })
                        .hover(move |s| if on { s } else { s.text_color(pal.text_2) })
                        .on_click(move |_, window, cx| {
                            if let Some(h) = on_rate.as_ref() {
                                h(if current_rating == i + 1 { 0 } else { i + 1 }, window, cx);
                            }
                        })
                        .child(icon(
                            Icon::Star,
                            12.0,
                            on,
                            if on { pal.text } else { pal.text_5 },
                        )),
                );
            }
            row
        });

        let more = {
            let el = hit((rid.clone(), "more"), 24.0)
                .size(dp(24.0))
                .rounded(dp(12.0))
                .invisible()
                .group_hover("trk", |s| s.visible())
                .text_color(pal.text_3)
                .hover(move |s| s.bg(pal.text.opacity(0.1)))
                .child(icon(Icon::DotsThree, 16.0, false, pal.text_3));
            match self.on_more {
                Some(h) => el.on_click(h),
                None => el,
            }
        };

        let title_color: Rgba = if current { accent.text } else { pal.text };
        let row = div()
            .id(rid.clone())
            .group("trk")
            .flex()
            .flex_row()
            .items_center()
            .flex_none()
            .w_full()
            .h(dp(self.height))
            .px(dp(PAD))
            .gap(dp(GAP))
            .rounded(dp(radius::SM))
            .cursor_pointer()
            .text_size(dp(13.0))
            .child(fixed_cell(NUM_W).child(number))
            .child(
                flex_cell(g_title)
                    .truncate()
                    .font_weight(if current {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(title_color)
                    .child(self.title),
            )
            .children(self.cols.artist.then(|| {
                flex_cell(g_artist)
                    .truncate()
                    .text_color(pal.text_15)
                    .child(self.artist)
            }))
            .children(self.cols.album.then(|| {
                flex_cell(g_album)
                    .truncate()
                    .text_color(pal.text_2)
                    .child(self.album)
            }))
            .children(self.cols.quality.then(|| {
                fixed_cell(QUALITY_W)
                    .flex()
                    .items_center()
                    .children(self.quality.map(|q| quality_badge(q, pal)))
            }))
            .child(fixed_cell(HEART_W).flex().justify_center().child(favorite))
            .children(rating)
            .child(
                fixed_cell(TIME_W)
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(dp(4.0))
                    .child(more)
                    .child(
                        div()
                            .font_family(font_mono())
                            .text_size(dp(12.0))
                            .text_color(pal.text_2)
                            .child(self.duration),
                    ),
            );
        Self::finish(
            row,
            (pal, accent),
            current,
            self.selected,
            self.on_click,
            self.on_context_menu,
        )
    }
}
