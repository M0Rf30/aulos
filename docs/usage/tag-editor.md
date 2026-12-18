# Tag editor

A Picard-style editor for the tags of local files, opened from the **Tag Editor** page or from the right-click menu of a track, album or artist ("Edit tags…"; an artist opens all of its tracks, and offers the MusicBrainz lookup only when it has a single album).

- **Editing**: files are grouped into albums, and a metadata table shows each field on disk next to the new value. Selecting several files edits them together, with "(different values)" where they disagree. Multi-valued fields (genre, artists…) are written as `Rock; Electronic`. Fields can be reverted, deleted or added, and cover art can be replaced, retyped, removed or added.
- **MusicBrainz**: look up the release of an album, pick it from the search results and apply it. Files are matched to tracks by recording id, then by title, number and duration. Fields MusicBrainz doesn't provide (comment, lyrics, ReplayGain, custom fields) are kept, and the front cover can come from the Cover Art Archive. An album can also be sent to MusicBrainz as a new release.
- **AcoustID**: identify files by their audio fingerprint, and submit fingerprints for files that have a MusicBrainz recording id. This needs an AcoustID application key (and, to submit, your own API key) in Settings.
- **Saving**: writes MP3, FLAC, Ogg (Vorbis, Opus, FLAC, Speex), MP4/M4A, WAV, AIFF, DSF, WavPack, APE, Musepack, raw AAC (ADTS), AC-3/E-AC-3, OptimFROG, TAK and TTA tags. The library and its covers refresh as soon as the files are written.

Back to the [documentation index](../README.md).
