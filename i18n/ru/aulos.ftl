about = О программе
file = Файл
albums = Альбомы
artists = Исполнители
songs = Песни
equalizer = Эквалайзер
lyrics = Текст песни
queue = Очередь
add-music-folder = Добавить папку с музыкой
unknown-album = Неизвестный альбом
play = Воспроизвести
pause = Пауза
next = Следующий
previous = Предыдущий
shuffle = Перемешать
repeat = Повтор
volume = Громкость
seek = Перемотка
search = Поиск
settings = Настройки
save = Сохранить
remove = Удалить
connected = Подключено
connection-failed = Не удалось подключиться
playlists = Плейлисты
genres = Жанры
delete-playlist = Удалить
rename-playlist = Переименовать
play-all = Воспроизвести все
crossfade = Плавный переход
crossfade-duration = Длительность перехода
replay-gain = Replay Gain
replay-gain-off = Выкл.
replay-gain-track = Трек
replay-gain-album = Альбом
replay-gain-auto = Авто

# SettingsView
settings-library = Медиатека
settings-playback = Воспроизведение
settings-about = О программе
settings-startup = Запуск
startup-page = Открывать раздел
startup-page-description = Раздел, который показывается при запуске Aulos
startup-provider = Источник при запуске
startup-provider-description = Источник музыки, выбранный при запуске Aulos

# RowFoundation
favorite-add = Добавить в избранное
favorite-remove = Удалить из избранного
track-rate = Оценить на { $stars } из 5
track-more = Другие действия
selection-count = Выбрано: { $count }
selection-clear = Снять выделение
menu-select = Выбрать
rating-current = Оценка: { $stars } из 5
rate-track = Оценить

equalizer-section-preset = Пресет
equalizer-section-preamp = Предусилитель
equalizer-preamp-value = { $db } дБ

play-album = Воспроизвести альбом
back-to-albums = Назад к альбомам

artist-album-count-one = { $count } альбом
artist-album-count-other =
    { $count ->
        [one] { $count } альбом
        [few] { $count } альбома
        [many] { $count } альбомов
       *[other] { $count } альбома
    }
artist-track-count-one = { $count } трек
artist-track-count-other =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
genre-track-count-one = { $count } трек
genre-track-count-other =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
genre-label = Жанр
playlist-track-count-one = { $count } трек
playlist-track-count-other =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }

# SongsTable
songs-column-number = №
songs-track-count-one = { $count } трек
songs-track-count-other =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }

# PodcastsView
podcasts = Подкасты
subscribe = Подписаться
subscriptions = Подписки

# ConvertView
convert = Конвертер

viz-beat-sensitivity = Чувствительность к биту

# --- folders ---
folders = Папки
folders-root = Медиатека
folder-empty = Пустая папка
folder-empty-hint = В этой папке нет треков и вложенных папок.
play-folder = Воспроизвести папку
folder-track-count-one = { $count } трек
folder-track-count-other =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
folder-subfolder-count-one = { $count } папка
folder-subfolder-count-other =
    { $count ->
        [one] { $count } папка
        [few] { $count } папки
        [many] { $count } папок
       *[other] { $count } папки
    }

# --- artist tags ---
split-artist-tags = Разделять теги с несколькими исполнителями
split-artist-tags-description = Разделять теги вида «Artist A feat. B» на отдельных исполнителей, чтобы у каждого была своя запись, а совместные работы находились у любого из участников.
artist-tag-delimiters = Разделители
artist-tag-delimiters-description = Разделители для тегов исполнителей; сначала проверяются самые длинные. Редактируйте как список, разделённый « | ».

new-smart-playlist = Новый умный плейлист
add-rule = Добавить правило
remove-rule-tooltip = Удалить правило
smart-playlist-value-placeholder = Значение…
smart-playlist-limit = Ограничить до
smart-playlist-field-title = Название
smart-playlist-field-artist = Исполнитель
smart-playlist-field-album-artist = Исполнитель альбома
smart-playlist-field-album = Альбом
smart-playlist-field-genre = Жанр
smart-playlist-field-year = Год
smart-playlist-field-rating = Рейтинг
smart-playlist-field-favorite = Избранное
smart-playlist-field-duration = Длительность (секунды)
smart-playlist-field-bitrate = Битрейт
smart-playlist-field-sample-rate = Частота дискретизации
smart-playlist-field-play-count = Число прослушиваний
smart-playlist-field-days-since-played = Дней с последнего прослушивания
smart-playlist-field-quality = Качество
smart-playlist-quality-hires = Hi-Res
smart-playlist-quality-cd = CD
smart-playlist-quality-lossy = С потерями
smart-playlist-op-is = равно
smart-playlist-op-is-not = не равно
smart-playlist-op-contains = содержит
smart-playlist-op-not-contains = не содержит
smart-playlist-op-starts-with = начинается с
smart-playlist-op-ends-with = заканчивается на
smart-playlist-op-greater-than = больше
smart-playlist-op-less-than = меньше
smart-playlist-op-between = между
smart-playlist-order-title = Название
smart-playlist-order-artist = Исполнитель
smart-playlist-order-album = Альбом
smart-playlist-order-year = Год
smart-playlist-order-rating = Рейтинг
smart-playlist-order-duration = Длительность
smart-playlist-order-random = Случайно
smart-playlist-order-recently-added = Недавно добавленные
smart-playlist-order-play-count = Число прослушиваний
smart-playlist-order-last-played = Недавно прослушанные

## Converter
convert-add-files = Добавить файлы
convert-add-folder = Добавить папку
convert-output-section = Вывод
convert-dir-change = Изменить…
convert-format = Формат
convert-sample-rate = Частота дискретизации
convert-rate-source = Как в источнике
convert-rate-hz = { $hz } Гц
convert-cancel-all = Отменить все
convert-clear-finished = Очистить завершённые
convert-kind-convert = Конвертация
convert-kind-cuesplit = Разделение CUE
convert-format-flac = FLAC
convert-format-wav16 = WAV (16 бит)
convert-format-wav24 = WAV (24 бита)
convert-format-wav32float = WAV (32 бита, float)
convert-state-queued = В очереди
convert-state-running = Конвертация…
convert-state-done = Готово
convert-state-failed-chip = Ошибка
convert-state-cancelled = Отменено
convert-cancel-tooltip = Отмена
convert-retry-tooltip = Повторить

## Player UI
stop = Стоп
now-playing-live = ЭФИР
queue-now-playing-label = Сейчас играет
queue-up-next-one = Далее · { $count } трек · { $duration }
queue-up-next-other =
    Далее · { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    } · { $duration }
queue-clear = Очистить
queue-cleared-toast = Очередь очищена
queue-removed-toast = Удалено из очереди
queue-play-next = Играть следующим
queue-add = Добавить в очередь

## Context menus (track rows, album cards)
properties = Свойства
menu-go-to-album = Перейти к альбому
menu-go-to-artist = Перейти к исполнителю
menu-stop-after = Остановить после текущей песни
menu-add-to-playlist = Добавить в плейлист
menu-edit-tags = Изменить теги…
menu-edit-album-tags = Изменить теги альбома…
menu-lookup-musicbrainz = Найти в MusicBrainz
menu-scan-acoustid = Сканировать через AcoustID
menu-convert = Конвертировать…

## Radio
radio = Радио
radio-add-station = Добавить станцию
radio-tab-discover = Обзор
radio-add-url-required = Введите URL потока
radio-add-url-invalid = URL должен начинаться с http:// или https://
radio-add-by-url = Добавить по URL
radio-no-filter-matches = Подходящих станций нет
radio-no-filter-matches-hint = Попробуйте другой запрос или сбросьте фильтр
radio-preset-popular = Популярные
radio-preset-top-voted = С лучшими оценками
radio-retry = Повторить
radio-no-results = Станции не найдены
radio-no-results-hint = Попробуйте другой запрос, тег или страну
radio-sort-most-played = По прослушиваниям
radio-sort-most-voted = По голосам
radio-sort-name = По названию
radio-sort-bitrate = По битрейту

## Converter
settings-experimental = Экспериментальные
experimental-converter = Аудиоконвертер
experimental-converter-description = Конвертация, перекодирование и извлечение звука из локальных аудио- и видеофайлов и CUE-листов. Экспериментальная функция: включите, чтобы добавить страницу «Конвертер» в навигацию.
convert-format-aiff16 = AIFF (16 бит)
convert-format-aiff24 = AIFF (24 бита)
convert-format-mp3 = MP3
convert-format-aac = AAC (M4A)
convert-format-opus = Opus
convert-format-vorbis = Ogg Vorbis
convert-format-alac = ALAC (M4A)
convert-format-needs-ffmpeg = { $format } (нужен ffmpeg)
convert-flac-bitdepth = Разрядность
convert-flac-bitdepth-auto = Авто
convert-flac-bitdepth-16 = 16 бит
convert-flac-bitdepth-24 = 24 бита
convert-mp3-mode = Качество
convert-mp3-vbr = VBR V{ $q }
convert-mp3-cbr = CBR { $kbps } кбит/с
convert-bitrate = Битрейт
convert-rate-hz-kbps = { $kbps } кбит/с
convert-vorbis-quality = Качество

## Podcasts
podcast-tab-discover = Обзор
podcast-add-by-url = Добавить по URL
podcast-cancel = Отмена
podcast-add-url-required = Введите URL ленты
podcast-add-url-invalid = URL должен начинаться с http:// или https://
podcast-unplayed-badge = Непрослушано: { $count }
podcast-updated-at = Обновлено { $when }
podcast-never-updated = Не обновлялось
podcast-retry = Повторить
podcast-no-results = Передачи не найдены
podcast-subscribed-badge = Вы подписаны
podcast-refresh = Обновить
podcast-unsubscribe = Отписаться
podcast-filter-all = Все
podcast-refreshing = Обновление…
podcast-episode-count =
    { $count ->
        [one] { $count } выпуск
        [few] { $count } выпуска
        [many] { $count } выпусков
       *[other] { $count } выпуска
    }
podcast-time-left = Осталось { $time }

## Artists
settings-artist-info = Информация об исполнителях
fetch-artist-info = Загружать изображения и сведения об исполнителях из интернета
fetch-artist-info-description = Искать фото исполнителей (через Deezer) и биографии (через Wikipedia) при просмотре в режиме Local или MPD. По умолчанию выключено. В режиме Subsonic/Navidrome игнорируется: там всегда показываются сведения об исполнителе с самого сервера.
artist-bio-more = Показать больше
artist-bio-less = Показать меньше

## Home
home = Главная
home-greeting-morning = Доброе утро
home-greeting-afternoon = Добрый день
home-greeting-evening = Добрый вечер
home-greeting-named = { $greeting }, { $name }
home-resume =
    В альбоме «{ $album }» вы прослушали { $count ->
        [one] 1 трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }.
home-subtitle =
    { $count ->
        [one] { $count } альбом в медиатеке
        [few] { $count } альбома в медиатеке
        [many] { $count } альбомов в медиатеке
       *[other] { $count } альбома в медиатеке
    }
home-welcome-title = Добро пожаловать в Aulos
home-open-settings = Открыть настройки
home-browse-radio = Обзор радио
home-no-history-hint = Начните слушать музыку, и здесь появятся недавно прослушанное, любимое за месяц и альбомы, к которым стоит вернуться.
home-most-played-month = Чаще всего за месяц
home-top-artists-month = Лучшие исполнители месяца
home-recently-added = Недавно добавленные
home-rediscover = Вспомнить
home-rediscover-hint = Альбомы, которые вы давно не слушали
home-random-picks = Случайный выбор
home-shuffle-picks = Перемешать выбор
home-plays =
    { $count ->
        [one] { $count } прослушивание
        [few] { $count } прослушивания
        [many] { $count } прослушиваний
       *[other] { $count } прослушивания
    }
home-decade-title = { $decade }-е
home-decade-albums =
    { $count ->
        [one] { $count } альбом
        [few] { $count } альбома
        [many] { $count } альбомов
       *[other] { $count } альбома
    }
home-decade-play = Воспроизвести вперемешку
home-decade-empty-hint = В медиатеке нет альбомов этого десятилетия
home-back = Назад

viz-toggle = Визуализация

## Drawers (settings, providers, equalizer, lyrics, queue)
settings-library-description = Папки, в которых Aulos ищет музыку.
settings-artist-tags = Теги исполнителей
settings-artist-tags-description = Как читаются теги с несколькими исполнителями из ваших файлов.
settings-playback-description = Переходы и громкость.
crossfade-description = Плавно сводить треки для более мягких переходов.
replay-gain-description = Выравнивать громкость между треками или альбомами.
settings-appearance = Внешний вид
settings-appearance-description = Как выглядит медиатека.
grid-size = Размер сетки
grid-size-description = Размер карточек альбомов, исполнителей и других.
settings-about-description = Версия, лицензия и ссылки
queue-history-label = Недавно прослушанное

## Scrobbling
scrobbling = Скробблинг
scrobble-connect = Подключить
scrobble-disconnect = Отключить
scrobble-auth-hint = Разрешите доступ для Aulos в открывшемся окне браузера, затем вернитесь и нажмите «Завершить подключение».
scrobble-error = Ошибка: { $message }
scrobble-error-server-url = Адрес сервера ListenBrainz должен начинаться с http:// или https://
scrobble-error-no-keys = Сначала введите ключ API и секрет Last.fm.
scrobble-error-no-token = Сначала нажмите «Подключить».
scrobble-import-cancel = Отменить импорт
scrobble-import-done = Импортировано прослушиваний: { $imported }. В вашей медиатеке найдено { $matched } из { $fetched } прослушиваний (уже были: { $skipped })
scrobble-import-cancelled = Импорт отменён после { $fetched } прослушиваний: добавлено { $imported }
scrobble-import-failed = Импорт остановлен: { $message } (добавлено прослушиваний: { $imported })
home-because-you-listened = Потому что вы слушали { $artist }
home-in-library = В вашей медиатеке
settings-search-placeholder = Поиск по настройкам

## Playlist import / export (M3U)
settings-playlists = Плейлисты
settings-playlists-description = Как плейлисты экспортируются в файлы M3U.
m3u-relative-paths = Использовать относительные пути в экспортируемых плейлистах
m3u-relative-paths-description = Записывать пути к трекам относительно файла плейлиста, чтобы он продолжал работать после переноса папки. Выключите, чтобы записывать абсолютные пути.

## Mini player
mini-player = Мини-плеер

## Compilations and album filters
settings-compilations = Сборники
settings-compilations-description = Альбомы разных исполнителей объединяются в группу «Various Artists».
show-compilations-in-artists = Показывать сборники в списке исполнителей
show-compilations-in-artists-description = Показывать «Various Artists» на странице исполнителей. Сборники всегда доступны на странице альбомов.
filter-albums = Альбомы
filter-compilations = Сборники
filter-eps = EP
filter-singles = Синглы
filter-live = Концертные
filter-favourites = Избранное
release-kind-album = Альбом
release-kind-ep = EP
release-kind-single = Сингл
release-kind-live = Концертный
release-kind-compilation = Сборник
release-count-album =
    { $count ->
        [one] { $count } альбом
        [few] { $count } альбома
        [many] { $count } альбомов
       *[other] { $count } альбома
    }
release-count-ep =
    { $count ->
        [one] { $count } EP
        [few] { $count } EP
        [many] { $count } EP
       *[other] { $count } EP
    }
release-count-single =
    { $count ->
        [one] { $count } сингл
        [few] { $count } сингла
        [many] { $count } синглов
       *[other] { $count } сингла
    }
release-count-live =
    { $count ->
        [one] { $count } концертный альбом
        [few] { $count } концертных альбома
        [many] { $count } концертных альбомов
       *[other] { $count } концертного альбома
    }
release-count-compilation =
    { $count ->
        [one] { $count } сборник
        [few] { $count } сборника
        [many] { $count } сборников
       *[other] { $count } сборника
    }
sort-recently-added = Недавно добавленные
sort-added = Добавлено
sort-title = Название
sort-artist = Исполнитель
sort-year = Год
scan-progress-title = Сканирование: { $root }

## Playback extras: stop after track, fades, party mode, auto-play, desktop integration
party-mode = Режим вечеринки
party-mode-description = Бесконечное случайное воспроизведение из жанров ниже (из всей медиатеки, если ничего не выбрано).
party-genres = Жанры для вечеринки
auto-play = Автовоспроизведение
auto-play-description = Что играть, когда очередь закончилась.
auto-play-off = Выкл.
auto-play-random = Случайное
auto-play-similar = Похожее
fade-duration = Плавное нарастание и затухание
fade-description = Плавно изменять громкость при воспроизведении, паузе, остановке и переключении треков.
settings-playback-extras = Затухание и непрерывное воспроизведение
settings-playback-extras-description = Плавные переходы и то, что играет после окончания очереди.
settings-desktop = Рабочий стол
settings-desktop-description = Уведомления, управление питанием и поведение окна.
notify-track-change = Уведомления о смене трека
notify-track-change-description = Показывать обложку и сведения о треке, когда окно в фоне.
inhibit-suspend = Не засыпать во время воспроизведения
inhibit-suspend-description = Не давать компьютеру уходить в сон, а экрану гаснуть, пока играет музыка.
inhibit-reason = Воспроизведение музыки
background-playback = Продолжать воспроизведение при закрытии окна
background-playback-description = Пока играет музыка, закрытие окна сворачивает Aulos вместо выхода.

## Properties drawer
album-properties = Свойства альбома
props-provider-unavailable = Сервер для этого трека не подключён.
props-not-applicable = неприменимо
props-artist = Исполнитель
props-album = Альбом
props-year = Год
props-date = Дата
props-source = Источник
props-source-local = Локальная медиатека
props-source-radio = Интернет-радио
props-source-podcast = Подкаст
props-codec = Кодек
props-bitrate = Битрейт
props-sample-rate = Частота дискретизации
props-bit-depth = Разрядность
props-channels = Каналы
props-duration = Длительность
props-encoder = Кодировщик
props-tag-formats = Теги
props-mode-cbr = постоянный (CBR)
props-mode-vbr = переменный (VBR)
props-mode-abr = средний (ABR)
props-mode-lossless = без потерь
props-nominal = номинальный { $value }
props-audio-data = аудио: { $size }
props-tracks = Треки
props-formats = Форматы
props-sample-rates = Частоты дискретизации
props-bit-depths = Разрядности

## Tag editor settings
settings-tagger = Редактор тегов
settings-tagger-description = Поиск в интернете и распознавание отпечатков для встроенного редактора тегов.
settings-tagger-app-key = Ключ приложения AcoustID
settings-tagger-user-key = Ваш ключ API AcoustID
settings-tagger-caa-cover = Использовать лицевую обложку из Cover Art Archive
settings-tagger-writing = Запись тегов
settings-tagger-id3v2-title = Версия ID3v2
settings-tagger-id3v2-desc = Версия, которая записывается в файлы MP3. «Оставить» сохраняет версию файла и использует 2.4 для файлов без тега.
settings-tagger-id3v1-title = Тег ID3v1
settings-tagger-id3v1-desc = Старый тег в конце файлов MP3. «Оставить» перезаписывает существующий и никогда не добавляет новый.
settings-tagger-keep = Оставить
settings-tagger-write = Записать
settings-tagger-timestamps-title = Сохранять время изменения
settings-tagger-timestamps-desc = Сохранённый файл сохраняет дату последнего изменения, поэтому резервные копии и сортировка по дате не считают его новым.
settings-tagger-verify-title = Проверять файлы после сохранения
settings-tagger-verify-desc = Перечитывает каждый файл и сообщает о полях, которые не уцелели при записи.
settings-tagger-releases = Выбор релиза MusicBrainz
settings-tagger-countries-title = Предпочтительные страны
settings-tagger-countries-desc = Релизы из этих стран идут первыми. Коды стран через запятую, лучшая первой; XW — весь мир.
settings-tagger-formats-title = Предпочтительные форматы
settings-tagger-formats-desc = Релизы на этих носителях идут первыми. Через запятую, лучший первым.
settings-tagger-types-title = Предпочтительные типы релизов
settings-tagger-types-desc = Типы релизов, которые идут первыми, например Album или EP, через запятую.
settings-tagger-discouraged-title = Типы релизов, которых следует избегать
settings-tagger-discouraged-desc = Выбираются, только если ничего другого не подходит, например Compilation или Bootleg.
settings-tagger-cover = Обложка
settings-tagger-cover-size-title = Размер обложки
settings-tagger-cover-size-desc = Размер, который загружается из Cover Art Archive. Чем больше обложка, тем больше файл.
settings-tagger-cover-fallback-title = Использовать обложку группы релизов
settings-tagger-cover-fallback-desc = Если у релиза нет лицевой обложки, используется обложка другого издания того же альбома.
settings-tagger-cover-extras-title = Другие изображения
settings-tagger-cover-extras-desc = Также встраивать эти изображения, если они есть у релиза.

## Tag editor
tagger-title = Редактор тегов
tagger-loading =
    { $count ->
        [one] Чтение { $count } файла…
        [few] Чтение { $count } файлов…
        [many] Чтение { $count } файлов…
       *[other] Чтение { $count } файла…
    }

## Tag editor: toolbar
tagger-add-files = Добавить файлы…
tagger-add-folder = Добавить папку…
tagger-submit = Отправить AcoustID
tagger-submit-count = Отправить AcoustID ({ $count })
tagger-save = Сохранить
tagger-saving = Сохранение: { $done } из { $total }…
tagger-revert = Отменить изменения
tagger-revert-all = Отменить все изменения
tagger-remove = Убрать
tagger-clear = Очистить
tagger-add-as-release-tooltip = Добавить эти файлы как новый релиз в MusicBrainz

## Tag editor: banners
tagger-dismiss = Скрыть
tagger-discard = Отбросить
tagger-cancel = Отмена
tagger-open-settings = Открыть настройки
tagger-scan-no-match = AcoustID не нашёл релиз для этих файлов (распознано { $identified } из { $total }).
tagger-scan-failures =
    { $count ->
        [one] Не удалось получить отпечаток или выполнить поиск для одного файла.
        [few] Не удалось получить отпечаток или выполнить поиск для { $count } файлов.
        [many] Не удалось получить отпечаток или выполнить поиск для { $count } файлов.
       *[other] Не удалось получить отпечаток или выполнить поиск для { $count } файла.
    }
tagger-scan-cancel = Отменить сканирование
tagger-submitting = Отправка отпечатков в AcoustID…

## Tag editor: files
tagger-files-count =
    { $count ->
        [one] { $count } файл
        [few] { $count } файла
        [many] { $count } файлов
       *[other] { $count } файла
    }
tagger-selected-count = Выбрано: { $count }
tagger-select-all = Выбрать все
tagger-unclustered = Файлы без альбома
tagger-various-artists = Разные исполнители
tagger-unknown-artist = Неизвестный исполнитель
tagger-cluster-select = Выбрать этот альбом
tagger-cluster-lookup = Найти этот альбом в MusicBrainz
tagger-cluster-scan = Сканировать этот альбом через AcoustID
tagger-cluster-add-release = Добавить этот альбом как релиз в MusicBrainz
tagger-empty-title = Файлов пока нет
tagger-empty-hint = Добавьте аудиофайлы или папку, чтобы изменить их теги. Файлы также можно отправить сюда из медиатеки командой «Изменить теги…».
tagger-status-modified = Несохранённые изменения
tagger-status-saving = Сохранение…
tagger-status-saved = Сохранено
tagger-status-error = Не удалось сохранить: { $error }
tagger-save-cancelled = Сохранение отменено.
tagger-cancelled = Отменено.
tagger-save-changed-on-disk = Файл изменился на диске после открытия. Перезагрузите его или сохраните ещё раз, чтобы перезаписать.
tagger-save-readback-failed = Файл записан, но не удалось прочитать его обратно для проверки: { $error }
tagger-read-only-format = Этот формат файла нельзя записать.
tagger-assignment = → { $number } { $title } { $score }%
tagger-unmatched = В релизе нет подходящего трека
tagger-acoustid-open = Открыть этот AcoustID на acoustid.org
tagger-recording-open = Открыть запись в MusicBrainz
tagger-submission-pending = Отправка…
tagger-submission-submitted = Отправлено
tagger-submission-failed = Не удалось отправить: { $error }

## Tag editor: metadata
tagger-pane-files = Файлы
tagger-metadata-title = Метаданные
tagger-metadata-selection =
    { $count ->
        [one] Выбран 1 файл
        [few] Выбрано { $count } файла
        [many] Выбрано { $count } файлов
       *[other] Выбрано { $count } файла
    }
tagger-metadata-empty-title = Ничего не выбрано
tagger-metadata-empty-hint = Выберите один или несколько файлов, чтобы увидеть и изменить их теги.
tagger-metadata-readonly = Выбранные файлы нельзя изменить, поэтому их теги показаны только для чтения.
tagger-different-values = (разные значения)
tagger-multiline-tooltip = Это значение занимает несколько строк, и его нельзя изменить здесь.
tagger-multi-hint = Несколько значений: разделяйте их символами «; ». Разделяются только поля-списки, такие как жанр или исполнители.
tagger-revert-field = Вернуть это поле к значению на диске
tagger-delete-field = Удалить это поле
tagger-add-field-custom = Имя своего поля
tagger-add-field-value = Значение
tagger-add-field = Добавить
tagger-add-field-known = Выберите поле…
tagger-add-field-error-no-selection = Сначала выберите файл, который можно изменить.
tagger-add-field-error-no-key = Выберите поле или введите его имя.
tagger-add-field-error-invalid-key = Имя поля может содержать только видимые символы ASCII и не может содержать «=».
tagger-add-field-error-no-value = Введите значение поля.

## Tag editor: cover art
tagger-cover-empty = Встроенных изображений нет.
tagger-cover-revert = Отменить изменения изображений
tagger-cover-remove = Удалить это изображение
tagger-cover-in-files = в { $count } из { $total } файлов
tagger-cover-placeholder = Декодирование…
tagger-cover-details = { $mime } · { $size }
tagger-picture-front = Лицевая обложка
tagger-picture-back = Задняя обложка
tagger-picture-leaflet = Буклет
tagger-picture-media = Носитель
tagger-picture-other = Другое
tagger-picture-tray = Внутренняя сторона трея
tagger-picture-liner = Тексты из буклета
tagger-picture-spine = Корешок
tagger-picture-track = Трек
tagger-picture-obi = Лента оби
tagger-picture-sticker = Наклейка
tagger-picture-poster = Постер
tagger-picture-watermark = Водяной знак
tagger-picture-raw = Исходное, без обработки
tagger-picture-matrix = Матрица или выводная канавка
tagger-picture-top = Верх
tagger-picture-bottom = Низ
tagger-picture-unknown = Неизвестный тип
tagger-cover-url-placeholder = Адрес изображения (https://…)
tagger-cover-url-add = Добавить по адресу
tagger-ui-image-url-invalid = Введите адрес, начинающийся с http:// или https://.
tagger-size-kb = { $value } КБ
tagger-size-mb = { $value } МБ

## Tag editor: MusicBrainz lookup
tagger-lookup-title = Поиск в MusicBrainz
tagger-lookup-files =
    { $count ->
        [one] 1 файл
        [few] { $count } файла
        [many] { $count } файлов
       *[other] { $count } файла
    }
tagger-lookup-artist = Исполнитель
tagger-lookup-album = Альбом или название релиза
tagger-lookup-barcode = Штрихкод
tagger-lookup-catalog-number = Номер по каталогу
tagger-lookup-release-id = ID релиза или ссылка
tagger-lookup-search = Найти
tagger-lookup-idle = Введите исполнителя и альбом, затем нажмите «Найти».
tagger-lookup-searching = Поиск…
tagger-lookup-failed = Не удалось выполнить поиск: { $error }
tagger-lookup-none = Релиз не найден. Измените исполнителя или альбом и повторите поиск.
tagger-lookup-tracks =
    { $count ->
        [one] 1 трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
tagger-lookup-loading-release = Загрузка релиза…
tagger-lookup-release-failed = Не удалось загрузить релиз: { $error }
tagger-lookup-acoustid-summary = AcoustID сопоставил { $matched } из { $total } файлов с релизом { $release }
tagger-lookup-matched = Сопоставлено { $matched } из { $total } файлов
tagger-lookup-unused =
    { $count ->
        [one] Для 1 трека релиза нет файла.
        [few] Для { $count } треков релиза нет файлов.
        [many] Для { $count } треков релиза нет файлов.
       *[other] Для { $count } трека релиза нет файлов.
    }
tagger-lookup-unmatched = Не сопоставлено: { $files }
tagger-lookup-unmatched-more = Не сопоставлено: { $files } и ещё { $more }
tagger-lookup-open = Открыть в MusicBrainz
tagger-lookup-open-discogs = Открыть в Discogs
tagger-lookup-discard = Отбросить релиз
tagger-lookup-close = Закрыть
tagger-lookup-cover-loading = Загрузка лицевой обложки…
tagger-lookup-cover-none = В Cover Art Archive нет лицевой обложки для этого релиза.
tagger-lookup-cover-failed = Не удалось загрузить лицевую обложку: { $error }
tagger-lookup-cover-found = Лицевая обложка найдена в Cover Art Archive.

## Tag editor: tools
tagger-tab-fields = Поля
tagger-tab-rename = Переименование файлов
tagger-tab-filename = Теги из имени файла
tagger-tab-batch = Пакетное редактирование
tagger-tab-match = Сопоставление с релизом
tagger-undo = Отменить
tagger-redo = Повторить
tagger-col-file = Файл
tagger-col-title = Название
tagger-col-artist = Исполнитель
tagger-col-album = Альбом
tagger-col-track = №
tagger-col-status = Состояние
tagger-tools-select = Выберите файлы, чтобы использовать этот инструмент.
tagger-tool-nochange = Ничего не изменится.
tagger-rename-script = Скрипт имён
tagger-rename-preset = Шаблоны
tagger-rename-help = Синтаксис имён Picard: %artist%, %album%, $num(%tracknumber%,2). Символ «/» начинает новую папку.
tagger-rename-where = Переместить в
tagger-rename-here = Оставить каждый файл в его папке
tagger-rename-into = Папка по моему выбору…
tagger-rename-pick-folder = Выберите папку назначения
tagger-rename-companions = Переносить тексты песен и файлы cue
tagger-rename-art = Брать с собой обложки из папки
tagger-rename-prune = Удалять опустевшие папки
tagger-rename-error = Ошибка скрипта в символе { $position }: { $message }
tagger-rename-summary = К переименованию: { $ready }, без изменений: { $unchanged }, в конфликте: { $conflicts }
tagger-rename-apply = Переименовать файлы ({ $count })
tagger-rename-conflict-duplicate = Другой файл получил бы то же имя
tagger-rename-conflict-exists = Файл с таким именем уже существует
tagger-rename-copy-only = Этот файл — лишь копия документа; переименуйте его там, откуда он взят.
tagger-ui-renamed = Переименовано файлов: { $count }.
tagger-ui-rename-partial = Переименовано файлов: { $moved }, с ошибкой: { $failed }: { $error }
tagger-filename-pattern = Шаблон
tagger-filename-help = Обозначьте каждую часть имени файла как %поле%, например %tracknumber% - %title%. Знак / позволяет читать и имена папок: %artist%/%album%/%title%. %ignore% пропускает текст.
tagger-filename-underscores = Считать подчёркивания пробелами
tagger-filename-summary = Имён, подходящих под шаблон: { $matched } из { $total }
tagger-filename-nomatch = Имя не подходит под шаблон
tagger-filename-apply = Задать теги ({ $count })
tagger-filename-error-empty = Введите шаблон.
tagger-filename-error-nofields = В шаблоне нет ни одного поля. Используйте %title%, %artist% и так далее.
tagger-filename-error-variable = «{ $name }» — не имя поля.
tagger-filename-error-adjacent = Поставьте текст между %{ $first }% и %{ $second }%.
tagger-batch-kind = Операция
tagger-batch-replace = Найти и заменить
tagger-batch-case = Изменить регистр
tagger-batch-clean = Убрать лишние пробелы
tagger-batch-affix = Добавить префикс или суффикс
tagger-batch-number = Пронумеровать треки
tagger-batch-copy = Копировать или переместить поле
tagger-batch-splitjoin = Разделить или объединить значения
tagger-batch-field = Поле
tagger-batch-all-text = Все текстовые поля
tagger-batch-find = Найти
tagger-batch-with = Заменить на
tagger-batch-regex = Регулярное выражение
tagger-batch-ignore-case = Не учитывать регистр
tagger-case-title = Каждое Слово С Заглавной
tagger-case-sentence = Заглавная в начале предложения
tagger-case-upper = ВЕРХНИЙ РЕГИСТР
tagger-case-lower = нижний регистр
tagger-batch-prefix = Префикс
tagger-batch-suffix = Суффикс
tagger-batch-start = Начать с
tagger-batch-restart = Начинать заново
tagger-batch-restart-never = Никогда
tagger-batch-restart-folder = В каждой папке
tagger-batch-restart-disc = На каждом диске
tagger-batch-total-tracks = Задать также число треков
tagger-batch-discs = Номера дисков
tagger-batch-discs-keep = Оставить
tagger-batch-discs-folder = Один диск на папку
tagger-batch-total-discs = Задать также число дисков
tagger-batch-order-hint = Файлы нумеруются в порядке списка.
tagger-batch-from = Из
tagger-batch-to = В
tagger-batch-copy-mode = Если в целевом поле уже есть значение
tagger-copy-overwrite = Заменить его
tagger-copy-empty = Оставить его
tagger-copy-append = Дописать после него
tagger-copy-prepend = Вставить перед ним
tagger-batch-separator = Разделитель
tagger-batch-clear-source = После этого очистить исходное поле
tagger-batch-split = Разделить
tagger-batch-join = Объединить
tagger-batch-summary = Изменится файлов: { $changed } из { $total }
tagger-batch-apply = Применить ({ $count })
tagger-batch-error-find = Введите искомый текст.
tagger-batch-error-regex = Недопустимое выражение: { $error }
tagger-batch-error-field = Выберите поле.
tagger-ui-tool-applied = Изменено файлов: { $count }.
tagger-match-files = Файлы и треки
tagger-match-no-track = Нет трека
tagger-match-fields = Изменения из релиза
tagger-match-col-field = Поле
tagger-match-col-now = Сейчас
tagger-match-col-release = Релиз
tagger-match-keep-all = Оставить всё своё
tagger-match-take-all = Взять всё из релиза
tagger-match-reapply = Применить снова
tagger-match-undone = Релиз больше не применён к файлам.
tagger-match-nochange = Релиз не меняет ни одного поля.
tagger-match-versions = Другие версии
tagger-match-versions-load = Показать
tagger-match-versions-loading = Загрузка списка версий…
tagger-match-versions-failed = Не удалось получить список версий: { $error }
tagger-match-versions-none = У этого релиза нет других версий.
tagger-match-versions-current = Текущая
tagger-lookup-found = Найдено релизов: { $count }

## Tag editor: field names
tagger-field-title = Название
tagger-field-artist = Исполнитель
tagger-field-album = Альбом
tagger-field-albumartist = Исполнитель альбома
tagger-field-date = Дата
tagger-field-genre = Жанр
tagger-field-tracknumber = Номер трека
tagger-field-totaltracks = Всего треков
tagger-field-discnumber = Номер диска
tagger-field-totaldiscs = Всего дисков
tagger-field-discsubtitle = Подзаголовок диска
tagger-field-compilation = Сборник
tagger-field-comment = Комментарий
tagger-field-lyrics = Текст песни
tagger-field-artists = Исполнители
tagger-field-composer = Композитор
tagger-field-lyricist = Автор текста
tagger-field-conductor = Дирижёр
tagger-field-arranger = Аранжировщик
tagger-field-producer = Продюсер
tagger-field-engineer = Звукоинженер
tagger-field-mixer = Звукорежиссёр
tagger-field-remixer = Автор ремикса
tagger-field-originaldate = Дата первого выпуска
tagger-field-originalyear = Год первого выпуска
tagger-field-label = Лейбл
tagger-field-catalognumber = Каталожный номер
tagger-field-barcode = Штрихкод
tagger-field-isrc = ISRC
tagger-field-asin = ASIN
tagger-field-media = Носитель
tagger-field-releasecountry = Страна выпуска
tagger-field-releasestatus = Статус релиза
tagger-field-releasetype = Тип релиза
tagger-field-script = Письменность
tagger-field-language = Язык
tagger-field-bpm = BPM
tagger-field-key = Тональность
tagger-field-mood = Настроение
tagger-field-grouping = Группировка
tagger-field-copyright = Авторские права
tagger-field-license = Лицензия
tagger-field-encodedby = Кодировщик
tagger-field-encodersettings = Настройки кодировщика
tagger-field-website = Веб-сайт
tagger-field-titlesort = Порядок сортировки названия
tagger-field-artistsort = Порядок сортировки исполнителя
tagger-field-albumsort = Порядок сортировки альбома
tagger-field-albumartistsort = Порядок сортировки исполнителя альбома
tagger-field-composersort = Порядок сортировки композитора
tagger-field-musicbrainz-recordingid = ID записи MusicBrainz
tagger-field-musicbrainz-trackid = ID трека MusicBrainz
tagger-field-musicbrainz-albumid = ID релиза MusicBrainz
tagger-field-musicbrainz-artistid = ID исполнителя MusicBrainz
tagger-field-musicbrainz-albumartistid = ID исполнителя релиза MusicBrainz
tagger-field-musicbrainz-releasegroupid = ID группы релизов MusicBrainz
tagger-field-musicbrainz-workid = ID произведения MusicBrainz
tagger-field-musicbrainz-discid = ID диска MusicBrainz
tagger-field-musicbrainz-labelid = ID лейбла MusicBrainz
tagger-field-acoustid-id = AcoustID
tagger-field-acoustid-fingerprint = Отпечаток AcoustID
tagger-field-replaygain-track-gain = ReplayGain: усиление трека
tagger-field-replaygain-track-peak = ReplayGain: пик трека
tagger-field-replaygain-album-gain = ReplayGain: усиление альбома
tagger-field-replaygain-album-peak = ReplayGain: пик альбома

## Tag editor page (navigation and notices)
tagger-notice-no-audio = В этой папке не найдено аудиофайлов.
tagger-notice-no-user-key = Сохраните свой ключ API AcoustID в настройках, чтобы отправлять отпечатки.
tagger-notice-keyring-failed = Не удалось прочитать ключ AcoustID из хранилища ключей: { $error }
tagger-task-failed = Фоновая задача завершилась с ошибкой: { $error }
tagger-fingerprint-failed = Не удалось вычислить отпечаток.
tagger-scan-no-key = Ключ приложения AcoustID не настроен.
tagger-lookup-bad-release-id = «{ $id }» — не идентификатор релиза.
tagger-discogs-no-token = Для поиска в Discogs нужен личный токен доступа. Добавьте его в Настройки → Редактор тегов.
tagger-cover-too-large = Обложка больше 20 МиБ.
tagger-cover-not-an-image = Cover Art Archive ответил чем-то, что не является изображением.

language = Язык
language-desc = Язык интерфейса. Изменения применяются сразу.
language-system = Как в системе

# --- browse.ftl ---
# props (views/properties.rs)
props-tab-track = Трек
props-tab-album = Альбом
props-empty-title = Ничего не выбрано
props-empty-hint = Откройте «Свойства» в меню трека или альбома.
props-reading-file = Чтение файла…
props-reading-files = Чтение файлов…
props-read-file-failed = Не удалось прочитать файл: { $error }
props-read-files-failed = Не удалось прочитать файлы: { $error }
props-container = Контейнер
props-size = Размер
props-replaygain-track = ReplayGain трека
props-replaygain-album = ReplayGain альбома
props-location = Расположение
props-not-read = Не прочитано
props-not-read-count =
    { $count ->
        [one] { $count } трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
props-album-not-in-library = «{ $album }» нет в медиатеке

# songs (views/songs.rs)
songs-total-days-hours = { $days } д { $hours } ч
songs-total-hours-minutes = { $hours } ч { $minutes } мин
songs-total-minutes = { $minutes } мин
songs-shuffle-all = Перемешать все
songs-empty-title = Песен пока нет
songs-empty-body = Добавьте папку с музыкой в настройках, и Aulos заполнит этот список.
songs-no-search-matches-title = Подходящих песен нет
songs-no-search-matches-body = В вашей медиатеке нет совпадений с «{ $query }».

# genres (views/genres.rs)
genres-song-count =
    { $count ->
        [one] { $count } песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }
genres-album-count =
    { $count ->
        [one] { $count } альбом
        [few] { $count } альбома
        [many] { $count } альбомов
       *[other] { $count } альбома
    }
genres-summary = { $songs } · { $albums } · { $duration }
genres-scanning = Сканирование медиатеки…
genres-empty-title = Жанров пока нет
genres-empty-body = Жанры берутся из тегов вашей музыки. Песни без тега жанра здесь не показываются.
genres-no-matches-title = Подходящих жанров нет
genres-no-matches-body = Нет жанров, соответствующих «{ $query }».
genres-not-found-title = Жанр не найден
genres-not-found-body = В этой медиатеке нет песен с тегом «{ $name }».
genres-all = Все жанры
genres-detail-empty-title = В этом жанре нет песен
genres-detail-empty-body = Из активного источника не удалось загрузить ничего с этим жанром.
genres-play-in-order = Воспроизвести по порядку
genres-top-artists = Лучшие исполнители

# folders (views/folders.rs)
folders-empty-title = Папок пока нет
folders-empty-body = Добавьте папку с музыкой в настройках, и здесь появится её структура каталогов.
folders-song-count =
    { $count ->
        [one] { $count } песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }

# menus (views/menus.rs)
menus-go-to-genre = Перейти к жанру
menus-new-playlist = Новый плейлист…
menus-no-playlists = Плейлистов пока нет
menus-album-not-in-library = «{ $album }» нет в медиатеке
menus-no-tracks-for = Нет треков: { $name }
menus-new-playlist-title = Новый плейлист
menus-prompt-name = Название
menus-prompt-name-hint = Название плейлиста
menus-prompt-create = Создать
menus-key-enter = Enter
key-esc = Esc

# artists (views/artists.rs)
artists-filter-album-artists = Исполнители альбомов
artists-filter-all-credited = Все указанные
artists-photos-hint = Фото появляются, когда включено «Данные из интернета › Фото исполнителей». Пока оно выключено, вместо фото показываются инициалы на цветном фоне.
artists-no-matches-title = Подходящих исполнителей нет
artists-no-matches-body = Среди ваших исполнителей нет совпадений с «{ $query }».
artists-no-favourites-title = Нет избранных исполнителей
artists-no-favourites-body = Отметьте сердечком несколько песен, и их исполнители появятся здесь.
artists-empty-title = Исполнителей пока нет
artists-empty-body = Добавьте папку с музыкой или подключите сервер MPD или Subsonic. Исполнители появятся, как только будут просканированы первые файлы.
artists-column-artist = Исполнитель
artists-column-length = Длительность
artists-loading = Загрузка медиатеки…
artists-not-found-title = Исполнитель не найден
artists-not-found-body = «{ $name }» больше нет в вашей медиатеке.
artists-all = Все исполнители
artists-summary = { $albums } · { $songs } · { $duration }
artists-song-count =
    { $count ->
        [one] { $count } песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }
artists-more = Ещё
artists-top-tracks = Популярные треки
artists-about = Об исполнителе
artists-bio-source = через MusicBrainz · Wikipedia
artists-no-bio = Биография этого исполнителя не найдена.
artists-online-opt-in = Данные из интернета включаются по желанию · Настройки › Данные из интернета

# expanded (views/expanded.rs)
expanded-nothing-playing = Ничего не играет
expanded-collapse-tip = Свернуть (Esc)
expanded-heading-album = Играет из альбома
expanded-heading-now-playing = Сейчас играет
expanded-mute = Выключить звук
expanded-unmute = Включить звук
expanded-more = Ещё
expanded-replaygain-chip = RG { $gain } дБ
expanded-up-next = Далее
expanded-nothing-queued = Очередь пуста
expanded-more-queued = Ещё { $count } · { $duration }
expanded-lyrics-searching = Поиск текста песни…
expanded-lyrics-not-found = Текст песни не найден
expanded-lyrics-not-found-hint = В файле ничего не встроено, и в интернете ничего не опубликовано.
expanded-lyrics-none = Нет текста песни
expanded-lyrics-none-hint = Ничего нет ни в файле, ни в .lrc рядом с ним.
expanded-search-online = Искать в интернете

# --- library.ftl ---
# albums (views/albums.rs)
albums-no-match-search-title = Подходящих альбомов нет
albums-no-match-search-body = В вашей медиатеке нет совпадений с этим запросом.
albums-no-match-search-clear = Сбросить поиск
albums-no-match-filters-title = Нет альбомов, подходящих под эти фильтры
albums-no-match-filters-body = Попробуйте другой тип, десятилетие или жанр.
albums-no-match-filters-clear = Сбросить фильтры
albums-filter-all = Все
albums-filter-eps = EP
albums-filter-singles = Синглы
albums-filter-compilations = Сборники
albums-filter-live = Концертные
albums-filter-decade = Десятилетие
albums-filter-any-decade = Любое десятилетие
albums-filter-any-genre = Любой жанр
albums-filter-favourites = Избранное
albums-search-match-summary = из { $total } альбомов соответствуют «{ $query }»
albums-search-artist-count =
    { $count ->
        [one] { $count } исполнитель
        [few] { $count } исполнителя
        [many] { $count } исполнителей
       *[other] { $count } исполнителя
    }
albums-search-song-count =
    { $count ->
        [one] { $count } песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }
albums-search-clears = сбросит
search-showing = Показано { $shown } из { $total }
albums-scanning = Сканирование медиатеки…
albums-empty-title = На полках пока пусто
albums-empty-body = Добавьте папку с музыкой или подключите сервер MPD или Subsonic. Сканирование идёт в фоне — включайте первый альбом, как только он появится.
albums-empty-add-folder = Добавить папку с музыкой
albums-empty-connect-server = Подключить сервер
albums-playing-badge = Играет
albums-column-album = Альбом
albums-column-year = Год
albums-column-kind = Тип
albums-column-tracks = Треки
albums-column-length = Длительность
albums-column-quality = Качество
albums-kind-album = Альбом
albums-kind-compilation = Сборник
albums-duration-hours = { $hours } ч { $minutes } мин
albums-duration-minutes = { $minutes } мин
albums-detail-loading-title = Загрузка альбома…
albums-detail-loading-body = Медиатека всё ещё сканируется.
albums-detail-missing-title = Альбом не найден
albums-detail-missing-body = Его больше нет в вашей медиатеке.
albums-disc = Диск { $number }
albums-song-count =
    { $count ->
        [one] { $count } песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }

# home (views/home.rs)
home-similar-hint = Исполнители, которые могут вам понравиться
home-not-in-library = Нет в вашей медиатеке
home-empty-scanning-body = Сканирование медиатеки… Рекомендации появятся, как только музыка будет проиндексирована.
home-empty-body = Добавьте папку с музыкой или подключите сервер в настройках. Интернет-радио и подкасты работают без медиатеки.
source-unavailable-offline-title = { $name } недоступен
source-unavailable-offline-body = Проверьте адрес сервера и подключение или переключитесь на другой источник.
source-unavailable-connecting-title = Подключение к { $name }…
source-unavailable-connecting-body = Медиатека появится, как только сервер ответит.
source-unavailable-empty-title = В { $name } нет музыки
source-unavailable-empty-body = Сервер ответил, но его медиатека пуста. Переключитесь на другой источник или проверьте сервер.
source-switch = Сменить источник
home-shuffle-everything = Перемешать всё
home-browse-albums = Обзор альбомов
home-see-all = Показать все
home-open-on-site = Открыть { $name } на { $site }
home-link-not-https = Отсюда можно открывать только защищённые ссылки https://.
home-favourites = Избранное
home-favourites-of-month = Избранное: { $month }
home-song-count =
    { $count ->
        [one] 1 песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }
home-decades = Десятилетия
home-decade-empty-title = Нет альбомов
home-month-1 = январь
home-month-2 = февраль
home-month-3 = март
home-month-4 = апрель
home-month-5 = май
home-month-6 = июнь
home-month-7 = июль
home-month-8 = август
home-month-9 = сентябрь
home-month-10 = октябрь
home-month-11 = ноябрь
home-month-12 = декабрь

# playlists (views/playlists.rs)
playlists-duration-hm = { $hours } ч { $minutes } мин
playlists-duration-m = { $minutes } мин
playlists-duration-s = { $seconds } с
playlists-song-count =
    { $count ->
        [one] 1 песня
        [few] { $count } песни
        [many] { $count } песен
       *[other] { $count } песни
    }
playlists-meta-duration = { $songs } · { $duration }
playlists-meta-rules = { $rules } · { $songs }
playlists-matching-songs = { $count } из { $total } подходящих песен
playlists-smart-meta = { $count } · обновляется автоматически
playlists-smart-meta-duration = { $count } · { $duration } · обновляется автоматически
playlists-new = Новый плейлист
playlists-import-tooltip = Импортировать файл плейлиста
playlists-section-smart = Умные
playlists-menu-rename = Переименовать…
playlists-menu-export = Экспорт…
playlists-menu-delete = Удалить…
playlists-empty-title = Плейлистов пока нет
playlists-empty-body = Создайте плейлист, соберите умный плейлист по правилам или импортируйте файл M3U / PLS.
playlists-pick-title = Выберите плейлист
playlists-pick-body = Выберите плейлист слева, чтобы увидеть его песни.
playlists-kind-playlist = Плейлист
playlists-kind-smart = Умный плейлист
playlists-kind-smart-label = Умный плейлист
playlists-edit-rules = Изменить правила
playlists-export = Экспорт
playlists-no-songs = Песен пока нет. Добавляйте песни из меню любого трека.
playlists-no-songs-smart = Нет песен, подходящих под эти правила.
playlists-order-random = случайно
playlists-order-asc = по полю «{ $field }» по возрастанию
playlists-order-desc = по полю «{ $field }» по убыванию
playlists-editor-name = Название
playlists-name-placeholder = Название плейлиста
playlists-editor-match = Условие:
playlists-editor-match-all = все
playlists-editor-match-any = любое
playlists-editor-of-rules = из этих правил
playlists-editor-from = От
playlists-editor-and = и
playlists-editor-to = До
playlists-editor-songs = песен,
playlists-editor-picked = выбранных
playlists-editor-matches-tail =
    { $count ->
        [one] песня подходит
        [few] песни подходят
        [many] песен подходят
       *[other] песни подходят
    }
playlists-editor-counting = Подсчёт совпадений…
playlists-editor-save = Сохранить правила
playlists-cancel = Отмена
playlists-create-hint-smart = Умный плейлист заполняется сам по правилам, которые вы зададите далее.
playlists-create-hint-plain = Пустой плейлист; добавляйте песни из меню любого трека.
playlists-create = Создать
playlists-rename-title = Переименовать плейлист
playlists-delete-title = Удалить «{ $name }»?
playlists-delete-body = Это действие нельзя отменить. Сами песни останутся в вашей медиатеке.
playlists-export-empty = Этот плейлист пуст, экспортировать нечего
playlists-export-done = Экспортировано песен: { $count }, файл: { $file }
playlists-export-done-skipped = Экспортировано песен: { $count }, файл: { $file } (пропущено нелокальных файлов: { $skipped })
playlists-export-failed = Не удалось экспортировать плейлист: { $reason }
playlists-filter-m3u = Плейлист M3U
playlists-filter-import = Плейлисты (M3U, M3U8, PLS)
playlists-export-dialog-title = Экспорт плейлиста
playlists-import-dialog-title = Импорт плейлистов

# --- media.ftl ---
# ---- radio view
radio-mode-name = Название
radio-mode-tag = Тег
radio-mode-country = Страна
radio-tab-saved = Сохранённые · { $count }
radio-add-name-placeholder = Название станции (необязательно)
radio-search-by-name = Поиск станций по названию
radio-search-by-tag = Поиск по тегу, например jazz
radio-search-by-country = Код страны, например RU
radio-filter-saved = Фильтр сохранённых станций
radio-sort-label = Сортировка: { $order }
radio-saved-empty-title = Нет сохранённых станций
radio-saved-empty-body = Найдите станции в разделе «Обзор» и нажмите на сердечко или добавьте URL потока.
radio-open-discover = Открыть «Обзор»
radio-unreachable-title = Каталог станций недоступен
radio-unreachable-body = { $count ->
    [one] Для раздела «Обзор» нужен онлайн-каталог станций. Ваша { $count } сохранённая станция по-прежнему играет.
    [few] Для раздела «Обзор» нужен онлайн-каталог станций. Ваши { $count } сохранённые станции по-прежнему играют.
    [many] Для раздела «Обзор» нужен онлайн-каталог станций. Ваши { $count } сохранённых станций по-прежнему играют.
   *[other] Для раздела «Обзор» нужен онлайн-каталог станций. Ваши { $count } сохранённой станции по-прежнему играют.
}
radio-go-to-saved = Перейти к сохранённым
radio-votes = { $count ->
    [one] { $votes } голос
    [few] { $votes } голоса
    [many] { $votes } голосов
   *[other] { $votes } голоса
}
radio-on-air = В ЭФИРЕ
radio-now = ♪ Сейчас: { $title }
radio-remove-from-saved = Удалить из сохранённых
radio-save-station = Сохранить станцию
radio-rename = Переименовать
radio-removed-toast = Станция «{ $name }» удалена из сохранённых
radio-adding-toast = Добавление станции…

# ---- podcasts view
podcasts-all-shows = Все передачи
podcasts-refresh-all-feeds = Обновить все ленты
podcasts-refresh-failed-title = { $count ->
    [one] Не удалось обновить { $count } ленту
    [few] Не удалось обновить { $count } ленты
    [many] Не удалось обновить { $count } лент
   *[other] Не удалось обновить { $count } ленты
}
podcasts-names-two = { $a } и { $b }
podcasts-names-many = { $a }, { $b } и ещё { $more }
podcasts-refresh-failed-detail = { $names }: { $reason }.
podcasts-refresh-failed-unreachable = Не удалось подключиться: { $names }.
podcasts-cached-ago = Показаны выпуски, сохранённые { $age } назад.
podcasts-dismiss = Скрыть
podcasts-retrying = Повтор…
podcasts-age-minutes = { $count ->
    [one] { $count } минуту
    [few] { $count } минуты
    [many] { $count } минут
   *[other] { $count } минуты
}
podcasts-age-hours = { $count ->
    [one] { $count } час
    [few] { $count } часа
    [many] { $count } часов
   *[other] { $count } часа
}
podcasts-age-days = { $count ->
    [one] { $count } день
    [few] { $count } дня
    [many] { $count } дней
   *[other] { $count } дня
}
podcasts-none-title = Подписок пока нет
podcasts-none-body = Найдите передачи в разделе «Обзор» или вставьте URL RSS-ленты. Новые выпуски появятся здесь и на главной.
podcasts-open-discover = Открыть «Обзор»
podcasts-menu-open = Открыть
podcasts-menu-unsubscribe = Отписаться…
podcasts-filter-unplayed-count = Непрослушанные · { $count }
podcasts-filter-downloaded-count = Загруженные · { $count }
podcasts-filter-episodes = Фильтр выпусков
podcasts-no-episodes-title = Нет выпусков
podcasts-no-episodes-body = В этой ленте пока нет выпусков.
podcasts-no-episodes-match = Нет выпусков, подходящих под фильтр
podcasts-show-caps = ПЕРЕДАЧА
podcasts-continue = Продолжить
podcasts-latest = Последний выпуск
podcasts-unsubscribe-hover = Также удаляет загруженные выпуски и позиции воспроизведения
podcasts-refresh-this-feed = Обновить эту ленту
podcasts-new-badge = НОВОЕ
podcasts-ep-cancelling = Отмена…
podcasts-ep-downloading-pct = Загрузка · { $pct }%
podcasts-ep-downloading = Загрузка…
podcasts-ep-played = Прослушано
podcasts-ep-in-progress = В процессе
podcasts-ep-unplayed-dur = Не прослушано · { $time }
podcasts-ep-unplayed = Не прослушано
podcasts-cancel-download = Отменить загрузку
podcasts-downloaded-remove = Загружено — нажмите, чтобы удалить
podcasts-download-offline = Загрузить для офлайн-доступа
podcasts-play-pause = Воспроизведение / пауза
podcasts-mark-unplayed = Отметить как непрослушанное
podcasts-mark-played = Отметить как прослушанное
podcasts-remove-download = Удалить загрузку
podcasts-download = Загрузить
podcasts-search-hint = Найдите подкасты или вставьте URL ленты
podcasts-search-failed = Не удалось выполнить поиск подкастов
podcasts-no-shows-body = Попробуйте другое название или вставьте URL ленты напрямую.
podcasts-discover-title = Обзор подкастов
podcasts-discover-body = Ищите в каталоге по названию передачи или вставьте URL RSS-ленты и нажмите Enter.
podcasts-cadence-daily = Ежедневно
podcasts-cadence-twice-weekly = Два раза в неделю
podcasts-cadence-weekly = Еженедельно
podcasts-cadence-biweekly = Раз в две недели
podcasts-cadence-monthly = Ежемесячно
podcasts-dur-hm = { $h } ч { $m } мин
podcasts-dur-m = { $m } мин
podcasts-dur-s = { $s } с
podcasts-subscribing-toast = Подписка…

# ---- converter view
converter-title = Конвертер
converter-lab-badge = LAB
converter-experimental-note = Экспериментальная функция. Оригиналы никогда не изменяются; результат сохраняется в
converter-dir-error = Не удалось использовать папку вывода: { $error }
converter-error-replaces-source = Перезапись заменила бы исходный файл. Выберите другую папку вывода или другой вариант для существующих файлов.
converter-change-folder = Сменить папку
converter-ffmpeg-missing = Для { $format } нужен ffmpeg, но он не найден в этой системе. Установите его, чтобы конвертировать в этот формат.
converter-checking-ffmpeg = Поиск ffmpeg…
converter-pane-output = Вывод
converter-queue-title = Очередь
converter-summary = { $jobs ->
    [one] { $jobs } задача · готово: { $done }
    [few] { $jobs } задачи · готово: { $done }
    [many] { $jobs } задач · готово: { $done }
   *[other] { $jobs } задачи · готово: { $done }
}
converter-summary-failed = ошибок: { $failed }
converter-empty-title = Нечего конвертировать
converter-empty-body = Добавьте аудиофайлы, видеофайлы или CUE-лист — или перетащите их сюда. Оригиналы никогда не изменяются.
converter-resume = Продолжить
converter-resume-tooltip = Продолжить очередь
converter-pause-tooltip = Приостановить очередь
converter-file-fallback = ФАЙЛ
converter-done-size = Готово · { $size }
converter-meta-convert = { $source } → { $target }
converter-meta-cue-one-file = CUE, один файл → { $target }
converter-meta-cue-track = Разделение CUE · трек { $current } из { $total } → { $target }
converter-meta-cue-tracks = { $total ->
    [one] Разделение CUE · { $total } трек → { $target }
    [few] Разделение CUE · { $total } трека → { $target }
    [many] Разделение CUE · { $total } треков → { $target }
   *[other] Разделение CUE · { $total } трека → { $target }
}
converter-meta-cue-split = Разделение CUE → { $target }
converter-meta-khz = { $khz } кГц
converter-meta-mono = моно
converter-meta-stereo = стерео
converter-show-in-folder = Показать в папке
converter-details = Подробности
converter-details-close = Закрыть
converter-details-copy = Копировать отчёт
converter-details-error = Ошибка
converter-details-warnings = Предупреждения
converter-details-outputs = Записанные файлы
converter-details-skipped = Пропущено (уже есть): { $count }
converter-details-more = … и ещё { $count }
converter-details-nothing = Сообщать не о чем.
converter-details-copied = Отчёт скопирован
converter-remove-from-queue = Удалить из очереди
converter-remove-from-list = Удалить из списка
converter-paused-percent = Пауза · { $percent }%
converter-progress-cue = { $percent }% · { $current }/{ $total }
converter-progress-eta = { $percent }% · осталось { $time }
converter-hidden-track = Скрытый трек
converter-warning-track = Трек { $track }: { $message }
converter-warning-truncated = Источник заканчивается на { $seconds } с раньше, чем должен (повреждённый или обрезанный файл); результат настолько же короче.
converter-warning-truncated-unknown = Источник повреждён или обрезан; результат может быть короче ожидаемого.
converter-warning-clipped = { $samples } сэмплов превысили полную шкалу и были ограничены.
converter-warning-no-replaygain = В источнике нет тегов ReplayGain для применения.
converter-warning-tags = Звук преобразован, но теги записать не удалось: { $reason }
converter-warning-rate = Этот формат нельзя записать с частотой { $requested } кГц; использовано { $used } кГц.
converter-split-cue = Разделить по CUE-листу
converter-copy-tags = Копировать теги и обложку
converter-copy-tags-hint = Теги, ReplayGain и лицевая обложка переносятся
converter-pick-source-folder-title = Выберите папку для преобразования
converter-existing = Если файл существует
converter-existing-rename = Оставить оба (переименовать)
converter-existing-skip = Пропустить
converter-existing-overwrite = Перезаписать
converter-resampler = Ресемплер
converter-resampler-fast = Быстрый
converter-resampler-balanced = Сбалансированный
converter-resampler-best = Лучший
converter-gain = ReplayGain
converter-gain-keep = Сохранить теги
converter-gain-apply = Применить к звуку
converter-gain-scan = Измерить и добавить теги
converter-gain-normalize = Нормализовать громкость
converter-pregap = Паузы CUE
converter-pregap-append = В конец предыдущего трека
converter-pregap-prepend = В начало следующего трека
converter-pregap-discard = Отбросить
converter-strict = Ошибка при повреждённых источниках
converter-strict-hint = Иначе обрезанный или повреждённый файл преобразуется, пока читается, и помечается предупреждением
converter-advanced = Дополнительные параметры
converter-dither = Дизеринг
converter-dither-auto = Автоматически
converter-dither-off = Никогда
converter-dither-on = Всегда
converter-dsd-rate = Частота DSD в PCM
converter-target-loudness = Целевая громкость
converter-lufs = { $value } LUFS
converter-limiter = Лимитер пиков
converter-limiter-hint = Не даёт усилению срезать самые громкие пики
converter-cover = Обложка
converter-cover-front = Только передняя обложка
converter-cover-all = Все изображения
converter-cover-none = Нет
converter-gapless = Без пауз (gapless)
converter-gapless-hint = Убирает задержку и дополнение кодера, которые есть в источниках MP3 и AAC
converter-ffmpeg-path = Программа ffmpeg
converter-ffmpeg-auto = Определять автоматически
converter-ffmpeg-browse = Обзор
converter-ffmpeg-recheck = Проверить снова
converter-ffmpeg-found = Найдено: { $version }
converter-ffmpeg-not-found = В этом месте нет работающего ffmpeg.
converter-pick-ffmpeg-title = Выберите программу ffmpeg
converter-skipped = Пропущено (уже существует)
converter-nothing-queued = Очередь пуста
converter-queued-files = { $count ->
    [one] { $count } файл
    [few] { $count } файла
    [many] { $count } файлов
   *[other] { $count } файла
}
converter-queue-estimate = { $files } · ~{ $from } → ~{ $to }
converter-queue-target = { $files } → { $target }
converter-more-formats = Другие форматы…
converter-depth-na = неприменимо для { $format }
converter-channels = Каналы
converter-compression = Сжатие
converter-compression-level = Уровень { $level }
converter-quality-value = Качество { $q }
converter-lossless = Без потерь
converter-channels-keep = Сохранить
converter-channels-mono = Моно
converter-channels-stereo = Стерео
converter-pattern-label = Шаблон имени файла
converter-presets = Пресеты
converter-preset-pick = Выберите пресет…
converter-preset-flac-archive = Архив FLAC (уровень 8)
converter-preset-flac-cd = FLAC качества CD (16 бит, 44,1 кГц)
converter-preset-opus-speech = Opus для речи (24 кбит/с, моно)
converter-preset-opus-phone = Opus для телефонов (64 кбит/с)
converter-preset-opus-music = Opus для музыки (128 кбит/с)
converter-preset-mp3-portable = MP3 для старых плееров (VBR V2)
converter-preset-name = Название пресета
converter-preset-save = Сохранить
converter-preset-rename = Переименовать
converter-preset-delete = Удалить
converter-preset-empty-name = Дайте пресету название.
converter-preset-name-taken = Пресет с таким названием уже есть.
converter-pattern-hint = { $tokens } — символ / создаёт папки
converter-cue-hint = Применяется к CUE-листам, добавленным в очередь
converter-cue-found = { $count ->
    [one] { $name } · найден { $count } трек
    [few] { $name } · найдено { $count } трека
    [many] { $name } · найдено { $count } треков
   *[other] { $name } · найдено { $count } трека
}
converter-output-folder = Папка вывода
converter-open = Открыть
converter-filter-name = Аудио, видео и файлы CUE
converter-pick-files-title = Выберите аудио- или видеофайлы либо CUE-лист
converter-pick-folder-title = Выберите папку вывода
converter-web-downloads = Загрузки браузера
converter-web-output-hint = Если папка не выбрана, браузер скачивает преобразованные файлы: один файл как есть, несколько — одним zip-архивом. Теги и обложки в браузере не копируются.
converter-web-too-large = { $count ->
    [one] Один файл слишком велик для открытия в браузере и был пропущен.
    [few] { $count } файла слишком велики для открытия в браузере и были пропущены.
    [many] { $count } файлов слишком велики для открытия в браузере и были пропущены.
   *[other] { $count } файла слишком велики для открытия в браузере и были пропущены.
}

# --- settings-.ftl ---
# Settings page: sections and navigation
settings-sec-sources = Источники
settings-sec-online = Данные из интернета
settings-sec-startup = Стартовая страница
settings-sec-desktop = Фоновое воспроизведение
settings-no-match-title = Подходящих настроек нет
settings-no-match-hint = Попробуйте другое слово, например «воспроизведение» или «скробблинг».
settings-badge-network = СЕТЬ

# Settings page: notices and toasts
settings-import-failed = Не удалось импортировать из { $service }: { $reason }
settings-import-cancelled = Импорт из { $service } отменён
settings-import-done =
    { $count ->
        [one] Импортировано 1 прослушивание из { $service }
        [few] Импортировано { $count } прослушивания из { $service }
        [many] Импортировано { $count } прослушиваний из { $service }
       *[other] Импортировано { $count } прослушивания из { $service }
    }
settings-loved-synced = Любимые треки синхронизированы: добавлено здесь — { $added }, отправлено в Last.fm — { $pushed }
settings-pick-folder-title = Выберите папку с музыкой
settings-add-folder-failed = Не удалось добавить папку: { $reason }
settings-folder-access-denied = Доступ к папке не предоставлен
android-no-activity = У приложения нет активности
android-edit-no-grant = Aulos не может изменять файлы в этой папке. Добавьте папку заново в «Настройки › Медиатека» и разрешите доступ.
android-edit-no-source = Этот файл был открыт без права на изменение, поэтому его теги не сохранены. Добавьте вместо этого его папку в «Настройки › Медиатека».
settings-folders-need-access-subject = Папкам с музыкой
settings-folders-need-access-suffix = нужно ваше разрешение, чтобы прочитать их снова
settings-folders-repick-notice = Выберите папку с музыкой заново в «Настройки › Медиатека», чтобы воспроизводить ваши файлы

# Settings page: library
settings-library-scanning = Сканирование…
settings-library-note = Папки с музыкой сканируются в локальную базу данных
settings-folders-empty = Папок с музыкой пока нет. Добавьте папку, чтобы создать медиатеку.
settings-folder-remove-tip = Удалить папку
settings-folder-rescan = Пересканировать
settings-folder-allow = Разрешить доступ
settings-folder-pick-again = Выбрать снова
settings-folder-tracks =
    { $count ->
        [one] 1 трек
        [few] { $count } трека
        [many] { $count } треков
       *[other] { $count } трека
    }
settings-folder-tracks-allow =
    { $count ->
        [one] 1 трек · разрешите доступ, чтобы воспроизвести его
        [few] { $count } трека · разрешите доступ, чтобы воспроизвести их
        [many] { $count } треков · разрешите доступ, чтобы воспроизвести их
       *[other] { $count } трека · разрешите доступ, чтобы воспроизвести их
    }
settings-folder-tracks-repick =
    { $count ->
        [one] 1 трек · выберите папку заново, чтобы воспроизвести его
        [few] { $count } трека · выберите папку заново, чтобы воспроизвести их
        [many] { $count } треков · выберите папку заново, чтобы воспроизвести их
       *[other] { $count } трека · выберите папку заново, чтобы воспроизвести их
    }
settings-folder-unavailable = Недоступна · пропускается в офлайне, не удаляется
settings-folder-result-nested = Просканировано в составе { $parent }
settings-folder-result-empty = Музыкальных файлов не найдено, поэтому ничего не удалено
settings-folder-result-mostly-gone = Не найдено треков: { $gone } из { $known }. Пока ничего не удалено: просканируйте ещё раз для подтверждения
settings-folder-result-incomplete = Часть этой папки не удалось прочитать; треки в ней сохранены
settings-folder-result-unreadable = Не удалось прочитать файлов: { $count }
settings-folder-result-changes = Последнее сканирование: новых { $added }, изменённых { $updated }, перемещённых { $moved }, отсутствующих { $missing }
settings-folder-add = Добавить папку
settings-folder-path-hint = …или введите путь
settings-folder-add-path = Добавить
settings-missing-title = Отсутствующие файлы
settings-missing-note = Треки, файлы которых не найдены, скрыты. Избранное, оценки и места в плейлистах сохраняются на случай, если файл вернётся.
settings-missing-count = Отсутствующих треков: { $count }
settings-missing-none = Отсутствующих треков нет
settings-missing-more = …и ещё { $count }
settings-missing-purge = Удалить все отсутствующие
settings-missing-purged = Удалено отсутствующих треков: { $count }
settings-missing-purge-confirm =
    { $count ->
         [one] { $count } отсутствующий трек будет удалён навсегда вместе с избранным, оценкой, прослушиваниями и записями в плейлистах. Это нельзя отменить.
         [few] { $count } отсутствующих трека будут удалены навсегда вместе с избранным, оценками, прослушиваниями и записями в плейлистах. Это нельзя отменить.
        *[other] { $count } отсутствующих треков будут удалены навсегда вместе с избранным, оценками, прослушиваниями и записями в плейлистах. Это нельзя отменить.
    }
settings-data-title = Ваши данные
settings-data-note = Избранное, оценки, прослушивания и плейлисты хранятся в базе данных медиатеки.
settings-data-backup = Резервная копия медиатеки…
settings-data-backup-title = Резервная копия медиатеки
settings-data-export = Экспорт избранного и плейлистов…
settings-data-export-title = Экспорт избранного и плейлистов
settings-data-import = Импорт…
settings-data-import-title = Импорт избранного и плейлистов
settings-data-filter-db = Резервная копия медиатеки
settings-data-filter-json = Данные Aulos
settings-data-filter-any = Данные Aulos или резервная копия медиатеки
settings-data-backed-up = Резервная копия медиатеки сохранена: { $path }
settings-data-exported = Экспортировано треков: { $tracks }, плейлистов: { $playlists } — { $path }
settings-data-imported = Импортировано: избранного { $favourites }, оценок { $ratings }, прослушиваний { $plays }, плейлистов { $playlists }. Нет в этой медиатеке: { $unmatched }
settings-data-failed = { $reason }
settings-watch-title = Отслеживать изменения
settings-watch-desc = Автоматически пересканировать, когда файлы в папках с музыкой изменяются.
settings-artist-tags-heading = Теги исполнителей
settings-artist-tags-note = Как группируются указания совместных исполнителей
settings-split-title = Разделять совместных исполнителей
settings-split-desc = «A feat. B» и «A; B» отображаются как отдельные исполнители. Ваши теги не изменяются.
settings-delimiters-title = Разделители исполнителей
settings-delimiters-desc = Разделители, по которым делятся указания исполнителей (когда разделение включено); записываются через |.
settings-reset = Сбросить
settings-compilations-heading = Сборники и плейлисты
settings-show-va-title = Показывать «Various Artists» в исполнителях
settings-show-va-desc = Сборники в любом случае доступны в разделе «Альбомы».
settings-m3u-relative-title = Относительные пути в экспортируемых плейлистах M3U
settings-m3u-relative-desc = Записывать пути к трекам относительно файла плейлиста, а не абсолютные.

# Settings page: sources
settings-sources-note = Серверы MPD и Subsonic / OpenSubsonic
settings-sources-empty = Серверов пока нет. Ваша локальная медиатека всегда доступна.
settings-add-mpd = Добавить сервер MPD
settings-add-subsonic = Добавить сервер Subsonic
settings-card-testing = Проверка…
settings-card-active = Активный источник
settings-card-untested = Не проверено
settings-card-testing-btn = Проверка
settings-retry = Повторить
settings-test = Проверить
settings-edit = Изменить
settings-editor-mpd-title = Сервер MPD
settings-editor-subsonic-title = Сервер Subsonic / OpenSubsonic
settings-field-name = Название
settings-field-host = Хост
settings-field-port = Порт
settings-field-password-optional = Пароль (необязательно)
settings-field-server-url = URL сервера
settings-field-username = Имя пользователя
settings-field-password-or-key = Пароль или ключ API
settings-field-mpd-name-hint = MPD в гостиной
settings-web-tls-note = Браузер сам проверяет сертификаты TLS, поэтому серверы с самоподписанными сертификатами работают, только если браузер доверяет их сертификату. Сервер также должен разрешать запросы с этого сайта (CORS) и использовать https, если эта страница открыта по https.
settings-web-password-note = Пароль хранится в открытом виде в localStorage этого браузера для данного сайта: в вебе нет системного хранилища ключей.
settings-accept-invalid-certs = Принимать недействительные сертификаты TLS (серверы с самоподписанными сертификатами)
settings-stream-quality-title = Качество потока
settings-field-stream-format = Формат
settings-field-stream-bitrate = Максимальный битрейт
settings-stream-original = Оригинал
settings-stream-bitrate-unlimited = Без ограничений
settings-stream-bitrate-kbps = { $kbps } кбит/с
settings-stream-note = «Оригинал» воспроизводит каждую песню в том виде, в каком она хранится на сервере. При выбранном формате или ограничении битрейта сервер конвертирует песни на лету, что экономит трафик на медленных или лимитных соединениях. Если задано только ограничение битрейта, формат выбирает сервер.
settings-testing-connection = Проверка подключения…
settings-test-connection = Проверить подключение
settings-start-scan = Запустить сканирование сервера
settings-scan-unsaved = Сначала сохраните сервер и подключитесь к нему.
settings-cancel = Отмена
settings-err-name-host = Укажите название и хост сервера.
settings-err-port = Порт должен быть числом от 1 до 65535.
settings-err-name-url = Укажите название и URL сервера.
settings-err-url-scheme = URL должен начинаться с http:// или https://.
settings-err-username = Введите имя пользователя.
settings-server-saved = Сервер сохранён
settings-server-remove-confirm = «{ $name }» и сохранённый пароль будут удалены.
settings-server-remove-cached-confirm = «{ $name }», сохранённый пароль и кэшированные данные будут удалены.

# Settings page: playback
settings-off = Выкл.
settings-seconds = { $value } с
settings-output-device-title = Устройство вывода
settings-output-device-desc = Звуковая карта или ЦАП для воспроизведения. Применяется со следующего трека.
settings-output-device-default = Системное по умолчанию
settings-gapless-title = Воспроизведение без пауз
settings-gapless-desc = Подготавливать следующий трек, чтобы идущие подряд треки воспроизводились без паузы.
settings-stop-after-title = Остановить после текущего трека
settings-stop-after-desc = Воспроизведение останавливается в конце каждого трека, а не продолжается по очереди.
settings-crossfade-title = Плавный переход
settings-crossfade-desc = Наложение конца одного трека на начало следующего. Треки одного альбома остаются без пауз.
settings-fade-title = Плавность при воспроизведении, паузе и остановке
settings-fade-desc = Короткое изменение громкости вместо резкого обрыва.
settings-replaygain-desc = Режим «Альбом» сохраняет динамику между треками одного альбома.
settings-autoplay-title = Когда очередь закончилась
settings-autoplay-desc = Продолжать играть случайные альбомы или музыку, похожую на только что игравшую.
settings-party-title = Режим вечеринки
settings-party-desc = Бесконечная случайная очередь из жанров ниже (из всей медиатеки, если ничего не выбрано).
settings-party-no-more-genres = В медиатеке больше нет жанров

# Settings page: equalizer
settings-eq-note = Десять полос, применяются к локальному воспроизведению
settings-eq-enabled-desc = Обойти эквалайзер, не теряя настроек.
settings-eq-preset-desc = Встроенные кривые и ваши сохранённые.
settings-eq-modified = { $name } (изменён)
settings-eq-custom = Пользовательский
settings-eq-overwrite-confirm = Заменить пресет «{ $name }» текущими настройками?
settings-eq-delete-confirm = Пресет «{ $name }» будет удалён.
settings-eq-preamp-desc = Уменьшите, если усиленные полосы начинают клиппировать.
settings-eq-reset-flat = Сбросить на плоскую кривую
settings-eq-save-preset = Сохранить пресет
settings-eq-delete-preset = Удалить пресет
settings-eq-name-hint = Сохранить текущие настройки как…
settings-eq-save-as = Сохранить как
settings-headphones-title = Коррекция наушников
settings-headphones-desc = Ищите в базе OPRA или импортируйте файл ParametricEQ.txt из AutoEq или squig.link.
settings-headphones-uses = «Коррекция» применяет точную кривую перед десятью полосами, которые можно и дальше настраивать. «Пресет EQ» приближает её десятью полосами, чтобы её можно было изменить.
settings-headphones-use-correction = Коррекция
settings-headphones-use-preset = Пресет EQ
settings-headphones-preset-loaded = Загружено в десять полос как пресет «{ $name }»
settings-headphones-opra = Профили из OPRA by Roon — открытого каталога кривых эквализации для наушников, который ведёт сообщество.
settings-headphones-loading-list = Загрузка списка…
settings-headphones-load-list = Загрузить список профилей
settings-headphones-search-hint = Поиск наушников (от 2 букв)
settings-headphones-no-match = Подходящих профилей нет
settings-headphones-keep-typing = Продолжайте вводить, чтобы сузить список.
settings-headphones-import-failed = Не удалось импортировать профиль: { $reason }
settings-headphones-load-failed = Не удалось загрузить список: { $reason }

# Settings page: scrobbling
settings-scrobbling-note = Прослушивание засчитывается после 50% или 4 минут
settings-scrobble-streams-title = Скробблить радио и подкасты
settings-scrobble-streams-desc = Потоки по умолчанию выключены.
settings-scrobble-subsonic-server-title = Сообщать о прослушиваниях серверу Subsonic
settings-scrobble-subsonic-server-desc = Обновляет счётчики прослушиваний и «недавно прослушанное» на сервере.
settings-scrobble-subsonic-direct-title = Скробблить треки Subsonic и в сервисы выше
settings-scrobble-subsonic-direct-desc = Выключите, если сервер уже пересылает прослушивания, иначе они учтутся дважды.
settings-love-title = Отмечать треки как любимые в Last.fm / Libre.fm
settings-love-desc = Добавление трека в избранное отмечает его любимым и там.
settings-sync-loved-title = Синхронизировать любимые треки
settings-sync-loved-desc = Любимые треки становятся избранными здесь, а избранные — любимыми там.
settings-sync-now = Синхронизировать
settings-import-on-connect-title = Импортировать историю после подключения
settings-import-on-connect-desc = Один раз считывает историю прослушиваний сервиса после его подключения.
settings-svc-connected = Подключено как { $user }
settings-svc-connected-paused = Подключено как { $user } · приостановлено
settings-svc-connected-queued =
    { $count ->
        [one] Подключено как { $user } · 1 ожидает отправки
        [few] Подключено как { $user } · { $count } ожидают отправки
        [many] Подключено как { $user } · { $count } ожидают отправки
       *[other] Подключено как { $user } · { $count } ожидают отправки
    }
settings-svc-not-connected = Не подключено
settings-import-history = Импортировать историю
settings-complete-connection = Завершить подключение
settings-checking = Проверка…
settings-lb-token-hint = Вставьте свой пользовательский токен ListenBrainz
settings-lb-server-hint = Сервер ListenBrainz (пусто: listenbrainz.org)
settings-lb-token-help = Токен находится на listenbrainz.org в разделе Settings → User token.
settings-lastfm-keys-note = Для Last.fm нужны ваш собственный ключ API и общий секрет (last.fm/api/account/create).
settings-api-key = Ключ API
settings-shared-secret = Общий секрет
settings-save-keys = Сохранить ключи
settings-import-progress-title = Импорт истории прослушиваний из { $service }
settings-import-read = прочитано: { $fetched }
settings-import-summary = Найдено в медиатеке: { $matched } · добавлено в историю: { $imported }. Найденные прослушивания используются в подборке «Вспомнить» на главной.

# Settings page: online data
settings-online-note = По умолчанию выключено. Ничего не покидает ваш компьютер, пока вы это не включите.
settings-bio-title = Биографии исполнителей
settings-bio-desc = Текст из Wikipedia для локальных медиатек и MPD. Серверы Subsonic используют свои данные.
settings-photos-title = Фото исполнителей
settings-photos-desc = Изображения Deezer для локальных медиатек и MPD. Серверы Subsonic используют свои данные.
settings-radio-icons-title = Значки радиостанций
settings-radio-icons-desc = Загружаются с сервера каждой станции.
settings-because-title = «Потому что вы слушали…» на главной
settings-because-desc = Подборки похожих исполнителей из подключённого сервиса скробблинга.

# Settings page: tag editor keys
settings-acoustid-app-title = Ключ приложения AcoustID
settings-acoustid-app-desc = Нужен для поиска по отпечаткам. Не является секретом.
settings-acoustid-app-hint = Ключ приложения
settings-acoustid-user-title = Пользовательский ключ AcoustID
settings-acoustid-user-desc-stored = Ваш ключ хранится в системном хранилище ключей. Введите новый, чтобы заменить его.
settings-acoustid-user-desc-optional = Необязательно. Позволяет отправлять отпечатки. Хранится в системном хранилище ключей, а не в файле настроек.
settings-acoustid-user-desc-checking = Проверка системного хранилища ключей…
settings-acoustid-user-hint = Пользовательский ключ
settings-discogs-title = Токен Discogs
settings-discogs-desc-stored = Ваш личный токен хранится в системной связке ключей. Введите новый, чтобы заменить его.
settings-discogs-desc-missing = Нужен для поиска в Discogs; создайте его в настройках разработчика Discogs. Хранится в системной связке ключей, а не в файле настроек.
settings-discogs-hint = Личный токен
settings-secret-remove-confirm = «{ $name }» будет удалён из системного хранилища ключей.
settings-caa-title = Предпочитать обложки из Cover Art Archive
settings-caa-desc = При применении релиза MusicBrainz в редакторе тегов.

# Settings page: appearance
settings-theme-title = Тема
settings-theme-desc = «Системная» следует тёмной или светлой настройке вашего рабочего стола.
settings-theme-system = Системная
settings-theme-dark = Тёмная
settings-theme-light = Светлая
settings-tint-title = Подкрашивать интерфейс цветом обложки
settings-tint-desc = Акцентный цвет следует за основным цветом играющего альбома.
settings-follow-system-colors-title = Использовать цвета системы
settings-follow-system-colors-desc = Рисовать палитрой и акцентным цветом рабочего стола вместо собственных цветов Aulos. Светлая и тёмная темы всегда следуют системе.
settings-reduce-motion-title = Уменьшить анимацию
settings-reduce-motion-desc = Отключает плавные появления, скольжения и другие анимации интерфейса.
settings-home-rows-wheel-title = Прокручивать ряды на главной колесом мыши
settings-home-rows-wheel-desc = Выкл.: колесо прокручивает страницу, а ряды двигаются стрелками, трекпадом или горизонтальным колесом.
settings-ui-scale-title = Размер интерфейса
settings-ui-scale-desc = Масштабирует всё окно. Ctrl + = / Ctrl + − / Ctrl + 0 меняют его в любом месте.

# Settings page: startup
settings-startup-last-visited = Последняя открытая страница
settings-display-name-title = Отображаемое имя
settings-display-name-desc = Используется в приветствии на главной («Добрый вечер, Сэм»). Оставьте пустым, чтобы имя не показывалось.
settings-display-name-hint = Ваше имя
settings-startup-page-title = Стартовая страница
settings-startup-page-desc = Открывается при запуске Aulos.
settings-startup-last-source = Последний использованный источник
settings-startup-source-title = Источник при запуске
settings-startup-source-desc = Медиатека, с которой открывается Aulos.
settings-autoplay-launch-title = Начинать воспроизведение при запуске
settings-autoplay-launch-desc = Воспроизводит вашу медиатеку, как только она загрузится.
settings-remember-queue-title = Запоминать очередь при выходе
settings-remember-queue-desc = При следующем запуске восстанавливает очередь и позицию, на паузе. Не используется с MPD.

# Settings page: desktop
settings-desktop-note = Интеграция с рабочим столом
settings-background-title = Продолжать воспроизведение при закрытии окна
settings-background-desc = Пока играет музыка, окно сворачивается вместо выхода; MPRIS и мультимедийные клавиши продолжают работать.
settings-notify-title = Уведомлять о смене трека
settings-notify-desc = Уведомление рабочего стола с обложкой, пока окно не в фокусе.
settings-inhibit-title = Не засыпать во время воспроизведения
settings-inhibit-desc = Удерживает блокировку сна рабочего стола во время воспроизведения.
settings-close-tray-title = Закрывать в системный трей
settings-close-tray-desc = Закрытие окна скрывает Aulos в трей вместо выхода; выйти можно из меню трея. Требуется рабочий стол с поддержкой трея.
settings-minimize-tray-title = Сворачивать в системный трей
settings-minimize-tray-desc = Свёрнутое окно скрывается в трей; щёлкните значок в трее, чтобы вернуть его. Wayland не сообщает приложениям о сворачивании окна, поэтому там работает только закрытие в трей.

# Settings page: experimental
settings-experimental-note = Функции, которые ещё тестируются
settings-converter-title = Конвертер файлов
settings-converter-desc = Показывает страницу «Конвертер»: перекодирование и извлечение звука из локальных файлов.

# Settings page: about
settings-version = Версия { $version }
settings-about-blurb = Музыкальный плеер для вашей собственной медиатеки. Лицензия GPL-3.0-only.
settings-project-page = Страница проекта
settings-author = Автор: Gianluca Boiano
settings-author-page = Автор на GitHub

# Settings page: extra search terms (separate terms with |)
settings-kw-library = Отслеживать изменения | автоматическое пересканирование | наблюдение за файлами
settings-kw-sources = Источники | MPD | Subsonic | OpenSubsonic | Navidrome | сервер | провайдер | подключение
settings-kw-playback = Без пауз | Остановить после текущего трека | остановка после каждого трека
settings-kw-equalizer = Эквалайзер | предусилитель | пресет | AutoEQ | OPRA | полосы | наушники
settings-kw-scrobbling = Скробблинг | Last.fm | ListenBrainz | Libre.fm | скробблить | история прослушиваний | импорт | любимые
settings-kw-online = Биографии исполнителей | Фото исполнителей | Значки радиостанций | Данные из интернета | сеть | рекомендации | Потому что вы слушали
settings-kw-tagger = AcoustID | Cover Art Archive
settings-kw-appearance = Тема | Тёмная | Светлая | Системная | Подкрашивание | цвет обложки | Уменьшить анимацию | анимации
settings-kw-startup = Начинать воспроизведение при запуске | автовоспроизведение | Отображаемое имя | приветствие | имя пользователя | Запоминать очередь при выходе
settings-kw-desktop = Рабочий стол | трей | закрытие окна
settings-kw-about = версия | лицензия | GPL

# --- shell.ftl ---
# app: toasts and notices
app-toast-undo = Отменить
app-toast-allow = Разрешить
toast-dismiss = Закрыть
crash-stopped = Aulos остановился из-за ошибки:
crash-report-saved = Подробности сохранены в:
crash-attach = Приложите этот файл к сообщению об ошибке.
app-toast-queued =
    { $count ->
        [one] В очередь добавлен 1 трек
        [few] В очередь добавлено { $count } трека
        [many] В очередь добавлено { $count } треков
       *[other] В очередь добавлено { $count } трека
    }
app-toast-added-to-playlist =
    { $count ->
        [one] { $count } трек добавлен в «{ $playlist }»
        [few] { $count } трека добавлено в «{ $playlist }»
        [many] { $count } треков добавлено в «{ $playlist }»
        *[other] { $count } трека добавлено в «{ $playlist }»
    }
app-toast-open-files-failed = Не удалось открыть эти файлы
app-toast-playback-failed = Ошибка воспроизведения: { $reason }
app-toast-action-failed = Не удалось выполнить действие: { $reason }
app-toast-scan-started = { $server } сканирует свои папки с музыкой
app-toast-playlists-imported =
    { $count ->
        [one] Импортирован 1 файл плейлиста
        [few] Импортировано { $count } файла плейлистов
        [many] Импортировано { $count } файлов плейлистов
       *[other] Импортировано { $count } файла плейлистов
    }
app-toast-playlist-import-failed = Не удалось импортировать плейлист: { $reason }
app-toast-converted =
    { $count ->
        [one] Конвертирован 1 файл
        [few] Конвертировано { $count } файла
        [many] Конвертировано { $count } файлов
       *[other] Конвертировано { $count } файла
    }
app-toast-converted-failed =
    { $count ->
        [one] Конвертирован 1 файл, ошибок: { $failed }
        [few] Конвертировано { $count } файла, ошибок: { $failed }
        [many] Конвертировано { $count } файлов, ошибок: { $failed }
       *[other] Конвертировано { $count } файла, ошибок: { $failed }
    }
app-toast-subscribed = Вы подписались на «{ $name }»
app-toast-subscribe-failed = Не удалось подписаться: { $reason }
app-toast-unsubscribe-failed = Не удалось отписаться: { $reason }
app-toast-download-failed = Не удалось загрузить: { $reason }
app-toast-station-saved = Сохранено: { $name }
app-toast-station-already-saved = «{ $name }» уже сохранена
app-toast-station-save-failed = Не удалось сохранить станцию: { $reason }
app-toast-station-play-failed = Не удалось воспроизвести станцию: { $reason }
app-toast-visualizer-needs-gpu = Для визуализации нужен GPU-рендерер
app-web-start-failed = Не удалось запустить Aulos: этому браузеру нужен WebGL2 или WebGPU.
open-browser-failed = Не удалось открыть браузер: { $reason }
open-browser-tab-blocked = Не удалось открыть браузер: новая вкладка заблокирована
open-path-failed = Не удалось открыть { $path }: { $reason }
open-path-unsupported = Локальные файлы и папки нельзя открыть из браузера

# now bar
nowbar-nothing-playing = Ничего не играет
nowbar-pick-something = Выберите альбом или песню
nowbar-favorite-remove = Удалить из избранного
nowbar-favorite-add = Добавить в избранное
nowbar-shuffle = Перемешать
nowbar-previous = Предыдущий
nowbar-pause = Пауза
nowbar-play = Воспроизвести
nowbar-stop = Стоп
nowbar-next = Следующий
nowbar-repeat = Повтор
nowbar-repeat-all = Повторять все
nowbar-repeat-one = Повторять один
nowbar-live = ЭФИР
nowbar-volume = Громкость
nowbar-mute = Выключить звук
nowbar-unmute = Включить звук
nowbar-expand = Развернуть
picture-enlarge = Увеличить изображение
nowbar-visualizer = Визуализация
nowbar-properties = Свойства
nowbar-lyrics = Текст песни
nowbar-queue = Очередь

# sidebar
tabbar-more = Ещё
sidebar-home = Главная
sidebar-albums = Альбомы
sidebar-artists = Исполнители
sidebar-songs = Песни
sidebar-genres = Жанры
sidebar-folders = Папки
sidebar-playlists = Плейлисты
sidebar-podcasts = Подкасты
sidebar-radio = Радио
sidebar-settings = Настройки
sidebar-tag-editor = Редактор тегов
sidebar-converter = Конвертер
sidebar-lab-badge = LAB
sidebar-section-library = МЕДИАТЕКА
sidebar-section-listen = СЛУШАТЬ
sidebar-section-playlists = ПЛЕЙЛИСТЫ
sidebar-collapse = Свернуть боковую панель
sidebar-expand = Развернуть боковую панель
sidebar-new-playlist = Новый плейлист

# visualizer
viz-start-failed = Не удалось запустить визуализацию: { $reason }
viz-starting = Запуск визуализации…
viz-presets-folder = папке с пресетами
viz-no-presets = Пресеты MilkDrop не найдены. Поместите файлы .milk / .milk2 в { $dir }
viz-close = Закрыть (Esc)
viz-preset-locked-tip = Пресет закреплён (L)
viz-lock-preset-tip = Закрепить пресет (L)
viz-preset-locked = Пресет закреплён
viz-beat = Бит
viz-previous-preset = Предыдущий пресет (←)
viz-random-preset = Случайный пресет
viz-next-preset = Следующий пресет (→)
viz-preset-browser = Обзор пресетов (P)
viz-leave-fullscreen = Выйти из полноэкранного режима (F)
viz-fullscreen = Полноэкранный режим (F)
viz-search-presets =
    { $count ->
        [one] Поиск по 1 пресету
        [few] Поиск по { $count } пресетам
        [many] Поиск по { $count } пресетам
       *[other] Поиск по { $count } пресета
    }
viz-no-match = Подходящих пресетов нет

# overlays
library-database = База данных медиатеки
library-database-recovered = База данных медиатеки была повреждена ({ $reason }). Она сохранена как { $file }, создана новая пустая. Добавьте папки заново и верните избранное, оценки и плейлисты из последней копии в { $backups }: Настройки › Медиатека › Ваши данные › Импорт.
overlays-connect-title = Не удаётся связаться с { $provider }
overlays-connect-attempts =
    { $count ->
        [one] 1 попытка не удалась
        [few] { $count } попытки не удались
        [many] { $count } попыток не удались
       *[other] { $count } попытки не удались
    }
overlays-retry = Повторить
overlays-edit-server = Изменить сервер
overlays-local-only = Только локальная медиатека
overlays-auth-title = Вход в { $name }
overlays-auth-rejected = Сервер отклонил эти учётные данные.
overlays-username = Имя пользователя
overlays-password = Пароль
overlays-sign-in = Войти
overlays-cancel = Отмена
overlays-switch-title = Переключение на { $name } остановит воспроизведение
overlays-switch-body = Текущая очередь будет очищена, а играющая музыка остановится.
overlays-switch = Переключить

# queue
queue-empty-meta = Пусто
queue-title = Очередь
queue-save-as-playlist = Сохранить как плейлист
queue-empty-title = Очередь пуста
queue-empty-hint = Воспроизведите альбом или добавьте треки, чтобы увидеть их здесь.
queue-group-now-playing = СЕЙЧАС ИГРАЕТ
queue-nothing-next-title = Дальше ничего нет
queue-nothing-next-hint = Добавляйте треки командами «Играть следующим» или «Добавить в очередь».
queue-group-playing-next = ИГРАЕТ СЛЕДУЮЩИМ
queue-group-added = ДОБАВЛЕНО В ОЧЕРЕДЬ
queue-group-from-album = ИЗ «{ $album }» · ОСТАЛОСЬ { $count }
queue-group-up-next = ДАЛЕЕ
queue-group-repeating = ПОВТОР
queue-save-title = Сохранить очередь как плейлист
queue-save-name = Название
queue-save-hint = Название плейлиста
queue-save-submit = Сохранить

# toolbar
toolbar-back = Назад
toolbar-forward = Вперёд
toolbar-search-short = Поиск
toolbar-search-long = Поиск альбомов, исполнителей, песен
toolbar-search-source = Поиск: { $source }

# source switcher
source-kind-local = Локальная медиатека
source-kind-subsonic = Сервер Subsonic
source-kind-soulseek = Soulseek (orfd)
source-kind-mpd = Сервер MPD
source-status-connecting = Подключение…
source-status-offline = Не в сети

# mini player
mini-nothing-playing = Ничего не играет
mini-unpin = Открепить
mini-keep-on-top = Поверх всех окон
mini-expand = Развернуть

# widgets
widgets-column-title = НАЗВАНИЕ
widgets-column-artist = ИСПОЛНИТЕЛЬ
widgets-column-album = АЛЬБОМ
widgets-column-quality = КАЧЕСТВО
quality-lossy = LOSSY
quality-cd = CD
quality-hires = HI-RES
quality-dsd = DSD
widgets-column-rating = РЕЙТИНГ

# --- tagger-.ftl ---
# Tag editor view (crates/aulos/src/views/tagger.rs)

## notices
tagger-ui-add-files-failed = Не удалось добавить файлы: { $error }
tagger-ui-add-image-failed = Не удалось добавить изображение: { $error }
tagger-image-unreadable = Не удалось прочитать { $path }: { $error }
tagger-image-too-large = Файл { $path } слишком велик для изображения (больше { $mib } МиБ).
tagger-image-unsupported = Файл не является поддерживаемым изображением.
tagger-ui-job-failed = Фоновая задача неожиданно остановилась. Попробуйте ещё раз.
tagger-ui-scan-unrecognised = AcoustID не распознал достаточно этих файлов, чтобы выбрать релиз.
tagger-ui-submitted =
    { $count ->
        [one] Отправлен 1 отпечаток.
        [few] Отправлено { $count } отпечатка.
        [many] Отправлено { $count } отпечатков.
       *[other] Отправлено { $count } отпечатка.
    }
tagger-ui-submit-partial = Отправлено: { $ok }, ошибок: { $failed }.
tagger-ui-open-mb-failed = Не удалось открыть MusicBrainz: { $error }
tagger-ui-open-page-failed = Не удалось открыть страницу: { $error }
tagger-ui-no-files-lookup = Нет файлов для поиска.
tagger-ui-no-files-release = Нет файлов, которые можно добавить как релиз.
tagger-ui-key-missing-notice = Укажите ключ приложения AcoustID в настройках, чтобы распознавать файлы по звуку.
tagger-ui-no-files-scan = Нет файлов для сканирования.
tagger-ui-no-recording-ids = Ни у одного из этих файлов нет ID записи MusicBrainz для отправки.
tagger-ui-no-changes = Нет изменений для сохранения.
tagger-ui-saved =
    { $count ->
        [one] Сохранён 1 файл.
        [few] Сохранено { $count } файла.
        [many] Сохранено { $count } файлов.
       *[other] Сохранено { $count } файла.
    }
tagger-ui-save-partial = Сохранено: { $saved }, ошибок: { $failed }.
tagger-ui-save-conflicts = Сохранено: { $saved }. Файлы, изменившиеся на диске после открытия ({ $conflicts }), не тронуты.
tagger-ui-save-stopped = Сохранение остановлено: сохранено { $saved }, не записано { $remaining }.
tagger-ui-save-altered = Сохранено, но некоторые поля записаны не так, как были введены: { $fields }.

## file dialogs
tagger-ui-filter-audio = Аудиофайлы
tagger-ui-pick-files = Добавить файлы в редактор тегов
tagger-ui-pick-folder = Добавить папку в редактор тегов
tagger-ui-filter-images = Изображения
tagger-ui-pick-image = Выберите изображение

## header
tagger-ui-scan-button = Сканирование AcoustID
tagger-ui-scan-disabled-hover = Укажите ключ приложения AcoustID в настройках, чтобы выполнять сканирование.
tagger-ui-scan-progress = Получение отпечатков: { $done } / { $total }
tagger-ui-scan-loading-release = Загрузка подходящего релиза…
tagger-ui-save-files =
    { $count ->
        [one] Сохранить 1 файл
        [few] Сохранить { $count } файла
        [many] Сохранить { $count } файлов
       *[other] Сохранить { $count } файла
    }
tagger-ui-submit-key-hover = Сохраните свой ключ API AcoustID в настройках, чтобы отправлять отпечатки.

## banners
tagger-ui-discard-banner =
    { $count ->
        [one] Отбросить несохранённые изменения? Изменения 1 файла будут потеряны.
        [few] Отбросить несохранённые изменения? Изменения { $count } файлов будут потеряны.
        [many] Отбросить несохранённые изменения? Изменения { $count } файлов будут потеряны.
       *[other] Отбросить несохранённые изменения? Изменения { $count } файла будут потеряны.
    }
tagger-ui-reload = Перечитать с диска
tagger-ui-overwrite = Перезаписать
tagger-ui-conflict-banner = Файлы, изменённые на диске после открытия, не сохранены ({ $count }). Перезапишите их или перечитайте с диска.
tagger-ui-undo-save = Отменить сохранение
tagger-ui-undo-save-hover = Записать в файлы обратно теги, которые были до последнего сохранения
tagger-ui-album-artist-mismatch =
    { $count ->
        [one] У 1 файла исполнитель альбома отличается от остальных выбранных.
        [few] У { $count } файлов исполнитель альбома отличается от остальных выбранных.
        [many] У { $count } файлов исполнитель альбома отличается от остальных выбранных.
       *[other] У { $count } файла исполнитель альбома отличается от остальных выбранных.
    }
tagger-ui-show-files = Показать файлы
tagger-ui-key-missing-banner = AcoustID нужен ключ приложения. Для сканирования и отправки отпечатков требуется бесплатный ключ приложения AcoustID. Добавьте его в настройках.
tagger-ui-user-key-missing-banner = Для отправки нужен ваш ключ API AcoustID. Добавьте свой личный ключ API AcoustID в настройках, чтобы отправлять отпечатки.
tagger-ui-scan-identified =
    { $count ->
        [one] AcoustID распознал 1 файл. Загрузка подходящего релиза…
        [few] AcoustID распознал { $count } файла. Загрузка подходящего релиза…
        [many] AcoustID распознал { $count } файлов. Загрузка подходящего релиза…
       *[other] AcoustID распознал { $count } файла. Загрузка подходящего релиза…
    }

## files panel
tagger-ui-filter-placeholder = Фильтр файлов
tagger-ui-remove-selected-tooltip = Убрать выбранные файлы из редактора
tagger-ui-clear-all-tooltip = Убрать все файлы из редактора
tagger-ui-add-files-button = Добавить файлы
tagger-ui-add-folder-button = Добавить папку
tagger-ui-no-filter-match = Нет файлов, подходящих под фильтр.
tagger-ui-unknown-album = Неизвестный альбом
tagger-ui-no-match = нет совпадений
tagger-ui-read-only-reason = Только чтение: { $reason }

## metadata
tagger-ui-meta-nothing-title = Нечего редактировать
tagger-ui-meta-nothing-hint = Добавьте файлы, чтобы увидеть и изменить их теги.
tagger-ui-col-field = ПОЛЕ
tagger-ui-col-disk = НА ДИСКЕ
tagger-ui-col-new = НОВОЕ ЗНАЧЕНИЕ
tagger-ui-edited = изменено
tagger-ui-readonly-label = только чтение
tagger-ui-no-files-selected = Файлы не выбраны
tagger-ui-add-field-toggle = Добавить поле

## cover art
tagger-ui-cover-caps = ОБЛОЖКА
tagger-ui-cover-select = Выберите один или несколько файлов, чтобы увидеть их изображения.
tagger-ui-cover-add-picture = Добавить изображение
tagger-ui-cover-fetch = Загрузить обложку
tagger-ui-cover-fetch-hint = Сначала найдите релиз, чтобы загрузить его лицевую обложку из Cover Art Archive.

## lookup
tagger-ui-lookup-caps-musicbrainz = РЕЛИЗЫ MUSICBRAINZ
tagger-ui-lookup-caps-discogs = РЕЛИЗЫ DISCOGS
tagger-ui-lookup-caps-acoustid = РЕЗУЛЬТАТ ACOUSTID
tagger-ui-lookup-cover-off = Лицевая обложка не загружается автоматически (см. настройки). Используйте «Загрузить обложку» ниже.

## acoustid card
tagger-ui-identified = Распознано { $identified } из { $total } файлов.
tagger-ui-and-more = и ещё { $count }
tagger-ui-recording-link = Запись

# Text field bar (Android)
edit-paste = Вставить
edit-select-all = Выделить всё
edit-copy = Копировать
edit-cut = Вырезать

# Browser folder access (web_fs)
web-folder-not-granted = Доступ к папке «{ $root }» не предоставлен — разрешите его в «Настройки › Медиатека»
web-folder-not-available = Файлы из «{ $root }» недоступны — выберите папку заново в «Настройки › Медиатека»
web-folder-empty = В папке нет файлов
web-file-not-in-root = { $path } не является файлом папки с музыкой
web-file-not-in-folder = «{ $file }» больше нет в «{ $root }»
web-file-not-read = Не удалось прочитать «{ $file }»: { $error }
web-file-read-failed = Не удалось прочитать файл: { $error }

# System tray icon menu
tray-show = Показать Aulos
tray-hide = Скрыть Aulos
tray-play-pause = Воспроизведение / пауза
tray-next = Следующий
tray-previous = Предыдущий
tray-stop-after = Остановить после текущей песни
tray-quit = Выйти
tagger-submission-incomplete = Отправка не завершена: часть запросов AcoustID не удалась
tagger-submission-batch-size-zero = Не удалось отправить: AcoustID отклонил запрос как слишком большой
tagger-submission-too-many-retries = Не удалось отправить: превышено число попыток

# Phone layout
sidebar-library = Медиатека
toolbar-sort = Сортировка
toolbar-view-grid = Сетка
toolbar-view-list = Список
sort-duration = Длительность
search-empty-title = Поиск по музыке
search-empty-body = Находите альбомы, исполнителей и треки в своей медиатеке.
search-no-results-title = Ничего не найдено
search-no-results-body = Нет совпадений с «{ $query }».
notification-permission-context = Разрешите уведомления, чтобы управлять воспроизведением с экрана блокировки и из шторки уведомлений.

settings-sec-packs = Пресеты визуализатора
settings-packs-note = Скачивайте наборы пресетов MilkDrop для визуализатора.
settings-packs-folder-note = Наборы устанавливаются в { $dir } и находятся вместе с вашими пресетами.
settings-kw-packs = пресеты | наборы | milkdrop | визуализатор | скачать | projectm | lactea
packs-license = Лицензия: { $license }
packs-install = Установить
packs-update = Обновить
packs-remove = Удалить
packs-installed = Установлено
packs-downloading = Загрузка…
packs-downloading-percent = Загрузка… { $percent }%
packs-unpacking = Распаковка…
packs-removing = Удаление…
packs-unavailable = На этой платформе нет папки для наборов пресетов.
packs-default-name = Набор пресетов по умолчанию
packs-toast-installed = Установлено: { $name }
packs-toast-removed = Удалено: { $name }
packs-toast-failed = Набор пресетов { $name }: ошибка: { $reason }
viz-downloading-presets = Загрузка набора пресетов…
viz-downloading-presets-percent = Загрузка набора пресетов… { $percent }%
viz-get-presets = Больше пресетов…
viz-import-presets = Импортировать пресеты…
viz-forget-presets = Забыть импортированные пресеты
viz-toast-imported = Импортировано пресетов: { $presets } · изображений: { $textures }
viz-toast-import-skipped = Пропущено файлов: { $count } — это не пресеты и не изображения, либо они слишком большие
viz-toast-import-not-saved = Импортированные файлы не будут сохранены до следующего визита: { $reason }
viz-toast-import-failed = Не удалось импортировать пресеты: { $reason }
viz-toast-forgotten = Импортированные пресеты забыты
viz-toast-forget-not-saved = Импортированные пресеты убраны на время этого сеанса, но сохранённую копию очистить не удалось: { $reason }
