# Tag editor

A Picard-style editor for the tags of local files, opened from the **Tag Editor** page or from the right-click menu of a track, album or artist ("Edit tags…"; an artist opens all of its tracks, and offers the MusicBrainz lookup only when it has a single album).

The page has three columns: the **file table** on the left, the **centre column** with its tabs (Fields, Rename, Tags from file name, Batch edit and, after a release is applied, Match), and the cover art and lookup cards on the right. Nothing is written to the files until you press **Save**; until then every change is an unsaved edit that you can undo.

## The file table

Files are listed as a table with the columns File, Title, Artist, Album, Track and Status. Click a column header to sort by it, click again to reverse the order, and a third time to go back to the default grouping by album. The filter box above the table matches the file name, title, artist and album.

- **Click** selects a file; **Shift+click** selects the range from the last clicked file; **Ctrl+click** (Cmd+click on macOS) adds or removes one file; **Ctrl+Shift+click** adds a range to the selection. **Ctrl+A** selects every file in the table.
- **Up** and **Down** move the selection while no field has the keyboard focus.
- The Status column shows files with unsaved changes, files that failed to save, and files that could not be read.

Selecting several files edits them together, with "(different values)" where they disagree.

## Editing fields

The Fields tab shows each tag of the selection next to the value on disk. Multi-valued fields (genre, artists…) are written as `Rock; Electronic`. Fields can be reverted, deleted or added (including custom fields). Changed fields are marked until they are saved.

## Undo and redo

Every edit can be undone and redone, whatever made it: typing, reverting a field, a batch operation, tags from file names, a MusicBrainz release, cover art changes. Consecutive typing in the same field is one step. Use the arrow buttons in the page header or the keyboard. Undo keeps working after a save (it changes the tags back, and you can save again); the history is cleared when the files are cleared from the editor.

## Keyboard

| Keys | Action |
|---|---|
| Ctrl+S (Cmd+S) | Save |
| Ctrl+Z / Ctrl+Shift+Z or Ctrl+Y | Undo / redo (inside a text field they edit that field's text) |
| Ctrl+A | Select all files (in a text field: select its text) |
| Tab / Shift+Tab | Next / previous field of the selection, wrapping around |
| Enter | In a field: apply it and go to the next field. On the page: start editing the first field |
| Esc | In a field: drop the text you are typing and leave the field |
| Up / Down | Step through the files |

## Rename files from tags

The **Rename** tab moves and renames the selected files from their tags, using Picard's naming script syntax: `%tag%` variables and `$function(…)` calls, for example

```
$if2(%albumartist%,%artist%)/%album%/$num(%tracknumber%,2) %title%
```

Pick a preset to start from, or write your own. The functions are Picard's (`$if`, `$if2`, `$num`, `$pad`, `$left`, `$right`, `$replace`, `$lower`, `$upper`, `$title`, `$swapprefix`, `$set`/`$get`, …). Several values of a field are joined with `; `, and `%_extension%` and `%_length%` are available. Characters the file system does not allow are replaced; very long names are shortened.

- **Destination folder**: relative names are placed under this folder. Without one, they go next to the file's current location (a script with `/` creates subfolders there).
- **Take along**: lyrics, cue sheets and logs named like the track, the cover art of the folder, and removal of the folders a move leaves empty.
- **Preview**: the new path of every file is shown live, with a warning for scripts that do not parse. Files that would end up with the same name, or whose target exists, are listed as **conflicts**; they are skipped, and so are files that already have their name.
- Files with unsaved tag edits are renamed from the edited tags (and the tags still need Save).
- After the move the library follows the files to their new paths, so play counts, ratings and playlists are kept. Entries already in the play queue keep their old path and need to be added again.

## Tags from file name

The **Tags from file name** tab fills fields from the file name with a pattern, for files named like `01 - Artist - Title.flac`:

```
%tracknumber% - %artist% - %title%
```

- `%field%` takes that part of the name into the field; text between fields has to match literally.
- `/` goes down a folder level, so `%artist%/%album%/%tracknumber% %title%` reads the folders too.
- `%ignore%` skips a part.
- "Treat underscores as spaces" turns `Some_Title` into `Some Title`.
- The preview lists the changes for every file before anything is applied; files whose name does not fit the pattern are marked and left alone.

## Batch edit

The **Batch edit** tab changes one field (or all text fields) of the selection:

- **Find and replace**, plain or with a regular expression, case sensitive or not, in one field or in all text fields.
- **Case**: lower case, upper case, title case, sentence case.
- **Clean spaces**: trim and squeeze whitespace.
- **Prefix / suffix**: put text before and after every non-empty value.
- **Number tracks / discs**: tracks numbered from a start value in table order, restarting never, per folder or per disc, with the totals filled in; discs can be numbered per folder.
- **Copy a field into another**: overwrite, only when empty, append or prepend (and optionally clear the source, which makes it a move).
- **Split / join** multi-valued fields at a separator.

The preview shows each file's old and new value; an invalid regular expression is reported next to the field. Applying makes one undo step.

## Looking up a release

Select the files of an album and press **Lookup** to find their release. The lookup card on the right has a switch between **MusicBrainz** and **Discogs**, the search terms filled in from the files' tags, and the list of results. The results are ordered best first, scored against the files (title, artist, track count, date, and the preferred countries, formats and release types of the [settings](#settings)); the search shows every release it found, so scroll the list. Pick one to apply it.

For MusicBrainz the search starts from what the files already say:

- A release id, barcode or catalogue number in the tags finds that exact release, so a file tagged with `musicbrainz_albumid` is re-tagged from the same edition and not from a look-alike. The three fields under the search terms take them by hand: a barcode, a catalogue number, or a **release id or link** (paste a MusicBrainz or Discogs release link).
- Otherwise the album and artist are searched, with the track count when the tags say how many tracks the release has. If that finds nothing close, the search is repeated without the track count.
- A loose track without an album is looked up as a recording, and the releases it appears on are offered.
- Files of a compilation, each tagged with its own artist, are searched by album alone: no artist covers most of them.

A release the lookup is waiting for, a search or a cover download can be stopped with the **×** next to its progress.

Files are matched to the release's tracks by recording id, then by title, number and duration. Applying a release writes its tags into the edits immediately, so the edits are the preview, and opens the **Match** tab:

- **Changes from the release**: every field the release changes, with the current and the release value. Turn a field off to keep what the files have; "Keep all of mine" and "Take all from the release" switch every field.
- **Files and tracks**: each file with the track it was matched to and the match score. Choose another track from the list, or "No track", to correct a match.
- **Other versions**: **Show** lists the other releases of the same album (the MusicBrainz release group) with their year, country, format, label and catalogue number; hover a row for the packaging, barcode and disambiguation. Pick one to switch to it. Your own edits and the fields you turned off stay as they are; a field that came from the previous version is replaced.
- If you undo the release, the tab offers to apply it again. **Discard release** takes the release's tags back out.

Switching to another release does not pile one release's fields on another's: the fields of the first are dropped, and what you typed yourself in between is kept. The fields listed under the preserved tags (comment, lyrics, ReplayGain, custom fields) are never replaced by a release. An album can also be sent to MusicBrainz as a new release from the lookup card.

### Discogs

Discogs can be searched in place of MusicBrainz. It needs a **personal access token**: create one in your Discogs account under Settings → Developers, and enter it in Aulos under Settings → Tag editor → Discogs token. Searching without a token says so in the lookup card. The token is kept in the system keyring and never in the settings file (on Android in an unencrypted file in the app's private storage); an empty field deletes it. Reading a release does not need the token, but with it the rate limit is higher and Discogs serves its images.

Discogs is searched by album and artist, or by a pasted `discogs.com/release/…` link (the link picks the catalogue by itself). The barcode and catalogue number fields are for MusicBrainz only. A Discogs release brings its primary image as the front cover. Matching, the Match tab, undo and saving work as with MusicBrainz; "Other versions", AcoustID and "Add as release" are MusicBrainz only. **Open on Discogs** shows the release in the browser.

## Cover art

The cover card shows every picture of the selection with its type, size and dimensions. All 18 picture types are available (front, back, booklet, artist, band, label, and so on). Pictures can be retyped, removed, or added from a file or from an **address**: paste the address of an image and press **Add**. Adding a front or back cover replaces the existing one of that type; other types are added next to what is there.

Once a release is chosen its front cover is fetched from the Cover Art Archive (or from Discogs). The [settings](#settings) choose the size (250 px, 500 px, 1200 px or the original), whether the cover of the release group stands in when the release has none, and which other picture types (back, booklet…) are embedded next to the front cover when the release has them. **Fetch cover** applies the release's cover to the selected files only.

## AcoustID

Identify files by their audio fingerprint, and submit fingerprints for files that have a MusicBrainz recording id. This needs an AcoustID application key (and, to submit, your own API key) in Settings. The scan can be cancelled while it runs.

## Saving

**Save** (Ctrl+S) writes MP3, FLAC, Ogg (Vorbis, Opus, FLAC, Speex), MP4/M4A, WAV, AIFF, DSF, WavPack, APE, Musepack, raw AAC (ADTS), AC-3/E-AC-3, OptimFROG, TAK and TTA tags. A file is written to a temporary file next to it which then replaces it, so a failed save never leaves a half-written file. The library and its covers refresh as soon as the files are written. A save in progress shows its progress and can be cancelled; the files not yet written stay as unsaved edits.

Aulos watches out for changes made behind its back:

- **Changed on disk.** If a file was modified by another program after it was opened, it is not saved and is listed in a banner ("Files changed on disk since they were opened were not saved"). **Overwrite** saves just those files over the new version; **Reload** reads them again from disk and drops the edits (it asks first when they have unsaved edits).
- **Checking.** After writing, each file is read back and compared; a field that did not survive is reported (this can be turned off in the [settings](#settings)).
- **Modification times.** A saved file keeps its modification date by default, so backups and sorting by date do not see it as new.
- **Read-only files.** Files that cannot be read, formats that cannot be written, and files the system does not let Aulos change are shown read-only, with the reason next to them.

The reload button in the page header reads the selected files (all of them when none is selected) from disk again. **Undo save**, next to it, writes the tags the files had before the last save back to them; it is one step of the undo history, so it can be redone.

## Settings

Settings → Tag editor holds the options of the editor:

- **Writing tags**: the ID3v2 version written to MP3 files (keep the file's own, 2.3 or 2.4), the ID3v1 tag (keep, write or remove), keeping the modification times, and checking the files after saving. Further options (text encoding of ID3v2 frames, tag padding, which user a rating belongs to, the secondary tags of FLAC, WAV, AAC and AC-3 files) are in the settings file under `tagger`.
- **Choosing a MusicBrainz release**: the preferred countries (country codes, `XW` is worldwide), formats and release types, and the release types to avoid, each a comma-separated list, best first. They rank the search results and the choice of release.
- **Cover art**: use the Cover Art Archive, the size, the release group fallback and the extra picture types.
- **AcoustID** application and user keys, and the **Discogs token**. Keys and tokens are kept in the system keyring; the application key is not a secret and is in the settings file.

## Where files can be written

Under a **Flatpak** the sandbox shares `~/Music` only. The tag editor and rename can write only inside the folders the sandbox shares; a file elsewhere is shown read-only with the reason, and other folders are granted with `flatpak override --user --filesystem=/path/to/music io.github.m0rf30.aulos` (files opened through the file chooser are handed over by the portal for that session).

On **Android** the app cannot rewrite every file by path, so a save goes through the platform: the new version is written to a scratch copy and handed over to the system, which replaces the original through the access you granted when you picked the music folder. If the system cannot deliver the result to the original, the save fails and says why; a write that only reached a copy is never reported as saved. A file the platform does not let the app change at all, for example one opened through "Open with" that is only a copy inside the app, is shown read-only with the reason; add its folder to the library to edit it (see [Android](../getting-started/android.md)). **Rename** moves only files Aulos can reach by path, and refuses the others ("This file is only a copy of a document; rename it where it came from").

Back to the [documentation index](../README.md).
