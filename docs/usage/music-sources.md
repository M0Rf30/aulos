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
- **MPD**: Aulos works as a remote control. Playback happens on the MPD server, and shuffle, repeat, crossfade and ReplayGain settings are sent to it. A dropped or silent connection (suspend, NAT timeout) is detected and re-established automatically, and the library is read in one pass, so large libraries load quickly.
- **Subsonic**: streams over HTTP with seeking. Refreshing the library only re-reads what changed (an album that cannot be read is skipped and retried on the next refresh); it never starts a scan on the server by itself: use "Start server scan" in the server's settings to ask the server to rescan its music folders (this usually needs an administrator account). Lyrics stored on the server are shown when the server supports them. It also works with self-signed certificates, which you have to allow explicitly: the option turns off certificate *and* host name checks for that server only, so use it on a trusted network.
- **Scrobbling** to ListenBrainz, Last.fm and Libre.fm is configured under Settings → Scrobbling and works for tracks from any source. Listens and loves made while offline are kept and sent later. MusicBrainz IDs found in the file tags are sent along for better matching. ListenBrainz-compatible servers (Maloja, Koito, a self-hosted instance) can be used by entering their address under "Server". Last.fm needs your own registered API key (the key is stored in the settings file, the secret in the system keyring).
- **Subsonic scrobbling**: tracks from a Subsonic server can be reported to that server and/or sent directly to ListenBrainz/Last.fm. If your server already forwards plays to those services, turn off "Scrobble directly" (or the server option) so a play is not counted twice.
- **Passwords and tokens** for MPD, Subsonic, Soulseek daemons (their API key, moved out of the settings file at the next start) and the scrobbling services are kept in the system keyring: on Linux the Secret Service (GNOME Keyring, KWallet) first, falling back to the kernel keyutils, which is cleared at reboot (Aulos tells you when a token could not be saved permanently); on Windows the Credential Manager; on macOS the Keychain.

Back to the [documentation index](../README.md).
