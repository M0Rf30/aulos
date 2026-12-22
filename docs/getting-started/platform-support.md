# Platform support

Aulos runs on Linux, Windows 10+ and macOS 11+ and needs a GPU with Vulkan, DirectX 12 or Metal. Most features are the same everywhere; these differ:

| Feature | Linux | Windows | macOS |
|---|---|---|---|
| Media keys / now playing | MPRIS (D-Bus) | System Media Transport Controls | Now Playing |
| File dialogs | XDG desktop portal | Native | Native |
| Notifications | D-Bus | Native | Native |
| Sleep inhibit | Portal / systemd-logind | Native | Native |
| Password storage | Secret Service / keyutils | Credential Manager | Keychain |
| Screen readers | Not available for now (the libraries for it are still on an old D-Bus stack) | ✓ | ✓ |
| System tray | ✓ (StatusNotifierItem) | n/a | n/a |
| Visualizer for MPD audio | ✓ (PipeWire) | Not available | Not available |
| Visualizer for local playback | ✓ | ✓ | ✓ |
| `just install`, desktop entry, AppStream metainfo | ✓ | n/a | n/a |

Other targets: the [browser build](browser.md) and [Android](android.md). Details on [desktop integration](../usage/desktop-integration.md). Back to the [documentation index](../README.md).
