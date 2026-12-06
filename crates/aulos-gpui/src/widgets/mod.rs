//! The widget kit: reusable building blocks written against the palette (`cx.pal()`), not against
//! any view. See `PORTING.md` for the catalogue with signatures.

#![allow(unused_imports)]

mod axis_slider;
mod badge;
mod bar;
mod button;
mod cover;
mod drag;
mod icon;
mod input;
mod list;
mod list_row;
mod popup;
mod rating;
mod secret;
mod select;
mod slider;
mod states;
mod text;
mod toggle;
mod tooltip;
mod track_row;

pub use axis_slider::{AxisEvent, AxisSlider};
pub use badge::{keycap, quality_badge, tag_badge};
pub use bar::progress_bar;
pub use button::{BackRow, Button, Chip, ClickHandler, IconButton, Pill, PillKind};
pub use cover::{CoverCache, avatar_tile, cover, placeholder, render_image, seed_colors};
pub use drag::{DragPreview, RowDrag, draggable};
pub use icon::{Icon, icon};
pub use input::{InputCancel, InputField, TextField, bind_keys as bind_input_keys, search_field};
pub use list::uniform_rows;
pub use list_row::ListRow;
pub use popup::{AnchorProbe, ContextMenuExt, render as render_menu};
pub use rating::RatingStars;
pub use secret::SecretField;
pub use select::{Dropdown, OnPick, Seg, Segmented, Tabs};
pub use slider::{Slider, SliderEvent};
pub use states::{EmptyState, loading_state, skeleton};
pub use text::{caps_label, ellipsis, heading, mono, page_title};
pub use toggle::{Checkbox, Radio, Toggle};
pub use tooltip::tip;
pub use track_row::{Columns, HEADER_HEIGHT, ROW_HEIGHT, TrackHeader, TrackRow, row_height};
