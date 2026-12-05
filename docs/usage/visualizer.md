# Visualizer

The [lactea](https://github.com/M0Rf30/lactea) visualizer (MilkDrop-style presets) renders on the GPU in a full-window view and reacts to what is actually playing: the engine's own output for local playback, and, on Linux, MPD's audio output captured through PipeWire (on Windows and macOS the MPD capture reports unavailable). A HUD fades in on mouse movement with preset navigation (previous, random, next), preset locking, beat sensitivity, a searchable preset browser and fullscreen. In the [browser build](../getting-started/browser.md) it needs WebGPU and is hidden on the WebGL2 fallback.

Keys: `←` / `→` previous / next preset, `L` lock, `P` preset browser, `F` or double-click fullscreen, `Esc` close (it closes the preset browser first, then leaves fullscreen, then the view).

## Presets

Presets (`.milk`, and MilkDrop 3 `.milk2` double presets) are loaded from these folders:

- Linux: `~/.local/share/aulos/presets`, `~/.local/share/lactea/presets`, `/usr/share/lactea/presets`, `/usr/share/projectM/presets`, `/usr/share/projectm/presets`, `/usr/local/share/projectM/presets` and `~/.local/share/projectM/presets`.
- Windows: `%APPDATA%\aulos\presets` (plus the `lactea` and `projectM` `presets` folders next to it).
- macOS: `~/Library/Application Support/aulos/presets`, Homebrew's `/opt/homebrew/share/projectM/presets`, `/usr/local/share/projectM/presets` and the `lactea` and `projectM` `presets` folders under `~/Library/Application Support`.

User textures are read from the same directories and their sibling `textures` folders.

Back to the [documentation index](../README.md).
