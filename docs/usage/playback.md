# Playback engine

The engine uses [Symphonia](https://github.com/M0Rf30/Symphonia) (a DSD-capable fork) to decode and [cpal](https://github.com/RustAudio/cpal) for output.

- **Formats**: FLAC, MP3, Ogg Vorbis, Opus (including multichannel family 3), AAC/M4A (including AAC-LD/ELD and raw ADIF), ALAC, WAV, AIFF, APE, WavPack (including hybrid lossless with a `.wvc` correction file), Musepack, CAF and DSF/DFF, plus the audio in MP4, WebM, MKA, FLV, MPEG-TS and MPEG-PS files. Seeking is sample-accurate and chained Ogg streams report their full duration. The set of accepted extensions comes from the decoder's own format registry, so it is wider than this list; FLV, MPEG-TS and MPEG-PS files play but are not added to the library by the scanner.
- **DSD**: sent bit-exact as DoP (DSD over PCM) to DACs that support it, otherwise converted to PCM.
- **Gapless** playback and **crossfade** with an adjustable length.
- **Fade in/out** on play, pause, stop and skip, with an adjustable length (off by default). Not applied to DSD played as DoP, which stays bit-exact.
- **Stop after this track** (from the tray menu or the now-playing "…" menu; on MPD it also sends `single oneshot`), **party mode** (endless random playback, optionally limited to chosen genres) and **auto-play** when the queue ends: random albums, or albums by the same artist, genre and era from your library.
- **Remember queue on exit** (Settings → Startup, on by default): Aulos keeps your queue, the current track and how far you were into it, and puts them back, paused, the next time it starts and the library has loaded. Shuffle and repeat are kept too, and a shuffled queue comes back in the same order. The queue is saved when you change it, and the position when you pause, stop or seek and every 30 seconds while playing. Tracks that are no longer in the library or on disk are skipped; if none are left the queue starts empty, and the saved queue stays on disk until you queue something else. Live radio is never restored, and nothing is kept while an MPD source is active, since MPD holds its own queue. Turning the setting off deletes the saved queue. A queue saved by a newer version of Aulos is left untouched and not restored. With *Start playing on launch* also on, playback resumes from the saved position instead of starting the library.
- **ReplayGain**: Off, Track, Album or Auto mode, read from file tags.
- **10-band equalizer** with a preamp, built-in and user presets, and headphone correction profiles from [AutoEq](https://github.com/jaakkopasanen/AutoEq).
- Automatic **resampling** when the output device doesn't support a file's sample rate.

Back to the [documentation index](../README.md).
