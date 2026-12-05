# Where data lives

| What | Linux | Windows | macOS |
|---|---|---|---|
| Config: settings (`settings.ron`), equalizer presets (`eq_presets/`) | `~/.config/aulos/` | `%APPDATA%\aulos\` | `~/Library/Application Support/aulos/` |
| Data: library database (`library.db`), artist info, podcast downloads | `~/.local/share/aulos/` | `%LOCALAPPDATA%\aulos\` | `~/Library/Application Support/aulos/` |
| Cache: AutoEq profiles, cover art for media controls | `~/.cache/aulos/` | `%LOCALAPPDATA%\aulos\cache\` | `~/Library/Caches/aulos/` |

On Windows the user MilkDrop preset folder is `%APPDATA%\aulos\presets`; on macOS it is `~/Library/Application Support/aulos/presets` (see [visualizer](../usage/visualizer.md#presets)).

The folders follow the usual per-OS locations; if the base folder is unknown, Aulos falls back to the working directory.

Back to the [documentation index](../README.md).
