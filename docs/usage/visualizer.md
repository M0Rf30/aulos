# Visualizer

The [lactea](https://github.com/M0Rf30/lactea) visualizer (MilkDrop-style presets) renders on the GPU in a full-window view and reacts to what is actually playing: the engine's own output for local playback, and, on Linux, MPD's audio output captured through PipeWire (on Windows and macOS the MPD capture reports unavailable). A HUD fades in on mouse movement with preset navigation (previous, random, next), preset locking, beat sensitivity, a searchable preset browser and fullscreen. In the [browser build](../getting-started/browser.md) it needs WebGPU and is hidden on the WebGL2 fallback.

Keys: `←` / `→` previous / next preset, `L` lock, `P` preset browser, `F` or double-click fullscreen, `Esc` close (it closes the preset browser first, then leaves fullscreen, then the view).

## Presets

Presets (`.milk`, and MilkDrop 3 `.milk2` double presets) are loaded from these folders:

- Linux: `~/.local/share/aulos/presets`, `~/.local/share/lactea/presets`, `~/.local/share/projectM/presets` and the system folders lactea lists: `lactea/presets` and `projectM/presets` (also `projectm/presets`) under every directory of `$XDG_DATA_DIRS` (so `/usr/share`, `/usr/local/share` and, in the Flatpak, `/app/share`).
- Windows: `%APPDATA%\aulos\presets` (plus the `lactea` and `projectM` `presets` folders next to it).
- macOS: `~/Library/Application Support/aulos/presets`, Homebrew's `/opt/homebrew/share/projectM/presets`, `/usr/local/share/projectM/presets` and the `lactea` and `projectM` `presets` folders under `~/Library/Application Support`.
- Every installed [preset pack](#preset-packs).

User textures are read from the same directories, their sibling `textures` folders and the texture folders of the installed packs.

### Preset packs

Settings → Visualizer presets (also "Get more presets…" at the bottom of the preset browser) lists the preset packs Aulos knows: name, description, license and download size. **Install** downloads the pack, checks it against a pinned checksum and unpacks it; **Update** appears when the catalog has a newer revision than the installed one; **Remove** deletes it. The presets are found again right away, without restarting. Nothing is downloaded until you ask, except on a first run: when the visualizer finds no presets at all (none of your own, none from the system, no pack installed) it installs the default pack, the original M0Rf30 presets, once per run.

Packs are plain folders in `<data dir>/aulos/packs/<pack id>`: `~/.local/share/aulos/packs` on Linux, `%APPDATA%\aulos\packs` on Windows, `~/Library/Application Support/aulos/packs` on macOS and `packs` in the app's data folder on Android. In the Flatpak that data folder is `~/.var/app/io.github.m0rf30.aulos/data`, so packs live in `~/.var/app/io.github.m0rf30.aulos/data/aulos/packs`. The Flatpak also bundles the M0Rf30 presets in `/app/share/lactea/presets/m0rf30`, so it never needs the first-run download. Packs are not available in the [browser build](../getting-started/browser.md).

Back to the [documentation index](../README.md).
