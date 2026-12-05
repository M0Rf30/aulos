# Music sources

| | Local files | MPD | Subsonic / OpenSubsonic |
|---|:-:|:-:|:-:|
| Browse albums, artists, songs, genres | ✓ | ✓ | ✓ |
| Search | ✓ | ✓ | ✓ |
| Playlists (create, rename, delete, add) | ✓ | ✓ | ✓ |
| Favorites and 1–5 star ratings | ✓ | ✓ (via MPD stickers) | ✓ |
| Scrobbling | ✓ (ListenBrainz, Last.fm, Libre.fm) | ✓ (ListenBrainz, Last.fm, Libre.fm) | ✓ (ListenBrainz, Last.fm, Libre.fm, and the server's own scrobble) |
| Server-side transcoding | | | ✓ (max bitrate and format) |

- **Local library**: your music folder (the system Music folder, normally `~/Music`, by default) is scanned into an SQLite database at startup. A file watcher then keeps it up to date as files are added, changed or removed.
- **MPD**: Aulos works as a remote control. Playback happens on the MPD server, and shuffle, repeat, crossfade and ReplayGain settings are sent to it.
- **Subsonic**: streams over HTTP with seeking. It also works with self-signed certificates, which you have to allow explicitly.
- **Scrobbling** to ListenBrainz, Last.fm and Libre.fm is configured under Settings → Scrobbling and works for tracks from any source. Last.fm needs your own registered API key (the key is stored in the settings file, the secret in the system keyring). Tracks from a Subsonic server are also reported to that server.
- **Passwords** for MPD and Subsonic are kept in the system keyring: on Linux the Secret Service (GNOME Keyring, KWallet) first, falling back to the kernel keyutils, which is cleared at reboot; on Windows the Credential Manager; on macOS the Keychain.

Back to the [documentation index](../README.md).
