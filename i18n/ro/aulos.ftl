about = Despre
file = Fișier
albums = Albume
artists = Artiști
songs = Melodii
equalizer = Egalizator
lyrics = Versuri
queue = Coadă
add-music-folder = Adaugă dosar de muzică
unknown-album = Album necunoscut
play = Redă
pause = Pauză
next = Următoarea
previous = Anterioara
shuffle = Amestecare
repeat = Repetare
volume = Volum
seek = Poziție
search = Caută
settings = Setări
save = Salvează
remove = Elimină
connected = Conectat
connection-failed = Conectare eșuată
playlists = Liste de redare
genres = Genuri
delete-playlist = Șterge
rename-playlist = Redenumește
play-all = Redă tot
crossfade = Estompare încrucișată
crossfade-duration = Durata estompării încrucișate
replay-gain = Replay Gain
replay-gain-off = Oprit
replay-gain-track = Piesă
replay-gain-album = Album
replay-gain-auto = Automat

# SettingsView
settings-library = Bibliotecă
settings-playback = Redare
settings-about = Despre
settings-startup = Pornire
startup-page = Pornește cu
startup-page-description = Secțiunea afișată la deschiderea Aulos
startup-provider = Sursă la pornire
startup-provider-description = Sursa de muzică selectată la deschiderea Aulos

# RowFoundation
favorite-add = Adaugă la favorite
favorite-remove = Elimină din favorite
track-rate = Notează cu { $stars } din 5
track-more = Mai multe acțiuni
selection-count = Selectate: { $count }
selection-clear = Anulează selecția
menu-select = Selectează
rating-current = Notă: { $stars } din 5
rate-track = Evaluează

equalizer-section-preset = Presetare
equalizer-section-preamp = Preamplificare
equalizer-preamp-value = { $db } dB

play-album = Redă albumul
back-to-albums = Înapoi la albume

artist-album-count-one = { $count } album
artist-album-count-other =
    { $count ->
        [few] { $count } albume
       *[other] { $count } de albume
    }
artist-track-count-one = { $count } piesă
artist-track-count-other =
    { $count ->
        [few] { $count } piese
       *[other] { $count } de piese
    }
genre-track-count-one = { $count } piesă
genre-track-count-other =
    { $count ->
        [few] { $count } piese
       *[other] { $count } de piese
    }
genre-label = Gen
playlist-track-count-one = { $count } piesă
playlist-track-count-other =
    { $count ->
        [few] { $count } piese
       *[other] { $count } de piese
    }

# SongsTable
songs-column-number = #
songs-track-count-one = { $count } piesă
songs-track-count-other =
    { $count ->
        [few] { $count } piese
       *[other] { $count } de piese
    }

# PodcastsView
podcasts = Podcasturi
subscribe = Abonează-te
subscriptions = Abonamente

# ConvertView
convert = Convertește

viz-beat-sensitivity = Sensibilitate la ritm

# --- folders ---
folders = Dosare
folders-root = Bibliotecă
folder-empty = Dosar gol
folder-empty-hint = Acest dosar nu conține piese sau subdosare.
play-folder = Redă dosarul
folder-track-count-one = { $count } piesă
folder-track-count-other =
    { $count ->
        [few] { $count } piese
       *[other] { $count } de piese
    }
folder-subfolder-count-one = { $count } dosar
folder-subfolder-count-other =
    { $count ->
        [few] { $count } dosare
       *[other] { $count } de dosare
    }

# --- artist tags ---
split-artist-tags = Separă etichetele cu mai mulți artiști
split-artist-tags-description = Separă etichete precum „Artist A feat. B” în artiști individuali, astfel încât fiecare să aibă propria intrare, iar colaborările să fie găsite la oricare dintre contributori.
artist-tag-delimiters = Delimitatori
artist-tag-delimiters-description = Separatoarele folosite pentru a împărți etichetele de artist, încercate de la cel mai lung. Editează ca listă separată prin „ | ”.

new-smart-playlist = Listă de redare inteligentă nouă
add-rule = Adaugă regulă
remove-rule-tooltip = Elimină regula
smart-playlist-value-placeholder = Valoare...
smart-playlist-limit = Limitează la
smart-playlist-field-title = Titlu
smart-playlist-field-artist = Artist
smart-playlist-field-album-artist = Artist album
smart-playlist-field-album = Album
smart-playlist-field-genre = Gen
smart-playlist-field-year = An
smart-playlist-field-rating = Evaluare
smart-playlist-field-favorite = Favorit
smart-playlist-field-duration = Durată (secunde)
smart-playlist-field-bitrate = Rată de biți
smart-playlist-field-sample-rate = Rată de eșantionare
smart-playlist-field-play-count = Număr de redări
smart-playlist-field-days-since-played = Zile de la ultima redare
smart-playlist-field-quality = Calitate
smart-playlist-quality-hires = Hi-Res
smart-playlist-quality-cd = CD
smart-playlist-quality-lossy = Cu pierderi
smart-playlist-op-is = este
smart-playlist-op-is-not = nu este
smart-playlist-op-contains = conține
smart-playlist-op-not-contains = nu conține
smart-playlist-op-starts-with = începe cu
smart-playlist-op-ends-with = se termină cu
smart-playlist-op-greater-than = este mai mare decât
smart-playlist-op-less-than = este mai mic decât
smart-playlist-op-between = este între
smart-playlist-order-title = Titlu
smart-playlist-order-artist = Artist
smart-playlist-order-album = Album
smart-playlist-order-year = An
smart-playlist-order-rating = Evaluare
smart-playlist-order-duration = Durată
smart-playlist-order-random = Aleatoriu
smart-playlist-order-recently-added = Adăugate recent
smart-playlist-order-play-count = Număr de redări
smart-playlist-order-last-played = Redate recent

## Converter
convert-add-files = Adaugă fișiere
convert-add-folder = Adaugă folder
convert-output-section = Ieșire
convert-dir-change = Schimbă…
convert-format = Format
convert-sample-rate = Rată de eșantionare
convert-rate-source = Rata sursei
convert-rate-hz = { $hz } Hz
convert-cancel-all = Anulează tot
convert-clear-finished = Șterge cele terminate
convert-kind-convert = Conversie
convert-kind-cuesplit = Împărțire CUE
convert-format-flac = FLAC
convert-format-wav16 = WAV (16 biți)
convert-format-wav24 = WAV (24 de biți)
convert-format-wav32float = WAV (32 de biți, virgulă mobilă)
convert-state-queued = În coadă
convert-state-running = Se convertește…
convert-state-done = Terminat
convert-state-failed-chip = Eșuat
convert-state-cancelled = Anulat
convert-cancel-tooltip = Anulează
convert-retry-tooltip = Reîncearcă

## Player UI
stop = Oprește
now-playing-live = ÎN DIRECT
queue-now-playing-label = Se redă acum
queue-up-next-one = Urmează · { $count } piesă · { $duration }
queue-up-next-other =
    { $count ->
        [few] Urmează · { $count } piese · { $duration }
       *[other] Urmează · { $count } de piese · { $duration }
    }
queue-clear = Golește
queue-cleared-toast = Coada a fost golită
queue-removed-toast = Eliminat din coadă
queue-play-next = Redă următoarea
queue-add = Adaugă în coadă

## Context menus (track rows, album cards)
properties = Proprietăți
menu-go-to-album = Mergi la album
menu-go-to-artist = Mergi la artist
menu-stop-after = Oprește după melodia curentă
menu-add-to-playlist = Adaugă la lista de redare
menu-edit-tags = Editează etichetele…
menu-edit-album-tags = Editează etichetele albumului…
menu-lookup-musicbrainz = Caută pe MusicBrainz
menu-scan-acoustid = Scanează cu AcoustID
menu-convert = Convertește…

## Radio
radio = Radio
radio-add-station = Adaugă stație
radio-tab-discover = Descoperă
radio-add-url-required = Introdu adresa URL a fluxului
radio-add-url-invalid = Adresa URL trebuie să înceapă cu http:// sau https://
radio-add-by-url = Adaugă prin URL
radio-no-filter-matches = Nicio stație potrivită
radio-no-filter-matches-hint = Încearcă alt termen de căutare sau șterge filtrul
radio-preset-popular = Populare
radio-preset-top-voted = Cele mai votate
radio-retry = Reîncearcă
radio-no-results = Nicio stație găsită
radio-no-results-hint = Încearcă altă căutare, altă etichetă sau altă țară
radio-sort-most-played = Cele mai redate
radio-sort-most-voted = Cele mai votate
radio-sort-name = Nume
radio-sort-bitrate = Rată de biți

## Converter
settings-experimental = Experimental
experimental-converter = Convertor audio
experimental-converter-description = Convertește, transcodează sau extrage fișiere audio/video locale și fișe CUE. Experimental: activează pentru a adăuga o pagină „Convertește” în navigare.
convert-format-aiff16 = AIFF (16 biți)
convert-format-aiff24 = AIFF (24 de biți)
convert-format-mp3 = MP3
convert-format-aac = AAC (M4A)
convert-format-opus = Opus
convert-format-vorbis = Ogg Vorbis
convert-format-alac = ALAC (M4A)
convert-format-needs-ffmpeg = { $format } (necesită ffmpeg)
convert-flac-bitdepth = Adâncime de biți
convert-flac-bitdepth-auto = Automat
convert-flac-bitdepth-16 = 16 biți
convert-flac-bitdepth-24 = 24 de biți
convert-mp3-mode = Calitate
convert-mp3-vbr = VBR V{ $q }
convert-mp3-cbr = CBR { $kbps } kbps
convert-bitrate = Rată de biți
convert-rate-hz-kbps = { $kbps } kbps
convert-vorbis-quality = Calitate

## Podcasts
podcast-tab-discover = Descoperă
podcast-add-by-url = Adaugă prin URL
podcast-cancel = Anulează
podcast-add-url-required = Introdu adresa URL a fluxului
podcast-add-url-invalid = Adresa URL trebuie să înceapă cu http:// sau https://
podcast-unplayed-badge = { $count } neredate
podcast-updated-at = Actualizat { $when }
podcast-never-updated = Niciodată actualizat
podcast-retry = Reîncearcă
podcast-no-results = Nicio emisiune găsită
podcast-subscribed-badge = Abonat
podcast-refresh = Reîmprospătează
podcast-unsubscribe = Dezabonează-te
podcast-filter-all = Toate
podcast-refreshing = Se reîmprospătează…
podcast-episode-count =
    { $count ->
        [one] { $count } episod
        [few] { $count } episoade
       *[other] { $count } de episoade
    }
podcast-time-left = { $time } rămase

## Artists
settings-artist-info = Informații despre artist
fetch-artist-info = Preia imagini și informații despre artiști online
fetch-artist-info-description = Caută fotografii ale artiștilor (prin Deezer) și biografii (prin Wikipedia) la navigarea în modul Local sau MPD. Dezactivat implicit. Ignorat în modul Subsonic/Navidrome, care afișează întotdeauna informațiile despre artist ale serverului.
artist-bio-more = Arată mai mult
artist-bio-less = Arată mai puțin

## Home
home = Acasă
home-greeting-morning = Bună dimineața
home-greeting-afternoon = Bună ziua
home-greeting-evening = Bună seara
home-greeting-named = { $greeting }, { $name }
home-resume =
    Ai ajuns la { $count ->
        [one] 1 piesă
        [few] { $count } piese
       *[other] { $count } de piese
    } în { $album }.
home-subtitle =
    { $count ->
        [one] 1 album în bibliotecă
        [few] { $count } albume în bibliotecă
       *[other] { $count } de albume în bibliotecă
    }
home-welcome-title = Bun venit în Aulos
home-open-settings = Deschide setările
home-browse-radio = Răsfoiește radioul
home-no-history-hint = Începe să asculți, iar această pagină se va umple cu ce ai redat recent, favoritele lunii și albume de redescoperit.
home-most-played-month = Cele mai redate luna aceasta
home-top-artists-month = Top artiști luna aceasta
home-recently-added = Adăugate recent
home-rediscover = Redescoperă
home-rediscover-hint = Albume pe care nu le-ai redat de ceva vreme
home-random-picks = Selecție aleatorie
home-shuffle-picks = Amestecă selecția
home-plays =
    { $count ->
        [one] 1 redare
        [few] { $count } redări
       *[other] { $count } de redări
    }
home-decade-title = Anii { $decade }
home-decade-albums =
    { $count ->
        [one] 1 album
        [few] { $count } albume
       *[other] { $count } de albume
    }
home-decade-play = Redare aleatorie
home-decade-empty-hint = Niciun album din acest deceniu în bibliotecă
home-back = Înapoi

viz-toggle = Vizualizator

## Drawers (settings, providers, equalizer, lyrics, queue)
settings-library-description = Dosarele pe care Aulos le scanează după muzică.
settings-artist-tags = Etichete de artist
settings-artist-tags-description = Cum sunt citite din fișiere etichetele cu mai mulți artiști.
settings-playback-description = Tranziții și volum.
crossfade-description = Estompează între piese pentru tranziții mai line.
replay-gain-description = Egalizează volumul între piese sau albume.
settings-appearance = Aspect
settings-appearance-description = Cum arată biblioteca.
grid-size = Dimensiunea grilei
grid-size-description = Dimensiunea cardurilor de album, artist și altele.
settings-about-description = Versiune, licență și linkuri
queue-history-label = Redate recent

## Scrobbling
scrobbling = Scrobbling
scrobble-connect = Conectează
scrobble-disconnect = Deconectează
scrobble-auth-hint = Aprobă Aulos în fereastra de browser tocmai deschisă, apoi revino și apasă „Finalizează conectarea”.
scrobble-error = Eroare: { $message }
scrobble-error-server-url = Adresa serverului ListenBrainz trebuie să înceapă cu http:// sau https://
scrobble-error-no-keys = Introdu mai întâi cheia API și secretul Last.fm.
scrobble-error-no-token = Apasă mai întâi „Conectează”.
scrobble-import-cancel = Anulează importul
scrobble-import-done = { $imported } redări importate: { $matched } din { $fetched } ascultări au corespuns bibliotecii tale ({ $skipped } existau deja)
scrobble-import-cancelled = Import anulat după { $fetched } ascultări: { $imported } redări adăugate
scrobble-import-failed = Import oprit: { $message } ({ $imported } redări adăugate până acum)
home-because-you-listened = Pentru că ai ascultat { $artist }
home-in-library = În biblioteca ta
settings-search-placeholder = Caută în setări

## Playlist import / export (M3U)
settings-playlists = Liste de redare
settings-playlists-description = Cum sunt exportate listele de redare în fișiere M3U.
m3u-relative-paths = Folosește căi relative în listele exportate
m3u-relative-paths-description = Scrie căile pieselor relativ la fișierul listei, astfel încât lista să funcționeze în continuare dacă muți dosarul. Dezactivează pentru a scrie căi absolute.

## Mini player
mini-player = Mini player

## Compilations and album filters
settings-compilations = Compilații
settings-compilations-description = Albumele cu artiști diverși sunt grupate sub „Artiști diverși”.
show-compilations-in-artists = Arată compilațiile în vizualizarea artiștilor
show-compilations-in-artists-description = Afișează „Artiști diverși” în pagina Artiști. Compilațiile rămân mereu disponibile în pagina Albume.
filter-albums = Albume
filter-compilations = Compilații
filter-eps = EP-uri
filter-singles = Single-uri
filter-live = Live
filter-favourites = Favorite
release-kind-album = Album
release-kind-ep = EP
release-kind-single = Single
release-kind-live = Live
release-kind-compilation = Compilație
release-count-album =
    { $count ->
        [one] { $count } album
        [few] { $count } albume
       *[other] { $count } de albume
    }
release-count-ep =
    { $count ->
        [one] { $count } EP
        [few] { $count } EP-uri
       *[other] { $count } de EP-uri
    }
release-count-single =
    { $count ->
        [one] { $count } single
        [few] { $count } single-uri
       *[other] { $count } de single-uri
    }
release-count-live =
    { $count ->
        [one] { $count } album live
        [few] { $count } albume live
       *[other] { $count } de albume live
    }
release-count-compilation =
    { $count ->
        [one] { $count } compilație
        [few] { $count } compilații
       *[other] { $count } de compilații
    }
sort-recently-added = Adăugate recent
sort-added = Adăugate
sort-title = Titlu
sort-artist = Artist
sort-year = An
scan-progress-title = Se scanează { $root }

## Playback extras: stop after track, fades, party mode, auto-play, desktop integration
party-mode = Mod petrecere
party-mode-description = Redare aleatorie continuă din genurile de mai jos (întreaga bibliotecă dacă niciunul nu este selectat).
party-genres = Genuri pentru petrecere
auto-play = Redare automată
auto-play-description = Ce se redă când coada se termină.
auto-play-off = Oprit
auto-play-random = Aleatoriu
auto-play-similar = Similar
fade-duration = Estompare la început și sfârșit
fade-description = Estompează lin sunetul la redare, pauză, oprire sau trecerea la altă piesă.
settings-playback-extras = Estompări și redare continuă
settings-playback-extras-description = Tranziții cu estompare și ce se redă când coada se termină.
settings-desktop = Desktop
settings-desktop-description = Notificări, gestionarea energiei și comportamentul ferestrei.
notify-track-change = Notificări la schimbarea piesei
notify-track-change-description = Arată coperta și detaliile piesei când fereastra este în fundal.
inhibit-suspend = Împiedică suspendarea în timpul redării
inhibit-suspend-description = Menține calculatorul activ și ecranul aprins cât timp se redă muzică.
inhibit-reason = Se redă muzică
background-playback = Continuă redarea când fereastra este închisă
background-playback-description = Închiderea ferestrei minimizează Aulos cât timp se redă muzică, în loc să îl închidă.

## Properties drawer
album-properties = Proprietățile albumului
props-provider-unavailable = Serverul pentru această piesă nu este conectat.
props-not-applicable = n/a
props-artist = Artist
props-album = Album
props-year = An
props-date = Dată
props-source = Sursă
props-source-local = Bibliotecă locală
props-source-radio = Radio pe internet
props-source-podcast = Podcast
props-codec = Codec
props-bitrate = Rată de biți
props-sample-rate = Rată de eșantionare
props-bit-depth = Adâncime de biți
props-channels = Canale
props-duration = Durată
props-encoder = Codificator
props-tag-formats = Etichete
props-mode-cbr = constantă (CBR)
props-mode-vbr = variabilă (VBR)
props-mode-abr = medie (ABR)
props-mode-lossless = fără pierderi
props-nominal = nominal { $value }
props-audio-data = { $size } de audio
props-tracks = Piese
props-formats = Formate
props-sample-rates = Rate de eșantionare
props-bit-depths = Adâncimi de biți

## Tag editor settings
settings-tagger = Editor de etichete
settings-tagger-description = Căutări online și amprentare pentru editorul de etichete integrat.
settings-tagger-app-key = Cheia aplicației AcoustID
settings-tagger-user-key = Cheia ta API AcoustID
settings-tagger-caa-cover = Folosește coperta frontală din Cover Art Archive
settings-tagger-writing = Scrierea etichetelor
settings-tagger-id3v2-title = Versiunea ID3v2
settings-tagger-id3v2-desc = Versiunea scrisă în fișierele MP3. „Păstrează” lasă versiunea fișierului și folosește 2.4 pentru cele fără etichetă.
settings-tagger-id3v1-title = Eticheta ID3v1
settings-tagger-id3v1-desc = Eticheta veche de la sfârșitul fișierelor MP3. „Păstrează” o rescrie pe cea existentă și nu adaugă niciodată una.
settings-tagger-keep = Păstrează
settings-tagger-write = Scrie
settings-tagger-timestamps-title = Păstrează datele modificării
settings-tagger-timestamps-desc = Un fișier salvat își păstrează data ultimei modificări, astfel încât copiile de rezervă și sortarea după dată să nu îl vadă ca nou.
settings-tagger-verify-title = Verifică fișierele după salvare
settings-tagger-verify-desc = Citește fiecare fișier înapoi și raportează câmpurile care nu au supraviețuit scrierii.
settings-tagger-releases = Alegerea ediției MusicBrainz
settings-tagger-countries-title = Țări preferate
settings-tagger-countries-desc = Edițiile din aceste țări apar primele. Coduri de țară separate prin virgule, cea mai bună prima; XW înseamnă toată lumea.
settings-tagger-formats-title = Formate preferate
settings-tagger-formats-desc = Edițiile pe aceste medii apar primele, separate prin virgule, cea mai bună prima.
settings-tagger-types-title = Tipuri de ediții preferate
settings-tagger-types-desc = Tipuri de ediții care apar primele, precum Album sau EP, separate prin virgule.
settings-tagger-discouraged-title = Tipuri de ediții de evitat
settings-tagger-discouraged-desc = Alese doar când nimic altceva nu se potrivește, precum Compilation sau Bootleg.
settings-tagger-cover = Coperta
settings-tagger-cover-size-title = Dimensiunea copertei
settings-tagger-cover-size-desc = Dimensiunea descărcată din Cover Art Archive. Copertele mai mari fac fișiere mai mari.
settings-tagger-cover-fallback-title = Folosește coperta grupului de ediții
settings-tagger-cover-fallback-desc = Când ediția nu are copertă față, o folosește pe cea a altei ediții a aceluiași album.
settings-tagger-cover-extras-title = Alte imagini
settings-tagger-cover-extras-desc = Încorporează și aceste imagini când ediția le are.

## Tag editor
tagger-title = Editor de etichete
tagger-loading =
    { $count ->
        [one] Se citește { $count } fișier…
        [few] Se citesc { $count } fișiere…
       *[other] Se citesc { $count } de fișiere…
    }

## Tag editor: toolbar
tagger-add-files = Adaugă fișiere…
tagger-add-folder = Adaugă dosar…
tagger-submit = Trimite AcoustID-uri
tagger-submit-count = Trimite AcoustID-uri ({ $count })
tagger-save = Salvează
tagger-saving = Se salvează { $done } din { $total }…
tagger-revert = Anulează modificările
tagger-revert-all = Anulează toate modificările
tagger-remove = Elimină
tagger-clear = Golește
tagger-add-as-release-tooltip = Adaugă aceste fișiere ca ediție nouă pe MusicBrainz

## Tag editor: banners
tagger-dismiss = Ascunde
tagger-discard = Renunță
tagger-cancel = Anulează
tagger-open-settings = Deschide setările
tagger-scan-no-match = AcoustID nu a găsit nicio ediție pentru aceste fișiere ({ $identified } din { $total } identificate).
tagger-scan-failures =
    { $count ->
        [one] Un fișier nu a putut fi amprentat sau căutat.
        [few] { $count } fișiere nu au putut fi amprentate sau căutate.
       *[other] { $count } de fișiere nu au putut fi amprentate sau căutate.
    }
tagger-scan-cancel = Anulează scanarea
tagger-submitting = Se trimit amprentele către AcoustID…

## Tag editor: files
tagger-files-count =
    { $count ->
        [one] { $count } fișier
        [few] { $count } fișiere
       *[other] { $count } de fișiere
    }
tagger-selected-count = { $count } selectate
tagger-select-all = Selectează tot
tagger-unclustered = Fișiere fără album
tagger-various-artists = Artiști diverși
tagger-unknown-artist = Artist necunoscut
tagger-cluster-select = Selectează acest album
tagger-cluster-lookup = Caută acest album pe MusicBrainz
tagger-cluster-scan = Scanează acest album cu AcoustID
tagger-cluster-add-release = Adaugă acest album ca ediție pe MusicBrainz
tagger-empty-title = Niciun fișier încă
tagger-empty-hint = Adaugă fișiere audio sau un dosar pentru a le edita etichetele. Fișierele pot fi trimise aici și din bibliotecă cu „Editează etichetele…”.
tagger-status-modified = Modificări nesalvate
tagger-status-saving = Se salvează…
tagger-status-saved = Salvat
tagger-status-error = Nu s-a putut salva: { $error }
tagger-save-cancelled = Salvare anulată.
tagger-cancelled = Anulat.
tagger-save-changed-on-disk = Fișierul s-a modificat pe disc după ce a fost deschis. Reîncarcă-l sau salvează din nou pentru a-l suprascrie.
tagger-save-readback-failed = Fișierul a fost scris, dar recitirea lui pentru verificare a eșuat: { $error }
tagger-read-only-format = Acest format de fișier nu poate fi scris.
tagger-assignment = → { $number } { $title } { $score }%
tagger-unmatched = Nicio piesă corespunzătoare în ediție
tagger-acoustid-open = Deschide acest AcoustID pe acoustid.org
tagger-recording-open = Deschide înregistrarea pe MusicBrainz
tagger-submission-pending = Se trimite…
tagger-submission-submitted = Trimis
tagger-submission-failed = Trimitere eșuată: { $error }

## Tag editor: metadata
tagger-pane-files = Fișiere
tagger-metadata-title = Metadate
tagger-metadata-selection =
    { $count ->
        [one] 1 fișier selectat
        [few] { $count } fișiere selectate
       *[other] { $count } de fișiere selectate
    }
tagger-metadata-empty-title = Nimic selectat
tagger-metadata-empty-hint = Selectează unul sau mai multe fișiere pentru a le vedea și edita etichetele.
tagger-metadata-readonly = Fișierele selectate nu pot fi editate, deci etichetele lor sunt afișate doar pentru citire.
tagger-different-values = (valori diferite)
tagger-multiline-tooltip = Această valoare se întinde pe mai multe rânduri și nu poate fi editată aici.
tagger-multi-hint = Valori multiple: separă-le cu „; ”. Doar câmpurile de tip listă, precum genul sau artiștii, sunt împărțite.
tagger-revert-field = Readu acest câmp la ce se află pe disc
tagger-delete-field = Elimină acest câmp
tagger-add-field-custom = Numele câmpului personalizat
tagger-add-field-value = Valoare
tagger-add-field = Adaugă
tagger-add-field-known = Alege un câmp…
tagger-add-field-error-no-selection = Selectează mai întâi un fișier care poate fi editat.
tagger-add-field-error-no-key = Alege un câmp sau scrie un nume de câmp.
tagger-add-field-error-invalid-key = Numele unui câmp poate folosi doar caractere ASCII vizibile și fără „=”.
tagger-add-field-error-no-value = Scrie o valoare pentru câmp.

## Tag editor: cover art
tagger-cover-empty = Nicio imagine încorporată.
tagger-cover-revert = Anulează modificările imaginilor
tagger-cover-remove = Elimină această imagine
tagger-cover-in-files = în { $count } din { $total } fișiere
tagger-cover-placeholder = Se decodifică…
tagger-cover-details = { $mime } · { $size }
tagger-picture-front = Copertă față
tagger-picture-back = Copertă spate
tagger-picture-leaflet = Broșură
tagger-picture-media = Suport
tagger-picture-other = Altele
tagger-picture-tray = Interiorul carcasei
tagger-picture-liner = Note din broșură
tagger-picture-spine = Cotor
tagger-picture-track = Piesă
tagger-picture-obi = Bandă obi
tagger-picture-sticker = Autocolant
tagger-picture-poster = Poster
tagger-picture-watermark = Filigran
tagger-picture-raw = Brută, needitată
tagger-picture-matrix = Matriță sau zonă finală
tagger-picture-top = Partea de sus
tagger-picture-bottom = Partea de jos
tagger-picture-unknown = Tip necunoscut
tagger-cover-url-placeholder = Adresa imaginii (https://…)
tagger-cover-url-add = Adaugă de la adresă
tagger-ui-image-url-invalid = Introdu o adresă care începe cu http:// sau https://.
tagger-size-kb = { $value } KB
tagger-size-mb = { $value } MB

## Tag editor: MusicBrainz lookup
tagger-lookup-title = Căutare MusicBrainz
tagger-lookup-files =
    { $count ->
        [one] 1 fișier
        [few] { $count } fișiere
       *[other] { $count } de fișiere
    }
tagger-lookup-artist = Artist
tagger-lookup-album = Titlul albumului sau al ediției
tagger-lookup-barcode = Cod de bare
tagger-lookup-catalog-number = Număr de catalog
tagger-lookup-release-id = ID-ul ediției sau link
tagger-lookup-search = Caută
tagger-lookup-idle = Scrie un artist și un album, apoi caută.
tagger-lookup-searching = Se caută…
tagger-lookup-failed = Căutarea a eșuat: { $error }
tagger-lookup-none = Nicio ediție găsită. Ajustează artistul sau albumul și caută din nou.
tagger-lookup-tracks =
    { $count ->
        [one] 1 piesă
        [few] { $count } piese
       *[other] { $count } de piese
    }
tagger-lookup-loading-release = Se încarcă ediția…
tagger-lookup-release-failed = Ediția nu a putut fi încărcată: { $error }
tagger-lookup-acoustid-summary = AcoustID a asociat { $matched } din { $total } fișiere cu { $release }
tagger-lookup-matched = { $matched } din { $total } fișiere asociate
tagger-lookup-unused =
    { $count ->
        [one] O piesă din ediție nu are fișier.
        [few] { $count } piese din ediție nu au fișier.
       *[other] { $count } de piese din ediție nu au fișier.
    }
tagger-lookup-unmatched = Neasociate: { $files }
tagger-lookup-unmatched-more = Neasociate: { $files } și încă { $more }
tagger-lookup-open = Deschide pe MusicBrainz
tagger-lookup-open-discogs = Deschide pe Discogs
tagger-lookup-discard = Renunță la ediție
tagger-lookup-close = Închide
tagger-lookup-cover-loading = Se preia coperta frontală…
tagger-lookup-cover-none = Cover Art Archive nu are copertă frontală pentru această ediție.
tagger-lookup-cover-failed = Coperta frontală nu a putut fi preluată: { $error }
tagger-lookup-cover-found = Copertă frontală găsită în Cover Art Archive.

## Tag editor: tools
tagger-tab-fields = Câmpuri
tagger-tab-rename = Redenumire fișiere
tagger-tab-filename = Etichete din numele fișierului
tagger-tab-batch = Editare în masă
tagger-tab-match = Potrivire cu ediția
tagger-undo = Anulează
tagger-redo = Refă
tagger-col-file = Fișier
tagger-col-title = Titlu
tagger-col-artist = Artist
tagger-col-album = Album
tagger-col-track = Nr.
tagger-col-status = Stare
tagger-tools-select = Selectează fișiere pentru a folosi acest instrument.
tagger-tool-nochange = Nimic nu s-ar schimba.
tagger-rename-script = Script de denumire
tagger-rename-preset = Modele
tagger-rename-help = Sintaxa de denumire Picard: %artist%, %album%, $num(%tracknumber%,2). Un „/” începe un dosar nou.
tagger-rename-where = Mută în
tagger-rename-here = Lasă fiecare fișier în dosarul lui
tagger-rename-into = Un dosar ales de mine…
tagger-rename-pick-folder = Alege dosarul de destinație
tagger-rename-companions = Mută și versurile și fișierele cue
tagger-rename-art = Ia și coperțile din dosar
tagger-rename-prune = Șterge dosarele rămase goale
tagger-rename-error = Eroare de script la caracterul { $position }: { $message }
tagger-rename-summary = { $ready } de redenumit, { $unchanged } neschimbate, { $conflicts } în conflict
tagger-rename-apply = Redenumește fișierele ({ $count })
tagger-rename-conflict-duplicate = Alt fișier ar primi același nume
tagger-rename-conflict-exists = Există deja un fișier cu acest nume
tagger-rename-copy-only = Acest fișier este doar o copie a unui document; redenumește-l acolo de unde provine.
tagger-ui-renamed = Au fost redenumite { $count } fișiere.
tagger-ui-rename-partial = Au fost redenumite { $moved } fișiere, { $failed } au eșuat: { $error }
tagger-filename-pattern = Model
tagger-filename-help = Numește fiecare parte a numelui cu %câmp%, de exemplu %tracknumber% - %title%. Folosește / pentru a citi și numele dosarelor: %artist%/%album%/%title%. %ignore% sare peste text.
tagger-filename-underscores = Tratează liniile de subliniere ca spații
tagger-filename-summary = { $matched } din { $total } nume se potrivesc modelului
tagger-filename-nomatch = Numele nu se potrivește modelului
tagger-filename-apply = Setează etichetele ({ $count })
tagger-filename-error-empty = Introdu un model.
tagger-filename-error-nofields = Modelul nu numește niciun câmp. Folosește %title%, %artist% etc.
tagger-filename-error-variable = „{ $name }” nu este un nume de câmp.
tagger-filename-error-adjacent = Pune text între %{ $first }% și %{ $second }%.
tagger-batch-kind = Operație
tagger-batch-replace = Caută și înlocuiește
tagger-batch-case = Schimbă majusculele
tagger-batch-clean = Curăță spațiile
tagger-batch-affix = Adaugă prefix sau sufix
tagger-batch-number = Numerotează piesele
tagger-batch-copy = Copiază sau mută un câmp
tagger-batch-splitjoin = Împarte sau unește valorile
tagger-batch-field = Câmp
tagger-batch-all-text = Toate câmpurile text
tagger-batch-find = Caută
tagger-batch-with = Înlocuiește cu
tagger-batch-regex = Expresie regulată
tagger-batch-ignore-case = Ignoră majusculele
tagger-case-title = Fiecare Cuvânt Cu Majusculă
tagger-case-sentence = Majusculă la începutul propoziției
tagger-case-upper = MAJUSCULE
tagger-case-lower = minuscule
tagger-batch-prefix = Prefix
tagger-batch-suffix = Sufix
tagger-batch-start = Începe de la
tagger-batch-restart = Reia numerotarea
tagger-batch-restart-never = Niciodată
tagger-batch-restart-folder = În fiecare dosar
tagger-batch-restart-disc = La fiecare disc
tagger-batch-total-tracks = Setează și numărul de piese
tagger-batch-discs = Numere de disc
tagger-batch-discs-keep = Păstrează
tagger-batch-discs-folder = Un disc pe dosar
tagger-batch-total-discs = Setează și numărul de discuri
tagger-batch-order-hint = Fișierele sunt numerotate în ordinea listei.
tagger-batch-from = Din
tagger-batch-to = În
tagger-batch-copy-mode = Dacă ținta are deja o valoare
tagger-copy-overwrite = Înlocuiește-o
tagger-copy-empty = Păstrează-o
tagger-copy-append = Adaugă după ea
tagger-copy-prepend = Pune înaintea ei
tagger-batch-separator = Separator
tagger-batch-clear-source = Golește apoi câmpul sursă
tagger-batch-split = Împarte
tagger-batch-join = Unește
tagger-batch-summary = S-ar schimba { $changed } din { $total } fișiere
tagger-batch-apply = Aplică ({ $count })
tagger-batch-error-find = Introdu textul de căutat.
tagger-batch-error-regex = Expresie nevalidă: { $error }
tagger-batch-error-field = Alege un câmp.
tagger-ui-tool-applied = Au fost modificate { $count } fișiere.
tagger-match-files = Fișiere și piese
tagger-match-no-track = Nicio piesă
tagger-match-fields = Modificări din ediție
tagger-match-col-field = Câmp
tagger-match-col-now = Acum
tagger-match-col-release = Ediție
tagger-match-keep-all = Păstrează tot ce am
tagger-match-take-all = Ia tot din ediție
tagger-match-reapply = Aplică din nou
tagger-match-undone = Ediția nu mai este aplicată fișierelor.
tagger-match-nochange = Ediția nu schimbă niciun câmp.
tagger-match-versions = Alte versiuni
tagger-match-versions-load = Arată
tagger-match-versions-loading = Se încarcă versiunile…
tagger-match-versions-failed = Versiunile nu au putut fi încărcate: { $error }
tagger-match-versions-none = Această ediție nu are alte versiuni.
tagger-match-versions-current = Curentă
tagger-lookup-found = Ediții găsite: { $count }

## Tag editor: field names
tagger-field-title = Titlu
tagger-field-artist = Artist
tagger-field-album = Album
tagger-field-albumartist = Artist album
tagger-field-date = Dată
tagger-field-genre = Gen
tagger-field-tracknumber = Numărul piesei
tagger-field-totaltracks = Total piese
tagger-field-discnumber = Numărul discului
tagger-field-totaldiscs = Total discuri
tagger-field-discsubtitle = Subtitlul discului
tagger-field-compilation = Compilație
tagger-field-comment = Comentariu
tagger-field-lyrics = Versuri
tagger-field-artists = Artiști
tagger-field-composer = Compozitor
tagger-field-lyricist = Textier
tagger-field-conductor = Dirijor
tagger-field-arranger = Aranjor
tagger-field-producer = Producător
tagger-field-engineer = Inginer de sunet
tagger-field-mixer = Mixer
tagger-field-remixer = Remixer
tagger-field-originaldate = Data lansării originale
tagger-field-originalyear = Anul lansării originale
tagger-field-label = Casă de discuri
tagger-field-catalognumber = Număr de catalog
tagger-field-barcode = Cod de bare
tagger-field-isrc = ISRC
tagger-field-asin = ASIN
tagger-field-media = Suport
tagger-field-releasecountry = Țara lansării
tagger-field-releasestatus = Starea ediției
tagger-field-releasetype = Tipul ediției
tagger-field-script = Scriere
tagger-field-language = Limbă
tagger-field-bpm = BPM
tagger-field-key = Tonalitate
tagger-field-mood = Stare
tagger-field-grouping = Grupare
tagger-field-copyright = Drepturi de autor
tagger-field-license = Licență
tagger-field-encodedby = Codificat de
tagger-field-encodersettings = Setări codificator
tagger-field-website = Site web
tagger-field-titlesort = Ordinea de sortare a titlului
tagger-field-artistsort = Ordinea de sortare a artistului
tagger-field-albumsort = Ordinea de sortare a albumului
tagger-field-albumartistsort = Ordinea de sortare a artistului albumului
tagger-field-composersort = Ordinea de sortare a compozitorului
tagger-field-musicbrainz-recordingid = ID înregistrare MusicBrainz
tagger-field-musicbrainz-trackid = ID piesă MusicBrainz
tagger-field-musicbrainz-albumid = ID ediție MusicBrainz
tagger-field-musicbrainz-artistid = ID artist MusicBrainz
tagger-field-musicbrainz-albumartistid = ID artist ediție MusicBrainz
tagger-field-musicbrainz-releasegroupid = ID grup de ediții MusicBrainz
tagger-field-musicbrainz-workid = ID lucrare MusicBrainz
tagger-field-musicbrainz-discid = ID disc MusicBrainz
tagger-field-musicbrainz-labelid = ID casă de discuri MusicBrainz
tagger-field-acoustid-id = AcoustID
tagger-field-acoustid-fingerprint = Amprentă AcoustID
tagger-field-replaygain-track-gain = Câștig ReplayGain piesă
tagger-field-replaygain-track-peak = Vârf ReplayGain piesă
tagger-field-replaygain-album-gain = Câștig ReplayGain album
tagger-field-replaygain-album-peak = Vârf ReplayGain album

## Tag editor page (navigation and notices)
tagger-notice-no-audio = Nu s-a găsit niciun fișier audio în acel dosar.
tagger-notice-no-user-key = Salvează cheia ta API AcoustID în Setări pentru a trimite amprente.
tagger-notice-keyring-failed = Nu s-a putut citi cheia AcoustID din keyring: { $error }
tagger-task-failed = O sarcină din fundal a eșuat: { $error }
tagger-fingerprint-failed = Calcularea amprentei a eșuat.
tagger-scan-no-key = Nu este configurată nicio cheie de aplicație AcoustID.
tagger-lookup-bad-release-id = „{ $id }” nu este un id de ediție.
tagger-discogs-no-token = Căutarea pe Discogs necesită un token de acces personal. Adaugă unul în Setări → Editor de etichete.
tagger-cover-too-large = Coperta este mai mare de 20 MiB.
tagger-cover-not-an-image = Cover Art Archive a răspuns cu ceva ce nu este o imagine.

language = Limbă
language-desc = Limba interfeței. Modificările se aplică imediat.
language-system = Implicită a sistemului

# --- browse.ftl ---
# props (views/properties.rs)
props-tab-track = Piesă
props-tab-album = Album
props-empty-title = Nimic selectat
props-empty-hint = Deschide Proprietăți din meniul unei piese sau al unui album.
props-reading-file = Se citește fișierul…
props-reading-files = Se citesc fișierele…
props-read-file-failed = Fișierul nu a putut fi citit: { $error }
props-read-files-failed = Fișierele nu au putut fi citite: { $error }
props-container = Container
props-size = Dimensiune
props-replaygain-track = ReplayGain piesă
props-replaygain-album = ReplayGain album
props-location = Locație
props-not-read = Necitit
props-not-read-count =
    { $count ->
        [one] { $count } piesă
        [few] { $count } piese
       *[other] { $count } de piese
    }
props-album-not-in-library = { $album } nu se află în bibliotecă

# songs (views/songs.rs)
songs-total-days-hours = { $days } z { $hours } h
songs-total-hours-minutes = { $hours } h { $minutes } m
songs-total-minutes = { $minutes } m
songs-shuffle-all = Amestecă tot
songs-empty-title = Nicio melodie încă
songs-empty-body = Adaugă un dosar de muzică în Setări și Aulos va completa această listă.
songs-no-search-matches-title = Nicio melodie potrivită
songs-no-search-matches-body = Nimic din biblioteca ta nu se potrivește cu „{ $query }”.

# genres (views/genres.rs)
genres-song-count =
    { $count ->
        [one] { $count } melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }
genres-album-count =
    { $count ->
        [one] { $count } album
        [few] { $count } albume
       *[other] { $count } de albume
    }
genres-summary = { $songs } · { $albums } · { $duration }
genres-scanning = Se scanează biblioteca…
genres-empty-title = Niciun gen încă
genres-empty-body = Genurile provin din etichetele muzicii tale. Melodiile fără etichetă de gen nu sunt listate aici.
genres-no-matches-title = Niciun gen potrivit
genres-no-matches-body = Niciun gen nu se potrivește cu „{ $query }”.
genres-not-found-title = Gen negăsit
genres-not-found-body = Nu există melodii etichetate „{ $name }” în această bibliotecă.
genres-all = Toate genurile
genres-detail-empty-title = Nicio melodie în acest gen
genres-detail-empty-body = Nimic etichetat cu acest gen nu a putut fi încărcat din sursa activă.
genres-play-in-order = Redă în ordine
genres-top-artists = Top artiști

# folders (views/folders.rs)
folders-empty-title = Niciun dosar încă
folders-empty-body = Adaugă un dosar de muzică în Setări, iar structura lui de directoare va apărea aici.
folders-song-count =
    { $count ->
        [one] { $count } melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }

# menus (views/menus.rs)
menus-go-to-genre = Mergi la gen
menus-new-playlist = Listă de redare nouă…
menus-no-playlists = Nicio listă de redare încă
menus-album-not-in-library = { $album } nu se află în bibliotecă
menus-no-tracks-for = Nicio piesă pentru { $name }
menus-new-playlist-title = Listă de redare nouă
menus-prompt-name = Nume
menus-prompt-name-hint = Numele listei de redare
menus-prompt-create = Creează
menus-key-enter = Enter
key-esc = Esc

# artists (views/artists.rs)
artists-filter-album-artists = Artiști de album
artists-filter-all-credited = Toți cei creditați
artists-photos-hint = Fotografiile apar când Date online › Fotografii ale artiștilor este activat. Până atunci, artiștii primesc inițiale pe un fundal colorat.
artists-no-matches-title = Niciun artist potrivit
artists-no-matches-body = Nimic din artiștii tăi nu se potrivește cu „{ $query }”.
artists-no-favourites-title = Niciun artist favorit
artists-no-favourites-body = Marchează câteva melodii cu inimioară, iar artiștii lor vor apărea aici.
artists-empty-title = Niciun artist încă
artists-empty-body = Adaugă un dosar de muzică sau conectează un server MPD sau Subsonic. Artiștii apar imediat ce primele fișiere sunt scanate.
artists-column-artist = Artist
artists-column-length = Durată
artists-loading = Se încarcă biblioteca…
artists-not-found-title = Artist negăsit
artists-not-found-body = „{ $name }” nu mai este în biblioteca ta.
artists-all = Toți artiștii
artists-summary = { $albums } · { $songs } · { $duration }
artists-song-count =
    { $count ->
        [one] { $count } melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }
artists-more = Mai multe
artists-top-tracks = Piese de top
artists-about = Despre
artists-bio-source = prin MusicBrainz · Wikipedia
artists-no-bio = Nu s-a găsit nicio biografie pentru acest artist.
artists-online-opt-in = Datele online sunt opționale · Setări › Date online

# expanded (views/expanded.rs)
expanded-nothing-playing = Nimic nu se redă
expanded-collapse-tip = Restrânge (Esc)
expanded-heading-album = Se redă din albumul
expanded-heading-now-playing = Se redă acum
expanded-mute = Dezactivează sunetul
expanded-unmute = Activează sunetul
expanded-more = Mai multe
expanded-replaygain-chip = RG { $gain } dB
expanded-up-next = Urmează
expanded-nothing-queued = Nimic în coadă
expanded-more-queued = încă { $count } · { $duration }
expanded-lyrics-searching = Se caută versuri…
expanded-lyrics-not-found = Nu s-au găsit versuri
expanded-lyrics-not-found-hint = Nimic încorporat în fișier sau publicat online.
expanded-lyrics-none = Fără versuri
expanded-lyrics-none-hint = Niciunul încorporat în fișier sau într-un .lrc alăturat.
expanded-search-online = Caută online

# --- library.ftl ---
# albums (views/albums.rs)
albums-no-match-search-title = Niciun album potrivit
albums-no-match-search-body = Nimic din biblioteca ta nu se potrivește cu această căutare.
albums-no-match-search-clear = Șterge căutarea
albums-no-match-filters-title = Niciun album nu se potrivește cu aceste filtre
albums-no-match-filters-body = Încearcă alt tip, deceniu sau gen.
albums-no-match-filters-clear = Șterge filtrele
albums-filter-all = Toate
albums-filter-eps = EP-uri
albums-filter-singles = Single-uri
albums-filter-compilations = Compilații
albums-filter-live = Live
albums-filter-decade = Deceniu
albums-filter-any-decade = Orice deceniu
albums-filter-any-genre = Orice gen
albums-filter-favourites = Favorite
albums-search-match-summary = din { $total } albume se potrivesc cu „{ $query }”
albums-search-artist-count =
    { $count ->
        [one] { $count } artist
        [few] { $count } artiști
       *[other] { $count } de artiști
    }
albums-search-song-count =
    { $count ->
        [one] { $count } melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }
albums-search-clears = șterge
search-showing = Se afișează { $shown } din { $total }
albums-scanning = Se scanează biblioteca…
albums-empty-title = Încă nimic pe rafturi
albums-empty-body = Adaugă un dosar de muzică sau conectează un server MPD sau Subsonic. Scanarea rulează în fundal — redă primul album imediat ce apare.
albums-empty-add-folder = Adaugă dosar de muzică
albums-empty-connect-server = Conectează un server
albums-playing-badge = Se redă
albums-column-album = Album
albums-column-year = An
albums-column-kind = Tip
albums-column-tracks = Piese
albums-column-length = Durată
albums-column-quality = Calitate
albums-kind-album = Album
albums-kind-compilation = Compilație
albums-duration-hours = { $hours } h { $minutes } min
albums-duration-minutes = { $minutes } min
albums-detail-loading-title = Se încarcă albumul…
albums-detail-loading-body = Biblioteca este încă în curs de scanare.
albums-detail-missing-title = Album negăsit
albums-detail-missing-body = Nu mai este în biblioteca ta.
albums-disc = Disc { $number }
albums-song-count =
    { $count ->
        [one] { $count } melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }

# home (views/home.rs)
home-similar-hint = Artiști care ți-ar putea plăcea
home-not-in-library = Nu este în biblioteca ta
home-empty-scanning-body = Se scanează biblioteca… Sugestiile vor apărea imediat ce muzica ta este indexată.
home-empty-body = Adaugă un dosar de muzică sau conectează un server în Setări. Radioul pe internet și podcasturile funcționează fără nicio bibliotecă.
source-unavailable-offline-title = { $name } nu poate fi contactat
source-unavailable-offline-body = Verifică adresa serverului și conexiunea sau treci la altă sursă.
source-unavailable-connecting-title = Se conectează la { $name }…
source-unavailable-connecting-body = Biblioteca apare imediat ce serverul răspunde.
source-unavailable-empty-title = { $name } nu are muzică
source-unavailable-empty-body = Serverul a răspuns, dar biblioteca lui este goală. Treci la altă sursă sau verifică serverul.
source-switch = Schimbă sursa
home-shuffle-everything = Amestecă tot
home-browse-albums = Răsfoiește albumele
home-see-all = Vezi tot
home-open-on-site = Deschide { $name } pe { $site }
home-link-not-https = De aici se pot deschide doar linkuri securizate https://.
home-favourites = Favorite
home-favourites-of-month = Favoritele din { $month }
home-song-count =
    { $count ->
        [one] 1 melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }
home-decades = Decenii
home-decade-empty-title = Niciun album
home-month-1 = ianuarie
home-month-2 = februarie
home-month-3 = martie
home-month-4 = aprilie
home-month-5 = mai
home-month-6 = iunie
home-month-7 = iulie
home-month-8 = august
home-month-9 = septembrie
home-month-10 = octombrie
home-month-11 = noiembrie
home-month-12 = decembrie

# playlists (views/playlists.rs)
playlists-duration-hm = { $hours } h { $minutes } m
playlists-duration-m = { $minutes } m
playlists-duration-s = { $seconds } s
playlists-song-count =
    { $count ->
        [one] 1 melodie
        [few] { $count } melodii
       *[other] { $count } de melodii
    }
playlists-meta-duration = { $songs } · { $duration }
playlists-meta-rules = { $rules } · { $songs }
playlists-matching-songs = { $count } din { $total } melodii potrivite
playlists-smart-meta = { $count } · se actualizează live
playlists-smart-meta-duration = { $count } · { $duration } · se actualizează live
playlists-new = Listă de redare nouă
playlists-import-tooltip = Importă fișier de listă de redare
playlists-section-smart = Inteligente
playlists-menu-rename = Redenumește…
playlists-menu-export = Exportă…
playlists-menu-delete = Șterge…
playlists-empty-title = Nicio listă de redare încă
playlists-empty-body = Creează o listă de redare, construiește una inteligentă pe baza unor reguli sau importă un fișier M3U / PLS.
playlists-pick-title = Alege o listă de redare
playlists-pick-body = Selectează o listă de redare din stânga pentru a-i vedea melodiile.
playlists-kind-playlist = Listă de redare
playlists-kind-smart = Listă de redare inteligentă
playlists-kind-smart-label = Listă de redare inteligentă
playlists-edit-rules = Editează regulile
playlists-export = Exportă
playlists-no-songs = Nicio melodie încă. Adaugă melodii din meniul oricărei piese.
playlists-no-songs-smart = Nicio melodie nu se potrivește cu aceste reguli.
playlists-order-random = aleatoriu
playlists-order-asc = după { $field }, crescător
playlists-order-desc = după { $field }, descrescător
playlists-editor-name = Nume
playlists-name-placeholder = Numele listei de redare
playlists-editor-match = Potrivește
playlists-editor-match-all = toate
playlists-editor-match-any = oricare
playlists-editor-of-rules = dintre aceste reguli
playlists-editor-from = de la
playlists-editor-and = și
playlists-editor-to = la
playlists-editor-songs = melodii
playlists-editor-picked = alese
playlists-editor-matches-tail =
    { $count ->
        [one] melodie se potrivește
        [few] melodii se potrivesc
       *[other] de melodii se potrivesc
    }
playlists-editor-counting = Se numără potrivirile…
playlists-editor-save = Salvează regulile
playlists-cancel = Anulează
playlists-create-hint-smart = O listă de redare inteligentă se completează singură pe baza regulilor pe care le stabilești în continuare.
playlists-create-hint-plain = O listă de redare goală; adaugă melodii din meniul oricărei piese.
playlists-create = Creează
playlists-rename-title = Redenumește lista de redare
playlists-delete-title = Ștergi „{ $name }”?
playlists-delete-body = Acțiunea nu poate fi anulată. Melodiile rămân în biblioteca ta.
playlists-export-empty = Această listă de redare este goală, nu există nimic de exportat
playlists-export-done = { $count } melodii exportate în { $file }
playlists-export-done-skipped = { $count } melodii exportate în { $file } ({ $skipped } care nu sunt fișiere locale au fost omise)
playlists-export-failed = Exportul listei de redare a eșuat: { $reason }
playlists-filter-m3u = Listă de redare M3U
playlists-filter-import = Liste de redare (M3U, M3U8, PLS)
playlists-export-dialog-title = Exportă lista de redare
playlists-import-dialog-title = Importă liste de redare

# --- media.ftl ---
# ---- radio view
radio-mode-name = Nume
radio-mode-tag = Etichetă
radio-mode-country = Țară
radio-tab-saved = Salvate · { $count }
radio-add-name-placeholder = Numele stației (opțional)
radio-search-by-name = Caută stații după nume
radio-search-by-tag = Caută după etichetă, de ex. jazz
radio-search-by-country = Cod de țară, de ex. RO
radio-filter-saved = Filtrează stațiile salvate
radio-sort-label = Sortare: { $order }
radio-saved-empty-title = Nicio stație salvată
radio-saved-empty-body = Găsește stații în Descoperă și atinge inimioara sau adaugă o adresă URL de flux.
radio-open-discover = Deschide Descoperă
radio-unreachable-title = Directorul de stații nu poate fi contactat
radio-unreachable-body = { $count ->
    [one] Descoperă are nevoie de directorul online de stații. Stația ta salvată ({ $count }) se redă în continuare.
    [few] Descoperă are nevoie de directorul online de stații. Cele { $count } stații salvate se redau în continuare.
   *[other] Descoperă are nevoie de directorul online de stații. Cele { $count } de stații salvate se redau în continuare.
}
radio-go-to-saved = Mergi la Salvate
radio-votes = { $count ->
    [one] { $votes } vot
    [few] { $votes } voturi
   *[other] { $votes } de voturi
}
radio-on-air = ÎN EMISIE
radio-now = ♪ Acum: { $title }
radio-remove-from-saved = Elimină din salvate
radio-save-station = Salvează stația
radio-rename = Redenumește
radio-removed-toast = { $name } a fost eliminată din stațiile salvate
radio-adding-toast = Se adaugă stația…

# ---- podcasts view
podcasts-all-shows = Toate emisiunile
podcasts-refresh-all-feeds = Reîmprospătează toate fluxurile
podcasts-refresh-failed-title = { $count ->
    [one] Nu s-a putut reîmprospăta { $count } flux
    [few] Nu s-au putut reîmprospăta { $count } fluxuri
   *[other] Nu s-au putut reîmprospăta { $count } de fluxuri
}
podcasts-names-two = { $a } și { $b }
podcasts-names-many = { $a }, { $b } și încă { $more }
podcasts-refresh-failed-detail = { $names }: { $reason }.
podcasts-refresh-failed-unreachable = { $names } nu a putut fi contactat.
podcasts-cached-ago = Se afișează episoade din cache de acum { $age }.
podcasts-dismiss = Ascunde
podcasts-retrying = Se reîncearcă…
podcasts-age-minutes = { $count ->
    [one] { $count } minut
    [few] { $count } minute
   *[other] { $count } de minute
}
podcasts-age-hours = { $count ->
    [one] { $count } oră
    [few] { $count } ore
   *[other] { $count } de ore
}
podcasts-age-days = { $count ->
    [one] { $count } zi
    [few] { $count } zile
   *[other] { $count } de zile
}
podcasts-none-title = Niciun abonament încă
podcasts-none-body = Găsește emisiuni în Descoperă sau lipește o adresă URL de flux RSS. Episoadele noi apar aici și în Acasă.
podcasts-open-discover = Deschide Descoperă
podcasts-menu-open = Deschide
podcasts-menu-unsubscribe = Dezabonează-te…
podcasts-filter-unplayed-count = Neredate · { $count }
podcasts-filter-downloaded-count = Descărcate · { $count }
podcasts-filter-episodes = Filtrează episoadele
podcasts-no-episodes-title = Niciun episod
podcasts-no-episodes-body = Acest flux nu are încă episoade.
podcasts-no-episodes-match = Niciun episod nu se potrivește cu filtrul
podcasts-show-caps = EMISIUNE
podcasts-continue = Continuă
podcasts-latest = Cele mai recente
podcasts-unsubscribe-hover = Șterge și episoadele descărcate și pozițiile de redare
podcasts-refresh-this-feed = Reîmprospătează acest flux
podcasts-new-badge = NOU
podcasts-ep-cancelling = Se anulează…
podcasts-ep-downloading-pct = Se descarcă · { $pct }%
podcasts-ep-downloading = Se descarcă…
podcasts-ep-played = Redat
podcasts-ep-in-progress = În curs
podcasts-ep-unplayed-dur = Neredat · { $time }
podcasts-ep-unplayed = Neredat
podcasts-cancel-download = Anulează descărcarea
podcasts-downloaded-remove = Descărcat — fă clic pentru a elimina
podcasts-download-offline = Descarcă pentru ascultare offline
podcasts-play-pause = Redă / pauză
podcasts-mark-unplayed = Marchează ca neredat
podcasts-mark-played = Marchează ca redat
podcasts-remove-download = Elimină descărcarea
podcasts-download = Descarcă
podcasts-search-hint = Caută podcasturi sau lipește o adresă URL de flux
podcasts-search-failed = Nu s-au putut căuta podcasturi
podcasts-no-shows-body = Încearcă alt nume sau lipește direct adresa URL a fluxului.
podcasts-discover-title = Descoperă podcasturi
podcasts-discover-body = Caută în director după numele emisiunii sau lipește o adresă URL de flux RSS și apasă Enter.
podcasts-cadence-daily = Zilnic
podcasts-cadence-twice-weekly = De două ori pe săptămână
podcasts-cadence-weekly = Săptămânal
podcasts-cadence-biweekly = La două săptămâni
podcasts-cadence-monthly = Lunar
podcasts-dur-hm = { $h } h { $m } min
podcasts-dur-m = { $m } min
podcasts-dur-s = { $s } s
podcasts-subscribing-toast = Se abonează…

# ---- converter view
converter-title = Convertor
converter-lab-badge = LAB
converter-experimental-note = Experimental. Originalele nu sunt niciodată modificate; ieșirea merge în
converter-dir-error = Dosarul de ieșire nu a putut fi folosit: { $error }
converter-error-replaces-source = Suprascrierea ar înlocui fișierul sursă. Alegeți alt dosar de ieșire sau altă opțiune pentru fișierele existente.
converter-change-folder = Schimbă dosarul
converter-ffmpeg-missing = { $format } necesită ffmpeg, care nu a fost găsit în acest sistem. Instalează-l pentru a converti în acest format.
converter-checking-ffmpeg = Se verifică prezența ffmpeg…
converter-pane-output = Ieșire
converter-queue-title = Coadă
converter-summary = { $jobs ->
    [one] { $jobs } sarcină · { $done } terminate
    [few] { $jobs } sarcini · { $done } terminate
   *[other] { $jobs } de sarcini · { $done } terminate
}
converter-summary-failed = { $failed } eșuate
converter-empty-title = Nimic de convertit
converter-empty-body = Adaugă fișiere audio, fișiere video sau o fișă CUE — sau trage-le aici. Originalele nu sunt niciodată modificate.
converter-resume = Reia
converter-resume-tooltip = Reia coada
converter-pause-tooltip = Pune coada în pauză
converter-file-fallback = FIȘIER
converter-done-size = Terminat · { $size }
converter-meta-convert = { $source } → { $target }
converter-meta-cue-one-file = CUE, un fișier → { $target }
converter-meta-cue-track = Împărțire CUE · piesa { $current } din { $total } → { $target }
converter-meta-cue-tracks = { $total ->
    [one] Împărțire CUE · { $total } piesă → { $target }
    [few] Împărțire CUE · { $total } piese → { $target }
   *[other] Împărțire CUE · { $total } de piese → { $target }
}
converter-meta-cue-split = Împărțire CUE → { $target }
converter-meta-khz = { $khz } kHz
converter-meta-mono = mono
converter-meta-stereo = stereo
converter-show-in-folder = Arată în dosar
converter-details = Detalii
converter-details-close = Închide
converter-details-copy = Copiază raportul
converter-details-error = Eroare
converter-details-warnings = Avertismente
converter-details-outputs = Fișiere scrise
converter-details-skipped = Omise (există deja): { $count }
converter-details-more = … și încă { $count }
converter-details-nothing = Nimic de raportat.
converter-details-copied = Raport copiat
converter-remove-from-queue = Elimină din coadă
converter-remove-from-list = Elimină din listă
converter-paused-percent = În pauză · { $percent }%
converter-progress-cue = { $percent }% · { $current }/{ $total }
converter-progress-eta = { $percent }% · { $time } rămase
converter-hidden-track = Piesă ascunsă
converter-warning-track = Piesa { $track }: { $message }
converter-warning-truncated = Sursa se termină cu { $seconds } s mai devreme decât ar trebui (fișier corupt sau tăiat); rezultatul este mai scurt cu atât.
converter-warning-truncated-unknown = Sursa este deteriorată sau tăiată; rezultatul poate fi mai scurt decât se aștepta.
converter-warning-clipped = { $samples } eșantioane au depășit scala maximă și au fost tăiate.
converter-warning-no-replaygain = Sursa nu are etichete ReplayGain de aplicat.
converter-warning-tags = Sunetul a fost convertit, dar etichetele nu au putut fi scrise: { $reason }
converter-warning-rate = Formatul nu poate fi scris la { $requested } kHz; s-au folosit { $used } kHz.
converter-split-cue = Împarte după fișa CUE
converter-copy-tags = Copiază etichetele și coperta
converter-copy-tags-hint = Etichetele, ReplayGain și coperta frontală sunt păstrate
converter-pick-source-folder-title = Alege un folder de convertit
converter-existing = Dacă fișierul există
converter-existing-rename = Păstrează ambele (redenumește)
converter-existing-skip = Omite
converter-existing-overwrite = Suprascrie
converter-resampler = Reeșantionare
converter-resampler-fast = Rapidă
converter-resampler-balanced = Echilibrată
converter-resampler-best = Cea mai bună
converter-gain = ReplayGain
converter-gain-keep = Păstrează etichetele
converter-gain-apply = Aplică pe sunet
converter-gain-scan = Măsoară și etichetează
converter-gain-normalize = Normalizează volumul
converter-pregap = Pauze CUE
converter-pregap-append = La sfârșitul piesei anterioare
converter-pregap-prepend = La începutul piesei următoare
converter-pregap-discard = Elimină
converter-strict = Eșuează la surse deteriorate
converter-strict-hint = Altfel, un fișier tăiat sau corupt este convertit cât se poate citi și marcat cu un avertisment
converter-advanced = Opțiuni avansate
converter-dither = Dithering
converter-dither-auto = Automat
converter-dither-off = Niciodată
converter-dither-on = Întotdeauna
converter-dsd-rate = Rata DSD către PCM
converter-target-loudness = Volum țintă
converter-lufs = { $value } LUFS
converter-limiter = Limitator de vârfuri
converter-limiter-hint = Împiedică amplificarea să taie cele mai puternice vârfuri
converter-cover = Copertă
converter-cover-front = Doar coperta din față
converter-cover-all = Toate imaginile
converter-cover-none = Niciuna
converter-gapless = Fără pauze (gapless)
converter-gapless-hint = Elimină întârzierea și umplutura codificatorului din sursele MP3 și AAC
converter-ffmpeg-path = Program ffmpeg
converter-ffmpeg-auto = Detectează automat
converter-ffmpeg-browse = Răsfoiește
converter-ffmpeg-recheck = Verifică din nou
converter-ffmpeg-found = Găsit: { $version }
converter-ffmpeg-not-found = Niciun ffmpeg funcțional în această locație.
converter-pick-ffmpeg-title = Alege programul ffmpeg
converter-skipped = Omis (există deja)
converter-nothing-queued = Nimic în coadă
converter-queued-files = { $count ->
    [one] { $count } fișier
    [few] { $count } fișiere
   *[other] { $count } de fișiere
}
converter-queue-estimate = { $files } · ~{ $from } → ~{ $to }
converter-queue-target = { $files } → { $target }
converter-more-formats = Mai multe formate…
converter-depth-na = n/a pentru { $format }
converter-channels = Canale
converter-compression = Compresie
converter-compression-level = Nivel { $level }
converter-quality-value = Calitate { $q }
converter-lossless = Fără pierderi
converter-channels-keep = Păstrează
converter-channels-mono = Mono
converter-channels-stereo = Stereo
converter-pattern-label = Șablon pentru numele fișierului
converter-presets = Presetări
converter-preset-pick = Alege o presetare…
converter-preset-flac-archive = Arhivă FLAC (nivel 8)
converter-preset-flac-cd = FLAC calitate CD (16 biți, 44,1 kHz)
converter-preset-opus-speech = Opus pentru voce (24 kbps, mono)
converter-preset-opus-phone = Opus pentru telefoane (64 kbps)
converter-preset-opus-music = Opus pentru muzică (128 kbps)
converter-preset-mp3-portable = MP3 pentru playere vechi (VBR V2)
converter-preset-name = Numele presetării
converter-preset-save = Salvează
converter-preset-rename = Redenumește
converter-preset-delete = Șterge
converter-preset-empty-name = Dă un nume presetării.
converter-preset-name-taken = Altă presetare are deja acest nume.
converter-pattern-hint = { $tokens } — / creează dosare
converter-cue-hint = Se aplică fișelor .cue adăugate în coadă
converter-cue-found = { $count ->
    [one] { $name } · { $count } piesă găsită
    [few] { $name } · { $count } piese găsite
   *[other] { $name } · { $count } de piese găsite
}
converter-output-folder = Dosar de ieșire
converter-open = Deschide
converter-filter-name = Fișiere audio, video și CUE
converter-pick-files-title = Selectează fișiere audio sau video ori o fișă CUE
converter-pick-folder-title = Selectează dosarul de ieșire
converter-web-downloads = Descărcări din browser
converter-web-output-hint = Fără un dosar ales, browserul descarcă fișierele convertite: un fișier așa cum este, mai multe într-un singur zip. Etichetele și copertele nu sunt copiate în browser.
converter-web-too-large = { $count ->
    [one] Un fișier este prea mare pentru a fi deschis în browser și a fost omis.
    [few] { $count } fișiere sunt prea mari pentru a fi deschise în browser și au fost omise.
   *[other] { $count } de fișiere sunt prea mari pentru a fi deschise în browser și au fost omise.
}

# --- settings-.ftl ---
# Settings page: sections and navigation
settings-sec-sources = Surse
settings-sec-online = Date online
settings-sec-startup = Pagina de pornire
settings-sec-desktop = Redare în fundal
settings-no-match-title = Nicio setare potrivită
settings-no-match-hint = Încearcă alt cuvânt, precum redare sau scrobble.
settings-badge-network = REȚEA

# Settings page: notices and toasts
settings-import-failed = Importul din { $service } a eșuat: { $reason }
settings-import-cancelled = Importul din { $service } a fost anulat
settings-import-done =
    { $count ->
        [one] 1 redare importată din { $service }
        [few] { $count } redări importate din { $service }
       *[other] { $count } de redări importate din { $service }
    }
settings-loved-synced = Piese îndrăgite sincronizate: { $added } adăugate aici, { $pushed } trimise către Last.fm
settings-pick-folder-title = Selectează directorul de muzică
settings-add-folder-failed = Dosarul nu a putut fi adăugat: { $reason }
settings-folder-access-denied = Accesul la dosar nu a fost acordat
android-no-activity = Aplicația nu are nicio activitate
android-edit-no-grant = Aulos nu are voie să modifice fișierele din acest dosar. Adaugă din nou dosarul în Setări › Bibliotecă și permite accesul.
android-edit-no-source = Acest fișier a fost deschis fără permisiunea de a-l modifica, așa că etichetele lui nu au fost salvate. Adaugă în schimb dosarul lui în Setări › Bibliotecă.
settings-folders-need-access-subject = Dosarele de muzică
settings-folders-need-access-suffix = au nevoie de permisiunea ta pentru a fi citite din nou
settings-folders-repick-notice = Alege din nou dosarul de muzică în Setări › Bibliotecă pentru a reda fișierele tale

# Settings page: library
settings-library-scanning = Se scanează…
settings-library-note = Dosarele de muzică sunt scanate în baza de date locală
settings-folders-empty = Niciun dosar de muzică încă. Adaugă unul pentru a-ți construi biblioteca.
settings-folder-remove-tip = Elimină dosarul
settings-folder-rescan = Rescanează
settings-folder-allow = Permite accesul
settings-folder-pick-again = Alege din nou
settings-folder-tracks =
    { $count ->
        [one] 1 piesă
        [few] { $count } piese
       *[other] { $count } de piese
    }
settings-folder-tracks-allow =
    { $count ->
        [one] 1 piesă · permite accesul pentru a o reda
        [few] { $count } piese · permite accesul pentru a le reda
       *[other] { $count } de piese · permite accesul pentru a le reda
    }
settings-folder-tracks-repick =
    { $count ->
        [one] 1 piesă · alege din nou dosarul pentru a o reda
        [few] { $count } piese · alege din nou dosarul pentru a le reda
       *[other] { $count } de piese · alege din nou dosarul pentru a le reda
    }
settings-folder-unavailable = Indisponibil · omis cât timp ești offline, nu eliminat
settings-folder-result-nested = Scanat ca parte din { $parent }
settings-folder-result-empty = Nu s-au găsit fișiere muzicale, deci nu s-a șters nimic
settings-folder-result-mostly-gone = { $gone } din { $known } piese nu au fost găsite. Încă nu s-a șters nimic: scanează din nou pentru confirmare
settings-folder-result-incomplete = O parte din acest dosar nu a putut fi citită; piesele din ea au fost păstrate
settings-folder-result-unreadable = { $count } fișiere nu au putut fi citite
settings-folder-result-changes = Ultima scanare: { $added } noi, { $updated } modificate, { $moved } mutate, { $missing } lipsă
settings-folder-add = Adaugă dosar
settings-folder-path-hint = …sau scrie o cale
settings-folder-add-path = Adaugă
settings-missing-title = Fișiere lipsă
settings-missing-note = Piesele al căror fișier nu se găsește sunt ascunse. Își păstrează favoritele, evaluările și locul în liste, în caz că fișierul revine.
settings-missing-count = Piese lipsă: { $count }
settings-missing-none = Nu lipsește nicio piesă
settings-missing-more = …și încă { $count }
settings-missing-purge = Elimină toate piesele lipsă
settings-missing-purged = Piese lipsă eliminate: { $count }
settings-missing-purge-confirm =
    { $count ->
         [one] 1 piesă lipsă va fi eliminată definitiv, împreună cu favoritul, evaluarea, redările și apariția în liste de redare. Acțiunea nu poate fi anulată.
         [few] { $count } piese lipsă vor fi eliminate definitiv, împreună cu favoritele, evaluările, redările și aparițiile în liste de redare. Acțiunea nu poate fi anulată.
        *[other] { $count } de piese lipsă vor fi eliminate definitiv, împreună cu favoritele, evaluările, redările și aparițiile în liste de redare. Acțiunea nu poate fi anulată.
    }
settings-data-title = Datele tale
settings-data-note = Favoritele, evaluările, redările și listele de redare sunt păstrate în baza de date a bibliotecii.
settings-data-backup = Fă o copie de siguranță a bibliotecii…
settings-data-backup-title = Copie de siguranță a bibliotecii
settings-data-export = Exportă favoritele și listele…
settings-data-export-title = Exportă favoritele și listele de redare
settings-data-import = Importă…
settings-data-import-title = Importă favoritele și listele de redare
settings-data-filter-db = Copie de siguranță a bibliotecii
settings-data-filter-json = Date Aulos
settings-data-filter-any = Date Aulos sau copie de siguranță a bibliotecii
settings-data-backed-up = Biblioteca a fost salvată în { $path }
settings-data-exported = Exportate { $tracks } piese și { $playlists } liste de redare în { $path }
settings-data-imported = Importate: { $favourites } favorite, { $ratings } evaluări, { $plays } redări și { $playlists } liste de redare. Absente din această bibliotecă: { $unmatched }
settings-data-failed = { $reason }
settings-watch-title = Urmărește modificările
settings-watch-desc = Rescanează automat când se schimbă fișierele din dosarele tale de muzică.
settings-artist-tags-heading = Etichete de artist
settings-artist-tags-note = Cum sunt grupate creditele de colaborare
settings-split-title = Separă creditele de colaborare
settings-split-desc = „A feat. B” și „A; B” apar ca artiști separați. Etichetele tale nu sunt niciodată modificate.
settings-delimiters-title = Delimitatori de credite
settings-delimiters-desc = Separatoarele după care sunt împărțite creditele (când separarea este activă), delimitate prin |.
settings-reset = Resetează
settings-compilations-heading = Compilații și liste de redare
settings-show-va-title = Arată „Artiști diverși” în Artiști
settings-show-va-desc = Compilațiile rămân accesibile din Albume în ambele cazuri.
settings-m3u-relative-title = Căi relative în listele de redare M3U exportate
settings-m3u-relative-desc = Scrie căile pieselor relativ la fișierul listei, în loc de căi absolute.

# Settings page: sources
settings-sources-note = Servere MPD și Subsonic / OpenSubsonic
settings-sources-empty = Niciun server încă. Biblioteca ta locală este mereu disponibilă.
settings-add-mpd = Adaugă server MPD
settings-add-subsonic = Adaugă server Subsonic
settings-card-testing = Se testează…
settings-card-active = Sursă activă
settings-card-untested = Netestat
settings-card-testing-btn = Se testează
settings-retry = Reîncearcă
settings-test = Testează
settings-edit = Editează
settings-editor-mpd-title = Server MPD
settings-editor-subsonic-title = Server Subsonic / OpenSubsonic
settings-field-name = Nume
settings-field-host = Gazdă
settings-field-port = Port
settings-field-password-optional = Parolă (opțional)
settings-field-server-url = URL-ul serverului
settings-field-username = Nume de utilizator
settings-field-password-or-key = Parolă sau cheie API
settings-field-mpd-name-hint = MPD din sufragerie
settings-web-tls-note = Browserul validează singur certificatele TLS, deci serverele cu certificat autosemnat funcționează doar după ce browserul tău acceptă certificatul lor. Serverul trebuie să permită și cereri de la acest site (CORS) și să folosească https când această pagină este servită prin https.
settings-web-password-note = Parola este stocată necriptat în localStorage al acestui browser pentru acest site; web-ul nu are un keyring de sistem.
settings-accept-invalid-certs = Acceptă certificate TLS invalide (servere autosemnate)
settings-stream-quality-title = Calitatea redării în flux
settings-field-stream-format = Format
settings-field-stream-bitrate = Rată maximă de biți
settings-stream-original = Original
settings-stream-bitrate-unlimited = Fără limită
settings-stream-bitrate-kbps = { $kbps } kbps
settings-stream-note = Original redă fiecare melodie așa cum este stocată pe server. Cu un format sau o limită a ratei de biți, serverul convertește melodiile pe măsură ce sunt transmise, ceea ce economisește date pe conexiuni lente sau cu trafic limitat. Cu o singură limită a ratei de biți, serverul alege formatul.
settings-testing-connection = Se testează conexiunea…
settings-test-connection = Testează conexiunea
settings-start-scan = Pornește scanarea serverului
settings-scan-unsaved = Salvează și conectează mai întâi serverul.
settings-cancel = Anulează
settings-err-name-host = Dă serverului un nume și o gazdă.
settings-err-port = Portul trebuie să fie un număr între 1 și 65535.
settings-err-name-url = Dă serverului un nume și un URL.
settings-err-url-scheme = URL-ul trebuie să înceapă cu http:// sau https://.
settings-err-username = Introdu numele de utilizator.
settings-server-saved = Server salvat
settings-server-remove-confirm = „{ $name }” și parola salvată vor fi eliminate.
settings-server-remove-cached-confirm = „{ $name }”, parola salvată și datele din cache vor fi eliminate.

# Settings page: playback
settings-off = Oprit
settings-seconds = { $value } s
settings-output-device-title = Dispozitiv de ieșire
settings-output-device-desc = Placa de sunet sau DAC-ul prin care se redă. Se aplică de la piesa următoare.
settings-output-device-default = Implicit al sistemului
settings-gapless-title = Redare fără pauze
settings-gapless-desc = Pregătește piesa următoare pentru ca piesele consecutive să se succeadă fără pauză.
settings-stop-after-title = Oprește după piesa curentă
settings-stop-after-desc = Redarea se oprește la sfârșitul fiecărei piese, în loc să continue cu coada.
settings-crossfade-title = Estompare încrucișată
settings-crossfade-desc = Suprapune sfârșitul unei piese cu începutul următoarei. Piesele unui album rămân fără pauze.
settings-fade-title = Estompare la redare, pauză și oprire
settings-fade-desc = O scurtă variație a volumului în loc de o tăiere bruscă.
settings-replaygain-desc = Modul Album păstrează dinamica dintre piesele unui album.
settings-autoplay-title = Când coada se termină
settings-autoplay-desc = Continuă să redea albume aleatorii sau muzică similară cu ce s-a redat.
settings-party-title = Mod petrecere
settings-party-desc = Coadă aleatorie nesfârșită din genurile de mai jos (întreaga bibliotecă dacă niciunul).
settings-party-no-more-genres = Nu mai există genuri în bibliotecă

# Settings page: equalizer
settings-eq-note = Zece benzi, aplicate redării locale
settings-eq-enabled-desc = Ocolește-l fără a-ți pierde setările.
settings-eq-preset-desc = Forme integrate și cele salvate de tine.
settings-eq-modified = { $name } (modificat)
settings-eq-custom = Personalizat
settings-eq-overwrite-confirm = Înlocuiești presetarea „{ $name }” cu setările actuale?
settings-eq-delete-confirm = Presetarea „{ $name }” va fi ștearsă.
settings-eq-preamp-desc = Redu-l când benzile amplificate încep să distorsioneze.
settings-eq-reset-flat = Resetează la plat
settings-eq-save-preset = Salvează presetarea
settings-eq-delete-preset = Șterge presetarea
settings-eq-name-hint = Salvează setările curente ca…
settings-eq-save-as = Salvează ca
settings-headphones-title = Corecție pentru căști
settings-headphones-desc = Caută în baza de date OPRA sau importă un fișier ParametricEQ.txt de la AutoEq sau squig.link.
settings-headphones-uses = „Corecție” aplică curba exactă înaintea celor zece benzi, pe care le poți regla în continuare. „Presetare EQ” o aproximează cu cele zece benzi, ca să o poți edita.
settings-headphones-use-correction = Corecție
settings-headphones-use-preset = Presetare EQ
settings-headphones-preset-loaded = Încărcat în cele zece benzi ca presetarea „{ $name }”
settings-headphones-opra = Profiluri din OPRA by Roon, un catalog deschis de curbe EQ pentru căști, întreținut de comunitate.
settings-headphones-loading-list = Se încarcă lista…
settings-headphones-load-list = Încarcă lista de profiluri
settings-headphones-search-hint = Caută căști (2+ litere)
settings-headphones-no-match = Niciun profil potrivit
settings-headphones-keep-typing = Continuă să scrii pentru a restrânge lista.
settings-headphones-import-failed = Profilul nu a putut fi importat: { $reason }
settings-headphones-load-failed = Lista nu a putut fi încărcată: { $reason }

# Settings page: scrobbling
settings-scrobbling-note = O redare contează după 50% sau 4 minute
settings-scrobble-streams-title = Scrobble pentru radio și podcasturi
settings-scrobble-streams-desc = Fluxurile sunt dezactivate implicit.
settings-scrobble-subsonic-server-title = Raportează redările către serverul Subsonic
settings-scrobble-subsonic-server-desc = Actualizează numărul de redări și „redate recent” pe server.
settings-scrobble-subsonic-direct-title = Scrobble pentru piesele Subsonic și către serviciile de mai sus
settings-scrobble-subsonic-direct-desc = Dezactivează dacă serverul le transmite deja, altfel se numără de două ori.
settings-love-title = Marchează piese ca îndrăgite pe Last.fm / Libre.fm
settings-love-desc = Adăugarea unei piese la favorite o marchează ca îndrăgită și acolo.
settings-sync-loved-title = Sincronizează piesele îndrăgite
settings-sync-loved-desc = Piesele îndrăgite devin favorite aici, iar favoritele devin îndrăgite acolo.
settings-sync-now = Sincronizează acum
settings-import-on-connect-title = Importă istoricul după conectare
settings-import-on-connect-desc = Citește istoricul de ascultare al serviciului odată ce un serviciu este conectat.
settings-svc-connected = Conectat ca { $user }
settings-svc-connected-paused = Conectat ca { $user } · în pauză
settings-svc-connected-queued =
    { $count ->
        [one] Conectat ca { $user } · 1 în așteptare pentru trimitere
        [few] Conectat ca { $user } · { $count } în așteptare pentru trimitere
       *[other] Conectat ca { $user } · { $count } în așteptare pentru trimitere
    }
settings-svc-not-connected = Neconectat
settings-import-history = Importă istoricul
settings-complete-connection = Finalizează conectarea
settings-checking = Se verifică…
settings-lb-token-hint = Lipește tokenul tău de utilizator ListenBrainz
settings-lb-server-hint = Server ListenBrainz (gol: listenbrainz.org)
settings-lb-token-help = Găsește tokenul pe listenbrainz.org la Settings → User token.
settings-lastfm-keys-note = Last.fm are nevoie de propria ta cheie API și de secretul partajat (last.fm/api/account/create).
settings-api-key = Cheie API
settings-shared-secret = Secret partajat
settings-save-keys = Salvează cheile
settings-import-progress-title = Se importă istoricul de ascultare din { $service }
settings-import-read = { $fetched } citite
settings-import-summary = { $matched } potrivite în biblioteca ta · { $imported } adăugate în istoric. Redările potrivite alimentează raftul „redescoperă” din Acasă.

# Settings page: online data
settings-online-note = Dezactivat implicit. Nimic nu părăsește calculatorul tău până nu îl activezi.
settings-bio-title = Biografii ale artiștilor
settings-bio-desc = Text Wikipedia pentru bibliotecile Local și MPD. Serverele Subsonic îl folosesc pe al lor.
settings-photos-title = Fotografii ale artiștilor
settings-photos-desc = Imagini Deezer pentru bibliotecile Local și MPD. Serverele Subsonic le folosesc pe ale lor.
settings-radio-icons-title = Pictograme ale stațiilor radio
settings-radio-icons-desc = Descărcate de pe serverul fiecărei stații.
settings-because-title = „Pentru că ai ascultat…” în Acasă
settings-because-desc = Rafturi cu artiști similari de la serviciul de scrobbling conectat.

# Settings page: tag editor keys
settings-acoustid-app-title = Cheia aplicației AcoustID
settings-acoustid-app-desc = Necesară pentru căutările după amprentă. Nu este secretă.
settings-acoustid-app-hint = Cheia aplicației
settings-acoustid-user-title = Cheia de utilizator AcoustID
settings-acoustid-user-desc-stored = Cheia ta este stocată în keyring-ul sistemului. Introdu una nouă pentru a o înlocui.
settings-acoustid-user-desc-optional = Opțională. Îți permite să trimiți amprente. Stocată în keyring-ul sistemului, niciodată în fișierul de setări.
settings-acoustid-user-desc-checking = Se verifică keyring-ul sistemului…
settings-acoustid-user-hint = Cheia de utilizator
settings-discogs-title = Token Discogs
settings-discogs-desc-stored = Tokenul tău personal este salvat în breloul de chei al sistemului. Introdu unul nou ca să-l înlocuiești.
settings-discogs-desc-missing = Necesar pentru căutarea pe Discogs; creează-l în setările de dezvoltator Discogs. Se păstrează în breloul de chei al sistemului, niciodată în fișierul de setări.
settings-discogs-hint = Token personal
settings-secret-remove-confirm = „{ $name }” va fi eliminat din keyring-ul sistemului.
settings-caa-title = Preferă coperțile din Cover Art Archive
settings-caa-desc = La aplicarea unei ediții MusicBrainz în editorul de etichete.

# Settings page: appearance
settings-theme-title = Temă
settings-theme-desc = Sistem urmează setarea întunecată sau luminoasă a desktopului tău.
settings-theme-system = Sistem
settings-theme-dark = Întunecată
settings-theme-light = Luminoasă
settings-tint-title = Colorează interfața cu culoarea coperții
settings-tint-desc = Accentul urmează culoarea dominantă a albumului redat.
settings-follow-system-colors-title = Urmează culorile sistemului
settings-follow-system-colors-desc = Desenează cu paleta și culoarea de accent ale desktopului, în locul celor proprii Aulos. Luminosul și întunecatul urmează întotdeauna sistemul.
settings-reduce-motion-title = Reduce mișcarea
settings-reduce-motion-desc = Dezactivează estompările, glisările și alte animații ale interfeței.
settings-home-rows-wheel-title = Derulează rândurile din pagina principală cu rotița mouse-ului
settings-home-rows-wheel-desc = Dezactivat: rotița derulează pagina, iar rândurile se mișcă cu săgețile lor, un trackpad sau o rotiță orizontală.
settings-ui-scale-title = Dimensiunea interfeței
settings-ui-scale-desc = Scalează întreaga fereastră. Ctrl + = / Ctrl + − / Ctrl + 0 o modifică oriunde.

# Settings page: startup
settings-startup-last-visited = Ultima pagină vizitată
settings-display-name-title = Nume afișat
settings-display-name-desc = Te salută în pagina Acasă („Bună seara, Ion”). Lasă gol pentru a nu afișa niciun nume.
settings-display-name-hint = Numele tău
settings-startup-page-title = Pagina de pornire
settings-startup-page-desc = Deschisă la lansarea Aulos.
settings-startup-last-source = Ultima sursă folosită
settings-startup-source-title = Sursa de pornire
settings-startup-source-desc = Biblioteca cu care se deschide Aulos.
settings-autoplay-launch-title = Începe redarea la lansare
settings-autoplay-launch-desc = Redă biblioteca ta imediat ce s-a încărcat.
settings-remember-queue-title = Reține coada la ieșire
settings-remember-queue-desc = Restaurează coada și poziția la următoarea pornire, în pauză. Nu se folosește cu MPD.

# Settings page: desktop
settings-desktop-note = Integrare cu desktopul
settings-background-title = Continuă redarea când fereastra este închisă
settings-background-desc = Fereastra se minimizează în loc să se închidă cât timp se redă muzică; MPRIS și tastele multimedia continuă să funcționeze.
settings-notify-title = Notifică la schimbarea piesei
settings-notify-desc = O notificare de desktop cu coperta cât timp fereastra nu este activă.
settings-inhibit-title = Împiedică suspendarea în timpul redării
settings-inhibit-desc = Menține o blocare de inhibare a desktopului în timpul redării.
settings-close-tray-title = Închide în zona de notificare
settings-close-tray-desc = Închiderea ferestrei ascunde Aulos în zona de notificare în loc să îl închidă; ieși din meniul zonei de notificare. Necesită un desktop cu suport pentru zona de notificare.
settings-minimize-tray-title = Minimizează în zona de notificare
settings-minimize-tray-desc = Minimizarea ferestrei o ascunde în zona de notificare; fă clic pe pictograma din zona de notificare pentru a o readuce. Wayland nu anunță aplicațiile când o fereastră este minimizată, deci acolo funcționează doar împreună cu închiderea în zona de notificare.

# Settings page: experimental
settings-experimental-note = Funcții încă în curs de testare
settings-converter-title = Convertor de fișiere
settings-converter-desc = Afișează pagina Convertor: transcodează și extrage fișiere locale.

# Settings page: about
settings-version = Versiunea { $version }
settings-about-blurb = Un player de muzică pentru propria ta bibliotecă. Licențiat sub GPL-3.0-only.
settings-project-page = Pagina proiectului
settings-author = Autor: Gianluca Boiano
settings-author-page = Autorul pe GitHub

# Settings page: extra search terms (separate terms with |)
settings-kw-library = Urmărește modificările | rescanare automată | monitor de fișiere
settings-kw-sources = Surse | MPD | Subsonic | OpenSubsonic | Navidrome | server | furnizor | conexiune
settings-kw-playback = Fără pauze | Oprește după piesa curentă | oprește după fiecare piesă
settings-kw-equalizer = Egalizator | preamplificare | presetare | AutoEQ | OPRA | benzi | căști
settings-kw-scrobbling = Scrobbling | Last.fm | ListenBrainz | Libre.fm | scrobble | istoric de ascultare | import | îndrăgit
settings-kw-online = Biografii ale artiștilor | Fotografii ale artiștilor | Pictograme ale stațiilor radio | Date online | rețea | sugestii | Pentru că ai ascultat
settings-kw-tagger = AcoustID | Cover Art Archive
settings-kw-appearance = Temă | Întunecată | Luminoasă | Sistem | Culoare | culoarea coperții | Reduce mișcarea | animații
settings-kw-startup = Începe redarea la lansare | redare automată | autoplay | Nume afișat | salut | nume de utilizator | Reține coada la ieșire
settings-kw-desktop = Desktop | zonă de notificare | tray | închiderea ferestrei
settings-kw-about = versiune | licență | GPL

# --- shell.ftl ---
# app: toasts and notices
app-toast-undo = Anulează
app-toast-allow = Permite
toast-dismiss = Închide
crash-stopped = Aulos s-a oprit din cauza unei erori:
crash-report-saved = Detaliile au fost salvate în:
crash-attach = Atașează acel fișier la raportul tău de eroare.
app-toast-queued =
    { $count ->
        [one] O piesă adăugată în coadă
        [few] { $count } piese adăugate în coadă
       *[other] { $count } de piese adăugate în coadă
    }
app-toast-added-to-playlist =
    { $count ->
        [one] O piesă adăugată în { $playlist }
        [few] { $count } piese adăugate în { $playlist }
        *[other] { $count } de piese adăugate în { $playlist }
    }
app-toast-open-files-failed = Fișierele nu au putut fi deschise
app-toast-playback-failed = Redare eșuată: { $reason }
app-toast-action-failed = Acțiune eșuată: { $reason }
app-toast-scan-started = { $server } își scanează dosarele de muzică
app-toast-playlists-imported =
    { $count ->
        [one] Un fișier de listă de redare importat
        [few] { $count } fișiere de liste de redare importate
       *[other] { $count } de fișiere de liste de redare importate
    }
app-toast-playlist-import-failed = Importul listei de redare a eșuat: { $reason }
app-toast-converted =
    { $count ->
        [one] Un fișier convertit
        [few] { $count } fișiere convertite
       *[other] { $count } de fișiere convertite
    }
app-toast-converted-failed =
    { $count ->
        [one] Un fișier convertit, { $failed } eșuate
        [few] { $count } fișiere convertite, { $failed } eșuate
       *[other] { $count } de fișiere convertite, { $failed } eșuate
    }
app-toast-subscribed = Abonat la { $name }
app-toast-subscribe-failed = Abonarea nu a reușit: { $reason }
app-toast-unsubscribe-failed = Dezabonarea nu a reușit: { $reason }
app-toast-download-failed = Descărcare eșuată: { $reason }
app-toast-station-saved = { $name } salvată
app-toast-station-already-saved = { $name } este deja salvată
app-toast-station-save-failed = Stația nu a putut fi salvată: { $reason }
app-toast-station-play-failed = Stația nu a putut fi redată: { $reason }
app-toast-visualizer-needs-gpu = Vizualizatorul necesită randarea pe GPU
app-web-start-failed = Aulos nu a putut porni: acest browser necesită WebGL2 sau WebGPU.
open-browser-failed = Browserul nu a putut fi deschis: { $reason }
open-browser-tab-blocked = Browserul nu a putut fi deschis: fila nouă a fost blocată
open-path-failed = Nu s-a putut deschide { $path }: { $reason }
open-path-unsupported = Fișierele și dosarele locale nu pot fi deschise din browser

# now bar
nowbar-nothing-playing = Nimic nu se redă
nowbar-pick-something = Alege un album sau o melodie
nowbar-favorite-remove = Elimină din favorite
nowbar-favorite-add = Adaugă la favorite
nowbar-shuffle = Amestecare
nowbar-previous = Anterioara
nowbar-pause = Pauză
nowbar-play = Redă
nowbar-stop = Oprește
nowbar-next = Următoarea
nowbar-repeat = Repetare
nowbar-repeat-all = Repetă tot
nowbar-repeat-one = Repetă una
nowbar-live = ÎN DIRECT
nowbar-volume = Volum
nowbar-mute = Dezactivează sunetul
nowbar-unmute = Activează sunetul
nowbar-expand = Extinde
picture-enlarge = Mărește imaginea
nowbar-visualizer = Vizualizator
nowbar-properties = Proprietăți
nowbar-lyrics = Versuri
nowbar-queue = Coadă

# sidebar
tabbar-more = Mai multe
sidebar-home = Acasă
sidebar-albums = Albume
sidebar-artists = Artiști
sidebar-songs = Melodii
sidebar-genres = Genuri
sidebar-folders = Dosare
sidebar-playlists = Liste de redare
sidebar-podcasts = Podcasturi
sidebar-radio = Radio
sidebar-settings = Setări
sidebar-tag-editor = Editor de etichete
sidebar-converter = Convertor
sidebar-lab-badge = LAB
sidebar-section-library = BIBLIOTECĂ
sidebar-section-listen = ASCULTĂ
sidebar-section-playlists = LISTE DE REDARE
sidebar-collapse = Restrânge bara laterală
sidebar-expand = Extinde bara laterală
sidebar-new-playlist = Listă de redare nouă

# visualizer
viz-start-failed = Vizualizatorul nu a putut porni: { $reason }
viz-starting = Se pornește vizualizatorul…
viz-presets-folder = dosarul de presetări
viz-no-presets = Nicio presetare MilkDrop găsită. Pune fișiere .milk / .milk2 în { $dir }
viz-close = Închide (Esc)
viz-preset-locked-tip = Presetare blocată (L)
viz-lock-preset-tip = Blochează presetarea (L)
viz-preset-locked = Presetare blocată
viz-beat = Ritm
viz-previous-preset = Presetarea anterioară (←)
viz-random-preset = Presetare aleatorie
viz-next-preset = Presetarea următoare (→)
viz-preset-browser = Navigator de presetări (P)
viz-leave-fullscreen = Ieși din ecranul complet (F)
viz-fullscreen = Ecran complet (F)
viz-search-presets =
    { $count ->
        [one] Caută în 1 presetare
        [few] Caută în { $count } presetări
       *[other] Caută în { $count } de presetări
    }
viz-no-match = Nicio presetare potrivită

# overlays
library-database = Baza de date a bibliotecii
library-database-recovered = Baza de date a bibliotecii era deteriorată ({ $reason }). A fost păstrată ca { $file } și a fost creată una nouă, goală. Adaugă din nou dosarele, apoi recuperează favoritele, evaluările și listele din ultima copie din { $backups }: Setări › Bibliotecă › Datele tale › Importă.
overlays-connect-title = Nu se poate contacta { $provider }
overlays-connect-attempts =
    { $count ->
        [one] 1 încercare eșuată
        [few] { $count } încercări eșuate
       *[other] { $count } de încercări eșuate
    }
overlays-retry = Reîncearcă
overlays-edit-server = Editează serverul
overlays-local-only = Arată doar local
overlays-auth-title = Autentifică-te la { $name }
overlays-auth-rejected = Serverul a respins aceste date de autentificare.
overlays-username = Nume de utilizator
overlays-password = Parolă
overlays-sign-in = Autentifică-te
overlays-cancel = Anulează
overlays-switch-title = Trecerea la { $name } oprește redarea
overlays-switch-body = Coada curentă este golită, iar muzica redată acum se oprește.
overlays-switch = Treci

# queue
queue-empty-meta = Goală
queue-title = Coadă
queue-save-as-playlist = Salvează ca listă de redare
queue-empty-title = Coada este goală
queue-empty-hint = Redă un album sau adaugă piese pentru a le vedea aici.
queue-group-now-playing = SE REDĂ ACUM
queue-nothing-next-title = Nimic următor
queue-nothing-next-hint = Adaugă piese cu Redă următoarea sau Adaugă în coadă.
queue-group-playing-next = URMEAZĂ
queue-group-added = ADĂUGATE ÎN COADĂ
queue-group-from-album = DIN { $album } · { $count } RĂMASE
queue-group-up-next = URMEAZĂ
queue-group-repeating = SE REPETĂ
queue-save-title = Salvează coada ca listă de redare
queue-save-name = Nume
queue-save-hint = Numele listei de redare
queue-save-submit = Salvează

# toolbar
toolbar-back = Înapoi
toolbar-forward = Înainte
toolbar-search-short = Caută
toolbar-search-long = Caută albume, artiști, melodii
toolbar-search-source = Caută în { $source }

# source switcher
source-kind-local = Bibliotecă locală
source-kind-subsonic = Server Subsonic
source-kind-soulseek = Soulseek (orfd)
source-kind-mpd = Server MPD
source-status-connecting = Se conectează…
source-status-offline = Offline

# mini player
mini-nothing-playing = Nimic nu se redă
mini-unpin = Detașează
mini-keep-on-top = Păstrează deasupra
mini-expand = Extinde

# widgets
widgets-column-title = TITLU
widgets-column-artist = ARTIST
widgets-column-album = ALBUM
widgets-column-quality = CALITATE
quality-lossy = LOSSY
quality-cd = CD
quality-hires = HI-RES
quality-dsd = DSD
widgets-column-rating = EVALUARE

# --- tagger-.ftl ---
# Tag editor view (crates/aulos/src/views/tagger.rs)

## notices
tagger-ui-add-files-failed = Fișierele nu au putut fi adăugate: { $error }
tagger-ui-add-image-failed = Imaginea nu a putut fi adăugată: { $error }
tagger-image-unreadable = Nu s-a putut citi { $path }: { $error }
tagger-image-too-large = { $path } este prea mare pentru a fi folosit ca imagine (peste { $mib } MiB).
tagger-image-unsupported = Fișierul nu este o imagine acceptată.
tagger-ui-job-failed = O sarcină din fundal s-a oprit neașteptat. Încearcă din nou.
tagger-ui-scan-unrecognised = AcoustID nu a recunoscut destule dintre aceste fișiere pentru a alege o ediție.
tagger-ui-submitted =
    { $count ->
        [one] 1 amprentă trimisă.
        [few] { $count } amprente trimise.
       *[other] { $count } de amprente trimise.
    }
tagger-ui-submit-partial = { $ok } trimise, { $failed } eșuate.
tagger-ui-open-mb-failed = MusicBrainz nu a putut fi deschis: { $error }
tagger-ui-open-page-failed = Pagina nu a putut fi deschisă: { $error }
tagger-ui-no-files-lookup = Nu există fișiere de căutat.
tagger-ui-no-files-release = Nu există fișiere de adăugat ca ediție.
tagger-ui-key-missing-notice = Setează o cheie de aplicație AcoustID în Setări pentru a identifica fișierele după sunet.
tagger-ui-no-files-scan = Nu există fișiere de scanat.
tagger-ui-no-recording-ids = Niciunul dintre aceste fișiere nu are un ID de înregistrare MusicBrainz de trimis.
tagger-ui-no-changes = Nu există modificări de salvat.
tagger-ui-saved =
    { $count ->
        [one] 1 fișier salvat.
        [few] { $count } fișiere salvate.
       *[other] { $count } de fișiere salvate.
    }
tagger-ui-save-partial = { $saved } salvate, { $failed } eșuate.
tagger-ui-save-conflicts = { $saved } salvate. { $conflicts } s-au modificat pe disc de la deschidere și au fost lăsate neatinse.
tagger-ui-save-stopped = Salvare oprită: { $saved } salvate, { $remaining } nescrise.
tagger-ui-save-altered = Salvat, dar unele câmpuri au fost stocate diferit față de cum au fost introduse: { $fields }.

## file dialogs
tagger-ui-filter-audio = Fișiere audio
tagger-ui-pick-files = Adaugă fișiere în editorul de etichete
tagger-ui-pick-folder = Adaugă un dosar în editorul de etichete
tagger-ui-filter-images = Imagini
tagger-ui-pick-image = Alege o imagine

## header
tagger-ui-scan-button = Scanare AcoustID
tagger-ui-scan-disabled-hover = Setează o cheie de aplicație AcoustID în Setări pentru a scana.
tagger-ui-scan-progress = Se amprentează { $done } / { $total }
tagger-ui-scan-loading-release = Se încarcă ediția potrivită…
tagger-ui-save-files =
    { $count ->
        [one] Salvează 1 fișier
        [few] Salvează { $count } fișiere
       *[other] Salvează { $count } de fișiere
    }
tagger-ui-submit-key-hover = Salvează cheia ta API AcoustID în Setări pentru a trimite amprente.

## banners
tagger-ui-discard-banner =
    { $count ->
        [one] Renunți la modificările nesalvate? 1 fișier își va pierde modificările.
        [few] Renunți la modificările nesalvate? { $count } fișiere își vor pierde modificările.
       *[other] Renunți la modificările nesalvate? { $count } de fișiere își vor pierde modificările.
    }
tagger-ui-reload = Reîncarcă de pe disc
tagger-ui-overwrite = Suprascrie
tagger-ui-conflict-banner = Fișierele modificate pe disc de la deschidere nu au fost salvate ({ $count }). Suprascrie-le sau reîncarcă-le de pe disc.
tagger-ui-undo-save = Anulează salvarea
tagger-ui-undo-save-hover = Scrie înapoi în fișiere etichetele pe care le aveau înainte de ultima salvare
tagger-ui-album-artist-mismatch =
    { $count ->
        [one] 1 fișier are un alt artist de album decât restul selecției.
        [few] { $count } fișiere au un alt artist de album decât restul selecției.
       *[other] { $count } de fișiere au un alt artist de album decât restul selecției.
    }
tagger-ui-show-files = Arată fișierele
tagger-ui-key-missing-banner = AcoustID necesită o cheie de aplicație. Scanarea și trimiterea amprentelor necesită o cheie de aplicație AcoustID gratuită. Adaug-o în Setări.
tagger-ui-user-key-missing-banner = Trimiterea necesită cheia ta API AcoustID. Adaugă cheia ta personală API AcoustID în Setări pentru a trimite amprente.
tagger-ui-scan-identified =
    { $count ->
        [one] AcoustID a identificat 1 fișier. Se încarcă ediția potrivită…
        [few] AcoustID a identificat { $count } fișiere. Se încarcă ediția potrivită…
       *[other] AcoustID a identificat { $count } de fișiere. Se încarcă ediția potrivită…
    }

## files panel
tagger-ui-filter-placeholder = Filtrează fișierele
tagger-ui-remove-selected-tooltip = Elimină fișierele selectate din editor
tagger-ui-clear-all-tooltip = Elimină toate fișierele din editor
tagger-ui-add-files-button = Adaugă fișiere
tagger-ui-add-folder-button = Adaugă dosar
tagger-ui-no-filter-match = Niciun fișier nu se potrivește cu filtrul.
tagger-ui-unknown-album = Album necunoscut
tagger-ui-no-match = nicio potrivire
tagger-ui-read-only-reason = Doar citire: { $reason }

## metadata
tagger-ui-meta-nothing-title = Nimic de editat
tagger-ui-meta-nothing-hint = Adaugă fișiere pentru a le vedea și edita etichetele.
tagger-ui-col-field = CÂMP
tagger-ui-col-disk = PE DISC
tagger-ui-col-new = VALOARE NOUĂ
tagger-ui-edited = editat
tagger-ui-readonly-label = doar citire
tagger-ui-no-files-selected = Niciun fișier selectat
tagger-ui-add-field-toggle = Adaugă câmp

## cover art
tagger-ui-cover-caps = COPERTĂ
tagger-ui-cover-select = Selectează unul sau mai multe fișiere pentru a le vedea imaginile.
tagger-ui-cover-add-picture = Adaugă imagine
tagger-ui-cover-fetch = Preia coperta
tagger-ui-cover-fetch-hint = Caută mai întâi o ediție pentru a-i prelua coperta frontală din Cover Art Archive.

## lookup
tagger-ui-lookup-caps-musicbrainz = EDIȚII MUSICBRAINZ
tagger-ui-lookup-caps-discogs = EDIȚII DISCOGS
tagger-ui-lookup-caps-acoustid = REZULTAT ACOUSTID
tagger-ui-lookup-cover-off = Coperta frontală nu este preluată automat (vezi Setări). Folosește „Preia coperta” mai jos.

## acoustid card
tagger-ui-identified = { $identified } din { $total } fișiere identificate.
tagger-ui-and-more = și încă { $count }
tagger-ui-recording-link = Înregistrare

# Text field bar (Android)
edit-paste = Lipește
edit-select-all = Selectează tot
edit-copy = Copiază
edit-cut = Taie

# Browser folder access (web_fs)
web-folder-not-granted = Accesul la dosarul „{ $root }” nu a fost acordat — permite-l în Setări › Bibliotecă
web-folder-not-available = Fișierele din „{ $root }” nu sunt disponibile — alege din nou dosarul în Setări › Bibliotecă
web-folder-empty = Dosarul nu conține fișiere
web-file-not-in-root = { $path } nu este un fișier al unui dosar de muzică
web-file-not-in-folder = „{ $file }” nu mai este în „{ $root }”
web-file-not-read = „{ $file }” nu a putut fi citit: { $error }
web-file-read-failed = Fișierul nu a putut fi citit: { $error }

# System tray icon menu
tray-show = Arată Aulos
tray-hide = Ascunde Aulos
tray-play-pause = Redă / Pauză
tray-next = Următoarea
tray-previous = Anterioara
tray-stop-after = Oprește după melodia curentă
tray-quit = Ieși
tagger-submission-incomplete = Trimitere incompletă: unele cereri AcoustID au eșuat
tagger-submission-batch-size-zero = Trimitere eșuată: AcoustID a respins cererea ca fiind prea mare
tagger-submission-too-many-retries = Trimitere eșuată: renunțare după prea multe încercări

# Phone layout
sidebar-library = Bibliotecă
toolbar-sort = Sortează
toolbar-view-grid = Vizualizare grilă
toolbar-view-list = Vizualizare listă
sort-duration = Durată
search-empty-title = Caută în muzica ta
search-empty-body = Găsește albume, artiști și melodii în biblioteca ta.
search-no-results-title = Niciun rezultat
search-no-results-body = Nimic nu se potrivește cu „{ $query }”.
notification-permission-context = Permite notificările pentru a controla redarea de pe ecranul de blocare și din panoul de notificări.

settings-sec-packs = Presetări vizualizator
settings-packs-note = Descarcă pachete de presetări MilkDrop pentru vizualizator.
settings-packs-folder-note = Pachetele se instalează în { $dir } și sunt găsite împreună cu presetările tale.
settings-kw-packs = presetări | pachete | milkdrop | vizualizator | descărcare | projectm | lactea
packs-license = Licență: { $license }
packs-install = Instalează
packs-update = Actualizează
packs-remove = Elimină
packs-installed = Instalat
packs-downloading = Se descarcă…
packs-downloading-percent = Se descarcă… { $percent }%
packs-unpacking = Se dezarhivează…
packs-removing = Se elimină…
packs-unavailable = Această platformă nu are un dosar pentru pachetele de presetări.
packs-default-name = Pachet de presetări implicit
packs-toast-installed = { $name } instalat
packs-toast-removed = { $name } eliminat
packs-toast-failed = Pachetul de presetări { $name } a eșuat: { $reason }
viz-downloading-presets = Se descarcă pachetul de presetări…
viz-downloading-presets-percent = Se descarcă pachetul de presetări… { $percent }%
viz-get-presets = Obține mai multe presetări…
viz-import-presets = Importă presetări…
viz-forget-presets = Uită presetările importate
viz-toast-imported = Presetări importate: { $presets } · imagini: { $textures }
viz-toast-import-skipped = { $count } fișiere omise: nu sunt presetări sau imagini, ori sunt prea mari
viz-toast-import-not-saved = Fișierele importate nu vor fi păstrate pentru următoarea vizită: { $reason }
viz-toast-import-failed = Importul presetărilor a eșuat: { $reason }
viz-toast-forgotten = Presetările importate au fost uitate
viz-toast-forget-not-saved = Presetările importate au fost eliminate pentru această sesiune, dar copia salvată nu a putut fi ștearsă: { $reason }
