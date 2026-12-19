# Aulos in your browser

**[m0rf30.github.io/aulos](https://m0rf30.github.io/aulos/)**: the same interface, compiled to WebAssembly. It runs entirely client-side (WebGPU, with a WebGL2 fallback) and nothing is sent to a server.

The browser build is a preview. Pick a music folder (Chromium keeps it across reloads and asks permission again; Firefox and Safari need the folder picked again after a reload) or connect a Subsonic/OpenSubsonic server, and play it with Web Audio and media keys. Podcast and radio directories, feeds and station playlists work over `fetch` (a feed must allow CORS), but live radio audio and MPD are not available yet.

| Feature | Desktop | Browser |
|---|---|---|
| Local library | ✅ scans your folders | ✅ pick folders with the File System Access API (`<input webkitdirectory>` fallback), kept in IndexedDB |
| Playback | ✅ cpal, gapless, crossfade, DSD | ✅ Web Audio, gapless, EQ; no crossfade or DSD |
| Subsonic / OpenSubsonic | ✅ | ✅ over `fetch`; the server must allow CORS and be served over HTTPS |
| MPD | ✅ direct TCP | 🚧 through a WebSocket bridge such as websockify |
| Podcasts and internet radio | ✅ | 🚧 search, subscribe and podcast playback over `fetch` (the feed and audio hosts must allow CORS and be served over HTTPS); live radio audio is not played yet |
| Tag editor | ✅ | ❌ |
| File converter | ✅ | ✅ FLAC, WAV, AIFF and Opus; files are saved to a folder you choose (Chromium) or downloaded (one file as it is, several as one `.zip`); no tag copying ([details](../usage/converter.md)) |
| Visualizer | ✅ | ✅ WebGPU only; hidden on the WebGL2 fallback |
| MPRIS, media keys, notifications | ✅ | ✅ Media Session API; notifications ❌ |
| Credential storage | ✅ system keyring | ✅ `localStorage` (not encrypted) |
| Settings | ✅ | ✅ `localStorage` |

✅ available, 🚧 planned, ❌ not available.

Back to the [documentation index](../README.md).
