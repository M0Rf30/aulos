# File converter (experimental)

The converter is off by default; turn it on in Settings.

- **Outputs**: converts to FLAC, WAV, AIFF and Opus with Aulos' own encoders, and to MP3, AAC, Ogg Vorbis or ALAC through the system `ffmpeg`. Opus is always written at 48 kHz, in mono or stereo (more channels are mixed down to stereo). The `ffmpeg` formats are not offered on Android or in the browser.
- **Processing**: all tags and the cover are copied to every output format, the sample rate can be changed, and CUE sheets can be split into per-track files.
- **In the browser**: add files with the file picker; each one is read into memory, so files over 1 GiB are skipped. On Chromium-based browsers you can choose an output folder for the session; otherwise every converted file is downloaded. Tags and covers are not copied, so outputs are named from the source file name. The page is busy while a file converts.

Back to the [documentation index](../README.md).
