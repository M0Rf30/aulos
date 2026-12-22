# Where data lives

| What | Linux | Windows | macOS |
|---|---|---|---|
| Config: settings (`settings.ron`), equalizer presets (`eq_presets/`) | `~/.config/aulos/` | `%APPDATA%\aulos\` | `~/Library/Application Support/aulos/` |
| Data: library database (`library.db`), saved queue (`queue.json`, with the playback position in `queue.position.json`), artist info, podcast downloads | `~/.local/share/aulos/` | `%LOCALAPPDATA%\aulos\` | `~/Library/Application Support/aulos/` |
| Cache: headphone profiles (`opra.json`), cover art for media controls | `~/.cache/aulos/` | `%LOCALAPPDATA%\aulos\cache\` | `~/Library/Caches/aulos/` |

On Windows the user MilkDrop preset folder is `%APPDATA%\aulos\presets`; on macOS it is `~/Library/Application Support/aulos/presets` (see [visualizer](../usage/visualizer.md#presets)).

Downloaded MilkDrop preset packs are in `aulos/packs` under the platform's user data directory, which is not always the data directory of the table above: on Windows it is the roaming `%APPDATA%`, not `%LOCALAPPDATA%` (`~/.local/share/aulos/packs` on Linux, `%APPDATA%\aulos\packs` on Windows, `~/Library/Application Support/aulos/packs` on macOS; under Flatpak `~/.var/app/io.github.m0rf30.aulos/data/aulos/packs`), one folder per pack. Packs can be large, so exclude that folder from roaming-profile sync if your Windows profile is synced. Removing a pack in Settings → Visualizer presets deletes its folder (see [preset packs](../usage/visualizer.md#preset-packs)).

The folders follow the usual per-OS locations; if the base folder is unknown, Aulos falls back to the working directory.

Back to the [documentation index](../README.md).
