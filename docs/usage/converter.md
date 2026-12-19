# File converter (experimental)

The converter is off by default; turn it on in Settings.

- **Adding files**: pick files or a whole folder, drop them on the page, or choose **Convert** in the context menu of tracks and albums. Folders are searched recursively; audio that a CUE sheet in the same folder already covers is left out so it is not converted twice.
- **Outputs**: converts to FLAC, WAV (16/24-bit and 32-bit float), AIFF and Opus with Aulos' own encoders, and to MP3, AAC, Ogg Vorbis or ALAC through `ffmpeg`. FLAC is written at any sample rate up to 655 kHz (the compression level maps to real encoder settings), WAV and AIFF files over 4 GiB are written correctly, and Opus is always written at 48 kHz in mono or stereo. The `ffmpeg` formats are not offered on Android or in the browser.
- **ffmpeg**: found on `PATH` and in the usual install folders (Homebrew, Scoop, Chocolatey, WinGet, `/usr/local/bin`…), or at the path in `convert_options.ffmpeg_path` in the settings file. Aulos checks that the encoder a format needs is built into that `ffmpeg` and says which one is missing if not.
- **Sources**: DSD files (DSF/DFF) are decimated to PCM first (176.4/192 kHz by default, then the chosen rate); video files convert their audio track. A damaged or cut-off source is converted as far as it can be read and the job shows a warning; turn on **Fail on damaged sources** to fail it instead.
- **Processing**:
  - Tags and the cover art are copied (all pictures or only the front one, per `convert_options.cover`); the tags are written before the file gets its final name, so a half-tagged file is never visible.
  - The sample rate and channel layout can be changed; **Resampler** trades speed for quality. Reducing bit depth is dithered automatically (`convert_options.dither`), and clipped samples are counted in a warning.
  - **ReplayGain** can keep the source tags, apply them to the audio, measure the loudness (EBU R128) and write new tags, or normalise to a target loudness. Opus outputs get `R128_*` tags instead of `REPLAYGAIN_*`.
  - **If the file exists**: keep both (rename), skip, or overwrite. Existing files are never touched until a new file is complete.
  - **CUE sheets** are split sample-exactly, including multi-file sheets and the hidden track before the first INDEX 01; **CUE gaps** decides whether pre-gaps go to the previous track, the next one or are dropped. Tracks are encoded in parallel. A split that fails or is cancelled leaves no files and no empty folders behind.
- **Settings**: each queued job runs with the settings in force when you pressed Start, whatever you change afterwards. The gapless setting for MP3/AAC sources (`convert_options.gapless`) is independent of playback. Presets of settings are stored in the settings file (`convert_presets`).
- **Progress**: the overall progress and time left are weighted by track length. Quitting Aulos cancels running conversions and removes their partial files.
- **In the browser**: add files with the file picker; each one is read into memory, so files over 1 GiB are skipped. On Chromium-based browsers you can choose an output folder for the session; otherwise every converted file is downloaded. Tags and covers are not copied, so outputs are named from the source file name. The page is busy while a file converts.

Back to the [documentation index](../README.md).
