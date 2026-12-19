# Aulos front end (gpui-ce)

The shell, navigation, overlays and widget kit are shared; each page lives in one
`src/views/<page>.rs` and may add widgets of its own under `src/widgets/`. Fluent keys are used as
`aulos_core::fl!("key")` (literals only; strings in `i18n/en/aulos.ftl`).

Entry points: `src/main.rs` (desktop binary, calls `aulos_app::run`), `src/lib.rs` (the modules and
`run`; Android's `android_main` in `src/android` and the browser entry are added there).

## Build and check

```
nice cargo clippy -j4 -p aulos --all-targets -- -D warnings
cargo fmt --all
nice cargo test -j4 -p aulos
nice cargo run -j4 -p aulos
```
Dead code is not allowed anywhere: clippy runs with `-D warnings`, so an unused item fails the build.

## The page contract (`views/mod.rs`)

Each page module exposes:

```rust
#[derive(Default)] pub struct State { .. }            // UI-only; reachable as app.views.<page>
pub fn enter(app: &mut AulosApp, cx: &mut Context<AulosApp>);                      // route entered
pub fn render(app: &mut AulosApp, window: &mut Window, cx: &mut Context<AulosApp>) -> AnyElement;
pub fn on_key(app: &mut AulosApp, key: PageKey, cx: &mut Context<AulosApp>);       // Up/Down/Confirm
```
Dispatch (`enter`, `render_page`, `on_key`, the offline `source_card`) is already wired in
`views/mod.rs`; a page serving several routes (`albums` = `Albums` + `Album(key)`, `artists`,
`genres`) reads `app.route`. `render` returns the area under the toolbar and runs every frame:
use `uniform_list` (via `widgets::uniform_rows`) for long lists, clone only what rows need.

Cross-page functions other code already calls (keep their signatures):
`home::play_shuffled`, `playlists::{open,is_open,begin_create}` (+ `State.sel`),
`settings::{open_section,open_subsonic_editor,pump,allow_pending_folders,notify_folders_needing_access}`,
`tagger::{open_tracks,pump}` (`State.pending` holds the request to consume in `enter`/`pump`),
`menus::*`, `sources::*`, `overlays::{confirm_switch,on_connect_failed}`.
`pump(app, cx)` runs after every session event: use it to react to events.

## Geometry and zoom

All lengths are `dp(v)` (`theme::dp`, rems; UI zoom scales the whole window). Never use `px(..)` for
layout. `app.width` is the window width in dp; `app.class` (`WidthClass::{Compact,Medium,Expanded}`),
`app.narrow()` (< 1040), `app.compact()` (< 640), `app.page_pad()` (16/24/32).
Colours: `app.pal` (neutrals), `app.accent` (`fill`, `on_fill`, `text`, `row_tint`, animates with the
cover). Inside `RenderOnce` widgets use `cx.pal()` / `cx.accent()` (`ThemeExt`). Colours are
`gpui::Rgba` (palette crate): use `gpui::ColorExt as _` for `.opacity(a)`, `gpui::rgb_to_hsla` for Hsla.

Desktop look (`system_look`, Linux): the Settings portal's palette, accent, text scale and fonts, a
`SystemLook` global kept current by `portal::start`. The text scale multiplies the rem size and the
installed `font-name` / `monospace-font-name` families replace Geist (`theme::font()` /
`font_mono()`, never the constants); the palette and accent only replace Aulos' own
(`Palette::from_system`, `Accent::from_system`) with "Follow system colours" on. Radii are the
shared Mandara set (`radius::{XS,SM,MD,LG}` = 4/6/8/12).

## Session actions

Everything goes through `aulos_core::Session`:
```rust
let update = app.session.play_tracks(tracks, 0);   // returns PlaybackUpdate / Effect / SessionUpdate
app.run(update, cx);                               // spawns the effect, shows notices, drops covers…
```
Helpers on `AulosApp`: `play_album`, `toggle_play`, `next_track`, `previous_track`, `stop`,
`toggle_shuffle`, `cycle_repeat`, `toggle_mute`, `toggle_favorite(&track, cx)`, `rate(&track, stars, cx)`,
`navigate(route, cx)`, `go_back/go_forward`, `set_visualizer`, `open_sheet/close_sheet/toggle_sheet`,
`set_ui_scale`, `set_theme_mode`, `set_language`, `set_tint_ui_with_cover`, `set_follow_system_colors`. Session notices become toasts
automatically (`notify.rs`). Session events arrive in `AulosApp::apply_incoming` (then `pump`s run).

Covers: `app.covers.thumb(cover_key, &app.session.library.covers, cx) -> Option<Arc<Image>>`;
`app.covers.photo(name)` / `icon(url)` for artist photos and online icons (filled by `run`).

## Menus, dialogs, sheets, toasts

```rust
// context menu: right click anywhere interactive
div().id(..).on_context_menu(cx.entity(), move |app, _cx| menus::track_menu(app, &track, None))
// menu below a trigger (a "…" button): draw AnchorProbe::element() inside the trigger, then
let at = probe.bounds();  app.open_menu(menu, MenuAnchor::Below(at), window, cx);
// custom menu
Menu::new().heading("x").action(Some(Icon::Play), "Play", |app, window, cx| ..).separator()
    .item(MenuItem::new(None, "Sort").submenu(entries).checked(true).key("⏎"))

app.confirm(title, body, confirm_label, danger, |app, window, cx| .., window, cx);
app.prompt(title, label, hint, submit_label, |app, text, window, cx| .., window, cx);
app.open_dialog(CustomDialog { width, body: Rc::new(|app, window, cx| element) }, window, cx); // page-drawn
app.close_dialog(cx);   // Esc closes dialog > menu > search > sheet > visualizer > back

app.open_sheet(Sheet::Queue | Sheet::Properties, cx);   // bodies: views/queue.rs, views/properties.rs;
                                                          // use chrome::sheet_header(title, meta, actions, &pal, cx)
app.toast(text, cx); app.toast_error(text, cx);
app.toast_rich(Icon::.., prefix, subject, suffix, Some(ToastAction::RestoreStation(station)), cx);
```
Add a toast action by extending `ToastAction` (`toast.rs`) and `toasts::run_action`.
File dialogs (xdg portal; Android: the Storage Access Framework, `android/storage.rs` and `Storage.java`): `app.pick_folder(title, cx, |app, path, cx| ..)`, `pick_file`, `pick_files`
(`Option<dialogs::Filter>`), `save_file(title, name, filter, cx, done)`. On Android a saved file is staged: after writing it, call
`dialogs::commit_save(&path)` (a no-op elsewhere).
Text fields: `InputField::new(cx)` stored in the page `State`; draw `TextField::new(&field)
.placeholder(..).leading(Icon::..).on_submit(|window, cx| ..)`; read `field.text(cx)`,
`set_text`, `clear`, `focus(window, cx)`; observe edits by subscribing to
`gpui_ce_elements::editable_text::TextChanged` on `field.state()`.

## Widget kit (`crate::widgets`)

| Widget | Use |
|---|---|
| `icon(Icon, size, filled, color)`, `Icon::*` | Phosphor glyphs (add variants in `widgets/icon.rs` with the codepoint) |
| `IconButton::new(id, icon, color, hover)` / `::ghost(id, icon, cx)` / `::toggle(id, icon, active, cx)` + `.size(box, glyph) .filled() .round() .disc(fill) .dot(c) .disabled(b) .tip(text) .on_click(\|ev, window, cx\|)` | icon buttons |
| `Button::new(id, label, fill, ink)`, `Pill::new(id, label, PillKind::{Primary,Accent,Secondary,Outline,Ghost,Danger,Active}) .icon() .height() .min_width() .enabled() .on_click()`, `Chip::new(id, label, selected) .trailing(icon)`, `BackRow::new(id, label)` | buttons |
| `Checkbox::new(id, checked)`, `Toggle::new(id, on) .enabled()`, `Radio::new(id, selected)` + `.on_change(\|v, w, cx\|)` / `.on_select` | form controls |
| `Segmented::new(id, [Seg::Label/Icon], selected).on_change(\|i, w, cx\|)`, `Tabs::new(..)` | segmented / underlined tabs |
| `Dropdown::new(id, options, selected, cx.entity(), \|app, index, window, cx\|)` `.prefix("Sort:")` | select (opens an anchored menu) |
| `Slider` (entity, `SliderEvent`) | seek/volume style rails |
| `cover(image, size, radius, seed, pal)`, `placeholder(seed)`, `avatar_tile(name, size, pal)`, `render_image(w, h, rgba)` | artwork |
| `RatingStars::new(id, current, cx).size().on_rate(\|stars, w, cx\|)` | rating |
| `tag_badge`, `quality_badge(Quality::of(&track), pal)`, `keycap`, `progress_bar(frac, h, fill, track)` | badges |
| `page_title`, `heading`, `caps_label`, `mono`, `ellipsis(text, size, color)` | text helpers |
| `EmptyState::new(icon, title, body) .error() .detail() .action(el)`, `loading_state`, `skeleton(id, width, h, cx)` | states |
| `TrackHeader::new(Columns::songs(class), "#", pal)`, `TrackRow::new(id, &track, number, cols, pal, accent) .current() .selected() .height() .drag(RowDrag) .on_click .on_favorite .on_rate .on_more .on_context_menu`, `row_height(touch)` | track tables |
| `uniform_rows(id, count, &scroll, \|range, window, cx\| rows)`, `ListRow::new(id, height, hover).selected(bg)` | lists |
| `draggable(row, RowDrag{list, from, label})` + `on_drop::<RowDrag>`; `views::drop_target(from, slot)` | reordering |
| `tip(text)` for `.tooltip(tip(..))`, `ContextMenuExt::on_context_menu`, `AnchorProbe` | popups |

## Keyboard

Shortcuts live in `shortcuts.rs`: add an action to `actions!`, bind it in `bind(cx)` (with a key
context if it should be scoped), and handle it in `install_actions` (`.on_action(cx.listener(..))`).
Bare-key bindings do not fire while a text field has focus. Page keys arrive through `on_key`.
Defaults: `/` search, `Esc` back/close, `Alt+←/→` history, `1`..`8` routes, `Ctrl +/-/0` zoom,
`Ctrl+B` sidebar, `Space` play/pause, visualizer keys in the "Visualizer" context.
