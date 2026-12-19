# Code layout and building blocks

## Code layout

The repository is a Cargo workspace with two crates:

- `crates/aulos-core` is the backend: library and tag I/O, the playback engine, MPD/Subsonic providers, online services (scrobbling, MusicBrainz/AcoustID, podcasts, radio), the tag editor, settings, MPRIS and desktop integration. Its `Session` type holds the application state and workflows (play, queue, rescan, switch server, subscribe…); background work comes back as events the front end feeds into it. It has no UI toolkit dependency, and CI fails if it gains one. Where a platform differs, the backend has a small seam the app crate fills in: `edit_staging` (the tag editor and the converter write files Android only lets the app reach through a granted folder), `web_fs` and `web_storage` (the browser's folders, IndexedDB and downloads), `i18n::set_system_languages` (Android's language list).
- `crates/aulos` is the gpui-ce front end (the `aulos` binary). It maps user input to `Session` calls and draws the results.

`cargo build`, `cargo test` and `cargo clippy` at the repository root cover both crates. Build prerequisites are in [installation](../getting-started/installation.md#from-source).

## Building blocks

[gpui-ce](https://github.com/gpui-ce/gpui-ce) (UI) · [Symphonia](https://github.com/M0Rf30/Symphonia) and [cpal](https://github.com/RustAudio/cpal) (audio) · [rubato](https://github.com/HEnquist/rubato) (resampling) · [rusqlite](https://github.com/rusqlite/rusqlite) (library) · [mpd_client](https://github.com/elomatreb/mpd_client) (MPD) · [opensubsonic](https://github.com/M0Rf30/opensubsonic-rs) (Subsonic) · [mpris-server](https://github.com/SeaDve/mpris-server) and [zbus](https://github.com/dbus2/zbus) (D-Bus), [souvlaki](https://github.com/Sinono3/souvlaki) (Windows/macOS media controls) · [lactea](https://github.com/M0Rf30/lactea) (visualizer) · [tokio](https://tokio.rs) (async)

Back to the [documentation index](../README.md).
