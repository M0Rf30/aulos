# Desktop integration

- **Media keys and now playing**: MPRIS on Linux, System Media Transport Controls on Windows, Now Playing on macOS, including cover art and seeking.
- **Notifications** with cover art on track change, only while the window isn't focused.
- **System tray** (Linux): optional "close to tray" and "minimize to tray", with a StatusNotifierItem icon (Show/Hide, Play/Pause, Next, Previous, Stop after current song, Quit). Needs a desktop with tray support; works on Wayland and X11 (the window is closed while the player keeps running, and reopened from the tray). Wayland does not report minimizing to apps, so "minimize to tray" only works on X11 there.
- **Sleep inhibit** while music plays: through the desktop portal on Linux (falling back to systemd-logind), natively on Windows and macOS.

See also [platform support](../getting-started/platform-support.md). Back to the [documentation index](../README.md).
