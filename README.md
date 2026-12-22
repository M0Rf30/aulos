<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/logo/aulos-wordmark-dark.svg">
  <img src="resources/logo/aulos-wordmark-light.svg" width="260" alt="Aulos">
</picture>

**A modern music player**

*Aulos: it really pipes the satyr's ass.*

Local library, MPD and Subsonic/OpenSubsonic, internet radio, podcasts, a 10-band equalizer, a MilkDrop visualizer and a Picard-style tag editor, in one native Rust app.

[![CI](https://github.com/M0Rf30/aulos/actions/workflows/ci.yml/badge.svg)](https://github.com/M0Rf30/aulos/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/M0Rf30/aulos)](https://github.com/M0Rf30/aulos/releases/latest)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)
[![Try it in your browser](https://img.shields.io/badge/Try%20it-in%20your%20browser-E07A5F?logo=webassembly&logoColor=white)](https://m0rf30.github.io/aulos/)
[![Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20Me-ff5e5b?logo=ko-fi&logoColor=white)](https://ko-fi.com/W7W61U8IUL)

[Try it in your browser](https://m0rf30.github.io/aulos/) ·
[Quickstart](#quickstart) ·
[Features](#features) ·
[Documentation](#documentation) ·
[Releases](https://github.com/M0Rf30/aulos/releases) ·
[Support](#contributing-support-license)

</div>

---

Aulos is a modern music player for Linux, Windows and macOS, written in Rust. It plays your local library, drives MPD servers and streams from Subsonic/OpenSubsonic servers, with internet radio, podcasts, synced lyrics, a 10-band equalizer, a MilkDrop visualizer and a Picard-style tag editor. The interface is a native [gpui-ce](https://github.com/gpui-ce/gpui-ce) app: dark by default, tinted by the colour of the cover that is playing.

The name comes from the *aulos*, the double pipe of ancient Greece; the logo's two slanted reeds are a nod to it.

**[Try it in your browser: m0rf30.github.io/aulos](https://m0rf30.github.io/aulos/)**. The same interface compiled to WebAssembly, running entirely client-side. It is a preview; see [what works in the browser](docs/getting-started/browser.md).

## Features

- Three music sources, local files, MPD and Subsonic/OpenSubsonic, with playlists, favorites, ratings and scrobbling ([music sources](docs/usage/music-sources.md))
- Gapless playback, crossfade, fades, ReplayGain, bit-exact DSD over DoP and a 10-band equalizer with parametric headphone correction from OPRA ([playback](docs/usage/playback.md))
- Albums, artists, songs, genres, folders, smart playlists, quality badges, cover art and synced lyrics ([library](docs/usage/library.md))
- Internet radio (radio-browser.info) and podcasts (iTunes directory or any RSS/Atom feed) ([radio and podcasts](docs/usage/radio-and-podcasts.md))
- Picard-style tag editor with MusicBrainz and AcoustID ([tag editor](docs/usage/tag-editor.md))
- Experimental file converter with CUE splitting ([converter](docs/usage/converter.md))
- GPU MilkDrop-style visualizer ([visualizer](docs/usage/visualizer.md))
- MPRIS, media keys, notifications, system tray and sleep inhibit ([desktop integration](docs/usage/desktop-integration.md))
- Android APK on every release ([Android](docs/getting-started/android.md)), nineteen interface languages ([languages](docs/configuration/languages.md))

## Quickstart

Arch Linux:

```bash
paru -S aulos-bin   # prebuilt release
```

Other platforms: download a Linux, Windows or macOS archive (or the Android APK) from the [releases page](https://github.com/M0Rf30/aulos/releases), or build from source with a recent stable Rust toolchain:

```bash
git clone https://github.com/M0Rf30/aulos
cd aulos
just build-release
sudo just install
```

Start Aulos from your application menu or with `aulos`, then add your music folders, MPD and Subsonic servers in **Settings**.

More: [installation](docs/getting-started/installation.md), [platform support](docs/getting-started/platform-support.md), [keyboard shortcuts](docs/usage/keyboard-shortcuts.md), [where data lives](docs/configuration/data-locations.md).

## Documentation

The full page index is [docs/README.md](docs/README.md).

| Section | Contents |
|---|---|
| [Getting started](docs/getting-started/installation.md) | [Installation](docs/getting-started/installation.md), [platform support](docs/getting-started/platform-support.md), [browser build](docs/getting-started/browser.md), [Android](docs/getting-started/android.md) |
| [Usage](docs/usage/music-sources.md) | [Start and first launch](docs/usage/keyboard-shortcuts.md), [music sources](docs/usage/music-sources.md), [playback](docs/usage/playback.md), [library and browsing](docs/usage/library.md), [radio and podcasts](docs/usage/radio-and-podcasts.md), [tag editor](docs/usage/tag-editor.md), [converter](docs/usage/converter.md), [visualizer](docs/usage/visualizer.md), [desktop integration](docs/usage/desktop-integration.md) |
| [Configuration](docs/configuration/data-locations.md) | [Where data lives](docs/configuration/data-locations.md), [languages](docs/configuration/languages.md) |
| [Development](docs/development/architecture.md) | [Code layout](docs/development/architecture.md), [building blocks](docs/development/architecture.md#building-blocks) |

## Contributing, support, license

- Contributing: fixes and new translations are welcome, see [languages](docs/configuration/languages.md) and the [code layout](docs/development/architecture.md); there is no CONTRIBUTING file yet
- Support the project on [Ko-fi](https://ko-fi.com/W7W61U8IUL)
- License: GPL-3.0-only, see [LICENSE](LICENSE)
