//! The widget kit: reusable building blocks written against the palette (`cx.pal()`), not against
//! any view.

mod a11y;
mod axis_slider;
mod badge;
mod bar;
mod button;
mod cover;
mod drag;
pub mod gesture;
mod icon;
mod input;
mod libkit;
mod list;
mod marquee;
mod popup;
mod rating;
mod secret;
mod select;
pub mod sheet;
mod slider;
mod states;
mod text;
mod toggle;
mod tooltip;
mod track_row;

pub use a11y::ControlExt;
pub use axis_slider::{AxisEvent, AxisSlider};
pub use badge::{keycap, quality_badge, tag_badge};
pub use bar::progress_bar;
pub use button::{BackRow, Chip, IconButton, Pill, PillKind};
pub use cover::{
    CoverCache, avatar_tile, bgra_image, cover, placeholder, render_image, seed_colors, tilt,
    tilt_box_scale, to_bgra,
};
pub use drag::{TouchReorder, TrackDrag, auto_scroll, drop_target, reorderable};
pub use icon::{Icon, icon};
pub use input::{
    EditMenuRequest, InputCancel, InputField, OpenEditMenu, TextField,
    bind_keys as bind_input_keys, search_field,
};
pub use libkit::{
    RowClick, Subtitle, TrackAt, artist_line, avatar, brand_mark, cover_scrim, cover_track_row,
    current_key, diagonal, hero_gradient, more_trigger, phone_more, picked, play_disc, quality_of,
    row_click, scanning_banner, section_title, selection_bar, title_count, track_row,
};
pub use list::uniform_rows;
pub use marquee::{Marquee, Part, dotted, text_width};
pub use popup::{AnchorProbe, ContextMenuExt, render as render_menu};
pub use rating::RatingStars;
pub use secret::SecretField;
pub use select::{Dropdown, Seg, Segmented};
pub use slider::{Slider, SliderEvent, bind_keys as bind_slider_keys};
pub use states::{EmptyState, skeleton};
pub use text::{caps_label, ellipsis, mono, page_title};
pub use toggle::Toggle;
pub use tooltip::tip;
pub use track_row::{Columns, HEADER_HEIGHT, Phone, TrackHeader, TrackRow, row_height};
