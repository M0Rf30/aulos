# Tag editor

A Picard-style editor for the tags of local files, opened from the **Tag Editor** page or from the right-click menu of a track, album or artist ("Edit tags…"; an artist opens all of its tracks, and offers the MusicBrainz lookup only when it has a single album).

The page has three columns: the **file table** on the left, the **centre column** with its tabs (Fields, Rename, Tags from file name, Batch edit and, after a MusicBrainz release is applied, Match), and the cover art and lookup cards on the right. Nothing is written to the files until you press **Save**; until then every change is an unsaved edit that you can undo.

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

## MusicBrainz

Look up the release of an album, pick it from the search results and apply it. The search shows every release found (scroll the list), with its score. Files are matched to tracks by recording id, then by title, number and duration.

Applying a release writes its tags into the edits immediately, so the edits are the preview, and opens the **Match** tab:

- **Fields**: every field the release changes, with the current and the release value. Turn a field off to keep what the files have; "Keep all mine" and "Take all from release" switch every field.
- **Files**: each file with the track it was matched to and the match score. Choose another track from the list, or "No track", to correct a match.
- If you undo the release, the tab offers to apply it again.

Fields MusicBrainz doesn't provide (comment, lyrics, ReplayGain, custom fields) are kept. An album can also be sent to MusicBrainz as a new release.

## Cover art

The cover card shows every picture of the selection with its type, size and dimensions. All 18 picture types are available (front, back, booklet, artist, band, label, and so on). Pictures can be retyped, removed, or added from a file or from an **address**: paste the address of an image and press **Add**. Adding a front or back cover replaces the existing one of that type; other types are added next to what is there. The front cover can also come from the Cover Art Archive once a release is chosen.

## AcoustID

Identify files by their audio fingerprint, and submit fingerprints for files that have a MusicBrainz recording id. This needs an AcoustID application key (and, to submit, your own API key) in Settings.

## Saving

Saving writes MP3, FLAC, Ogg (Vorbis, Opus, FLAC, Speex), MP4/M4A, WAV, AIFF, DSF, WavPack, APE, Musepack, raw AAC (ADTS), AC-3/E-AC-3, OptimFROG, TAK and TTA tags. The library and its covers refresh as soon as the files are written.

Back to the [documentation index](../README.md).
