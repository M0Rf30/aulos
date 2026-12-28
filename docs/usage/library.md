# Library and browsing

- **Pages**: Home, Albums, Artists, Songs, Genres, Folders, Playlists (which includes Smart Playlists), Podcasts and Radio. Albums, Artists and Genres can be shown as a grid or a list.
- **Smart playlists** built from rules on fields such as title, artist, album artist, album, genre, year, rating, favorite, duration, bitrate, sample rate, play count, days since last played and quality. Rules can require all or any to match, and results can be sorted (by title, artist, album, year, rating, duration, play count or last played), randomised or ordered by date added.
- **Quality badges**: Lossy, CD, Hi-Res or DSD.
- **Cover art** from embedded pictures or image files in the album folder (`cover`, `folder`, `front` and similar). The colour of the current cover tints the interface. Click the cover on an album page, in the expanded now-playing view or in the properties to enlarge it, and again to see it at its full size when it is larger than the window; artist photos and the pictures in the tag editor enlarge the same way. A double click on the cover of the expanded view marks the track as a favourite.
- **Artist and album names** open their pages wherever they are underlined under the pointer: in track lists, on album cards, in the now bar and the home page (the title opens the album), the expanded view, the queue and the properties. On a touch screen a tap on a row or a card acts on the whole of it, and its menu has "Go to artist" and, for tracks, "Go to album".
- **Artist images and biographies** from Deezer and Wikipedia. This is **opt-in** and turned off by default.
- **Lyrics** from tags or `.lrc` files next to the track. Synced lyrics scroll with playback. Online lookup from [LRCLIB](https://lrclib.net) or your Subsonic server is on demand.

## Keeping the library in step with your folders

Add your music folders in **Settings › Library**. Aulos scans them at launch and, when **Watch for changes** is on, whenever files change. A scan asked for while another is running starts right after it.

- **Moved or renamed files** keep their favourites, ratings, play history and places in playlists: a track that disappears from one place and appears in another with the same tags and length is the same track.
- **Missing files** are hidden from the library, not deleted, so a favourite on an unplugged drive is still there when you plug it back in. **Settings › Library › Missing files** lists them and can remove them for good. Tracks missing for more than 60 days are forgotten on their own.
- **Unplugged drives and unmounted shares** are recognised: a folder that cannot be read, holds no music, or lost most of its tracks at once is left as it was. If the tracks really are gone, a second scan confirms it. Each folder shows what its last scan did.
- **A folder inside another folder** is scanned once, as part of the outer one.
- A file that cannot be read is skipped, and not tried again until it changes.
- **Two copies of an album** (say a 1987 CD rip and its 2019 remaster) tagged with the same album and artist show as two albums, named after their folders, when the folders hold the same track numbers. Albums split over `CD1`/`CD2` folders, or into parts numbered on from each other, stay one.

## Your data

Favourites, ratings, play counts and playlists live in the library database (`library.db` in the data folder). Aulos keeps a copy of it each day (the last seven, in `backups/` beside it). If the database is damaged, it is set aside as `library.db.bad`, a new one is started and you are told where the latest backup is.

**Settings › Library › Your data** can:

- **Back up library…** save a copy of the whole database;
- **Export favourites and playlists…** write them as a JSON file that does not depend on file locations;
- **Import…** merge such a JSON file, or a library backup, into the current library. Tracks are matched by file path, then by title, artist, album and length. Nothing already in the library is removed.

## Settings file

Settings are read field by field: a value that this version cannot read (for example one saved by a newer version) falls back to its default, the rest is kept, and the original file is copied to `settings.ron.bad`.

Back to the [documentation index](../README.md).
