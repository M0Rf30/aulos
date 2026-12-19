//! The context menus of albums, tracks, artists and genres, and what their rows do.
//!
//! Open one from a page with the builders here and `ContextMenuExt::on_context_menu` (see
//! `widgets/popup.rs`):
//! ```ignore
//! let album = album.clone();
//! row.on_context_menu(cx.entity(), move |app, _| menus::album_menu(app, &album))
//! ```
//! Every row maps to a [`MenuAction`], carried out by [`apply`]; pages can also call [`apply`]
//! directly (a "…" button, a double click).

use aulos_core::library::queue_source::QueueSource;
use aulos_core::library::{Album, Track, owned_tracks};
use aulos_core::session::{QueuePlacement, playlist_track_id};
use aulos_core::tagger::{TagAction, is_taggable};
use gpui::{Context, Window};
use web_time::{Duration, Instant};

use crate::app::AulosApp;
use crate::overlay::{Menu, MenuEntry, MenuItem, Sheet};
use crate::route::Route;
use crate::widgets::Icon;

/// UI-only state of the menus: a playlist created from a menu waits for the session to list it,
/// then receives the tracks that were meant for it.
#[derive(Default)]
pub struct State {
    pending: Option<PendingPlaylist>,
}

struct PendingPlaylist {
    name: String,
    /// Ids that existed before the playlist was created: only a new one is ours.
    known: Vec<String>,
    born: Instant,
    uris: Vec<String>,
}

/// What a menu row asks for.
pub enum MenuAction {
    PlayTracks(Vec<Track>),
    QueueTracks {
        tracks: Vec<Track>,
        next: bool,
    },
    PlayAlbum {
        artist: String,
        album: String,
    },
    QueueAlbum {
        artist: String,
        album: String,
        next: bool,
    },
    PlayArtist(String),
    PlayGenre {
        name: String,
        shuffle: bool,
    },
    QueueGenre {
        name: String,
        next: bool,
    },
    QueueArtist {
        name: String,
        next: bool,
    },
    AddToPlaylist {
        playlist: String,
        uris: Vec<String>,
    },
    /// Asks for a name, creates the playlist and adds `uris` to it.
    NewPlaylist(Vec<String>),
    Open(Route),
    /// Queues the tracks in the converter and opens it.
    Convert(Vec<Track>),
    TrackProperties(Track),
    AlbumProperties(Album),
    Tag {
        tracks: Vec<Track>,
        action: TagAction,
    },
    /// Opens every track of the artist `name` in the tag editor.
    TagArtist {
        name: String,
        action: TagAction,
    },
    ToggleStopAfter,
}

#[derive(Clone, Copy)]
enum Play {
    Now,
    Next,
    Queue,
}

/// A row that carries out `action`.
fn row(icon: Icon, label: String, action: MenuAction) -> MenuItem {
    MenuItem::new(Some(icon), label)
        .on_select(move |app, window, cx| apply(app, action, window, cx))
}

/// Play / Play next / Queue, which every menu starts with.
fn play_rows(menu: Menu, play: impl Fn(Play) -> MenuAction) -> Menu {
    menu.item(
        row(Icon::Play, aulos_core::fl!("play"), play(Play::Now))
            .key(aulos_core::fl!("menus-key-enter")),
    )
    .item(row(
        Icon::ArrowBendDownRight,
        aulos_core::fl!("queue-play-next"),
        play(Play::Next),
    ))
    .item(row(
        Icon::ListPlus,
        aulos_core::fl!("queue-add"),
        play(Play::Queue),
    ))
}

/// "Add to playlist" with its submenu: a new playlist, then the existing ones.
fn playlist_item(app: &AulosApp, uris: Vec<String>) -> MenuItem {
    let mut entries = vec![MenuEntry::Item(row(
        Icon::Plus,
        aulos_core::fl!("menus-new-playlist"),
        MenuAction::NewPlaylist(uris.clone()),
    ))];
    entries.push(MenuEntry::Separator);
    let playlists = &app.session.playlists.playlists;
    if playlists.is_empty() {
        entries.push(MenuEntry::Heading(aulos_core::fl!("menus-no-playlists")));
    }
    for playlist in playlists {
        entries.push(MenuEntry::Item(
            MenuItem::new(None, playlist.name.clone()).on_select({
                let (playlist, uris) = (playlist.id.clone(), uris.clone());
                move |app, window, cx| {
                    apply(
                        app,
                        MenuAction::AddToPlaylist { playlist, uris },
                        window,
                        cx,
                    );
                }
            }),
        ));
    }
    MenuItem::new(
        Some(Icon::Playlist),
        aulos_core::fl!("menu-add-to-playlist"),
    )
    .submenu(entries)
}

/// The "Edit tags / MusicBrainz / AcoustID" rows, when `taggable`; `tag` builds each row's action.
/// The MusicBrainz row is left out unless `lookup`.
fn tag_rows(
    menu: Menu,
    taggable: bool,
    lookup: bool,
    tag: impl Fn(TagAction) -> MenuAction,
) -> Menu {
    if !taggable {
        return menu;
    }
    let row = |icon, label: String, action| row(icon, label, tag(action));
    let menu = menu.separator().item(row(
        Icon::Tag,
        aulos_core::fl!("menu-edit-tags"),
        TagAction::Edit,
    ));
    let menu = if lookup {
        menu.item(row(
            Icon::MagnifyingGlass,
            aulos_core::fl!("menu-lookup-musicbrainz"),
            TagAction::LookUp,
        ))
    } else {
        menu
    };
    menu.item(row(
        Icon::Fingerprint,
        aulos_core::fl!("menu-scan-acoustid"),
        TagAction::AcoustId,
    ))
}

/// The tag rows of `tracks`, shown when any of them can be tagged.
fn track_tag_rows(app: &AulosApp, menu: Menu, tracks: &[Track]) -> Menu {
    let menu = tag_rows(menu, tracks.iter().any(is_taggable), true, |action| {
        MenuAction::Tag {
            tracks: tracks.to_vec(),
            action,
        }
    });
    // The converter reads files from disk, and is an experimental page.
    if app.session.config.config.experimental_converter && tracks.iter().any(is_taggable) {
        menu.item(row(
            Icon::ArrowsLeftRight,
            aulos_core::fl!("convert"),
            MenuAction::Convert(tracks.iter().filter(|t| is_taggable(t)).cloned().collect()),
        ))
    } else {
        menu
    }
}

/// The menu of an album: play, queue, playlists, artist, properties, tags.
pub fn album_menu(app: &AulosApp, album: &Album) -> Menu {
    let (artist, name) = (album.artist.clone(), album.name.clone());
    let uris = album.tracks.iter().map(|t| playlist_track_id(t)).collect();
    let tracks = owned_tracks(&album.tracks);
    let menu = play_rows(Menu::new(), |play| match play {
        Play::Now => MenuAction::PlayAlbum {
            artist: artist.clone(),
            album: name.clone(),
        },
        Play::Next | Play::Queue => MenuAction::QueueAlbum {
            artist: artist.clone(),
            album: name.clone(),
            next: matches!(play, Play::Next),
        },
    })
    .item(playlist_item(app, uris))
    .separator()
    .item(row(
        Icon::Microphone,
        aulos_core::fl!("menu-go-to-artist"),
        MenuAction::Open(Route::Artist(album.artist.clone())),
    ))
    .item(
        row(
            Icon::Info,
            aulos_core::fl!("album-properties"),
            MenuAction::AlbumProperties(album.clone()),
        )
        .key("Alt ↵"),
    );
    track_tag_rows(app, menu, &tracks)
}

/// The menu of a track. `stop_after` is `Some(armed)` for the playing track's menu.
pub fn track_menu(app: &AulosApp, track: &Track, stop_after: Option<bool>) -> Menu {
    let one = || vec![track.clone()];
    let menu = play_rows(Menu::new(), |play| match play {
        Play::Now => MenuAction::PlayTracks(one()),
        Play::Next | Play::Queue => MenuAction::QueueTracks {
            tracks: one(),
            next: matches!(play, Play::Next),
        },
    })
    .item(playlist_item(app, vec![playlist_track_id(track)]))
    .separator();
    let menu = match stop_after {
        Some(armed) => menu.item(row(
            if armed {
                Icon::CheckCircle
            } else {
                Icon::StopCircle
            },
            aulos_core::fl!("menu-stop-after"),
            MenuAction::ToggleStopAfter,
        )),
        None => menu,
    };
    let menu = menu
        .item(row(
            Icon::Microphone,
            aulos_core::fl!("menu-go-to-artist"),
            MenuAction::Open(Route::Artist(track.grouping_artist().to_owned())),
        ))
        .item(
            row(
                Icon::Info,
                aulos_core::fl!("properties"),
                MenuAction::TrackProperties(track.clone()),
            )
            .key("Alt ↵"),
        );
    track_tag_rows(app, menu, &one())
}

/// The menu of an artist: play, queue, go to artist, tags (all its local tracks).
pub fn artist_menu(app: &AulosApp, name: &str) -> Menu {
    let n = || name.to_owned();
    let menu = play_rows(Menu::new(), |play| match play {
        Play::Now => MenuAction::PlayArtist(n()),
        Play::Next | Play::Queue => MenuAction::QueueArtist {
            name: n(),
            next: matches!(play, Play::Next),
        },
    })
    .separator()
    .item(row(
        Icon::Microphone,
        aulos_core::fl!("menu-go-to-artist"),
        MenuAction::Open(Route::Artist(n())),
    ));
    // The tracks are gathered when a row is picked, not every time the menu opens.
    let library = &app.session.library;
    let artist = library.find_artist(name).map(|i| &library.artists[i]);
    let taggable = artist.is_some_and(|artist| {
        artist
            .albums
            .iter()
            .flat_map(|album| album.tracks.iter())
            .any(|t| is_taggable(t))
    });
    // A MusicBrainz lookup matches one release, so it only makes sense for a single album.
    let lookup = artist.is_some_and(|artist| artist.album_count() == 1);
    tag_rows(menu, taggable, lookup, |action| MenuAction::TagArtist {
        name: n(),
        action,
    })
}

/// The menu of a genre.
pub fn genre_menu(name: &str) -> Menu {
    let n = || name.to_owned();
    play_rows(Menu::new(), |play| match play {
        Play::Now => MenuAction::PlayGenre {
            name: n(),
            shuffle: false,
        },
        Play::Next | Play::Queue => MenuAction::QueueGenre {
            name: n(),
            next: matches!(play, Play::Next),
        },
    })
    .item(row(
        Icon::Shuffle,
        aulos_core::fl!("shuffle"),
        MenuAction::PlayGenre {
            name: n(),
            shuffle: true,
        },
    ))
    .separator()
    .item(row(
        Icon::Shapes,
        aulos_core::fl!("menus-go-to-genre"),
        MenuAction::Open(Route::Genre(n())),
    ))
}

fn placement(next: bool) -> QueuePlacement {
    if next {
        QueuePlacement::Next
    } else {
        QueuePlacement::End
    }
}

/// Carries out a menu row.
pub fn apply(
    app: &mut AulosApp,
    action: MenuAction,
    window: &mut Window,
    cx: &mut Context<AulosApp>,
) {
    match action {
        MenuAction::ToggleStopAfter => {
            let effect = app.session.toggle_stop_after();
            app.run(effect, cx);
        }
        MenuAction::PlayTracks(tracks) => {
            let update = app.session.play_tracks(tracks, 0);
            app.run(update, cx);
        }
        MenuAction::QueueTracks { tracks, next } => {
            let update = app.session.queue_tracks(tracks, placement(next));
            app.run(update, cx);
        }
        MenuAction::PlayAlbum { artist, album } => {
            match app.session.library.find_album(&artist, &album) {
                Some(index) => {
                    let update = app.session.play_album(index, 0);
                    app.run(update, cx);
                }
                None => app.toast_error(
                    aulos_core::fl!("menus-album-not-in-library", album = album.as_str()),
                    cx,
                ),
            }
        }
        MenuAction::QueueAlbum {
            artist,
            album,
            next,
        } => match app.session.library.find_album(&artist, &album) {
            Some(index) => {
                let source = QueueSource::Album {
                    album: index,
                    track: None,
                };
                let update = app.session.queue_from(source, next);
                app.run(update, cx);
            }
            None => app.toast_error(
                aulos_core::fl!("menus-album-not-in-library", album = album.as_str()),
                cx,
            ),
        },
        MenuAction::PlayArtist(name) => {
            let tracks = artist_tracks(app, &name);
            if tracks.is_empty() {
                app.toast_error(
                    aulos_core::fl!("menus-no-tracks-for", name = name.as_str()),
                    cx,
                );
            } else {
                let update = app.session.play_tracks(tracks, 0);
                app.run(update, cx);
            }
        }
        MenuAction::PlayGenre { name, shuffle } => {
            let tracks = app.session.library.tracks_in_genre(&name);
            if tracks.is_empty() {
                app.toast_error(
                    aulos_core::fl!("menus-no-tracks-for", name = name.as_str()),
                    cx,
                );
            } else if shuffle {
                super::home::play_shuffled(app, tracks, cx);
            } else {
                let update = app.session.play_tracks(tracks, 0);
                app.run(update, cx);
            }
        }
        MenuAction::QueueGenre { name, next } => {
            let tracks = app.session.library.tracks_in_genre(&name);
            if tracks.is_empty() {
                app.toast_error(
                    aulos_core::fl!("menus-no-tracks-for", name = name.as_str()),
                    cx,
                );
            } else {
                let update = app.session.queue_tracks(tracks, placement(next));
                app.run(update, cx);
            }
        }
        MenuAction::QueueArtist { name, next } => {
            let tracks = artist_tracks(app, &name);
            if tracks.is_empty() {
                app.toast_error(
                    aulos_core::fl!("menus-no-tracks-for", name = name.as_str()),
                    cx,
                );
            } else {
                let update = app.session.queue_tracks(tracks, placement(next));
                app.run(update, cx);
            }
        }
        MenuAction::AddToPlaylist { playlist, uris } => {
            for uri in uris {
                let effect = app.session.add_to_playlist(playlist.clone(), uri);
                app.run(effect, cx);
            }
        }
        MenuAction::NewPlaylist(uris) => app.prompt(
            aulos_core::fl!("menus-new-playlist-title"),
            aulos_core::fl!("menus-prompt-name"),
            aulos_core::fl!("menus-prompt-name-hint"),
            aulos_core::fl!("menus-prompt-create"),
            move |app, name, _, cx| save_as_playlist(app, name, uris, cx),
            window,
            cx,
        ),
        MenuAction::Open(route) => app.navigate(route, cx),
        MenuAction::TrackProperties(track) => {
            let effect = app.session.open_track_properties(track);
            app.run(effect, cx);
            app.open_sheet(Sheet::Properties, cx);
        }
        MenuAction::AlbumProperties(album) => {
            let effect = app.session.open_album_properties(album);
            app.run(effect, cx);
            app.open_sheet(Sheet::Properties, cx);
        }
        MenuAction::Convert(tracks) => super::converter::open_tracks(app, &tracks, cx),
        MenuAction::Tag { tracks, action } => super::tagger::open_tracks(app, &tracks, action, cx),
        MenuAction::TagArtist { name, action } => {
            let tracks = artist_tracks(app, &name);
            super::tagger::open_tracks(app, &tracks, action, cx);
        }
    }
}

/// Every track of the artist `name`.
fn artist_tracks(app: &AulosApp, name: &str) -> Vec<Track> {
    app.session.library.artist_tracks(name)
}

/// Creates the playlist `name`, and puts `uris` in it once the session lists it.
pub fn save_as_playlist(
    app: &mut AulosApp,
    name: String,
    uris: Vec<String>,
    cx: &mut Context<AulosApp>,
) {
    let known = app
        .session
        .playlists
        .playlists
        .iter()
        .map(|playlist| playlist.id.clone())
        .collect();
    let effect = app.session.create_playlist(name.clone());
    app.views.menus.pending = Some(PendingPlaylist {
        name,
        known,
        born: Instant::now(),
        uris,
    });
    app.run(effect, cx);
}

/// Adds the tracks of a playlist created by [`save_as_playlist`] once it exists. Called after
/// every batch of session events.
pub fn resolve_pending(app: &mut AulosApp, cx: &mut Context<AulosApp>) {
    let Some(pending) = app.views.menus.pending.as_ref() else {
        return;
    };
    let Some(id) = app
        .session
        .playlists
        .playlists
        .iter()
        .find(|playlist| playlist.name == pending.name && !pending.known.contains(&playlist.id))
        .map(|playlist| playlist.id.clone())
    else {
        // Creation failed or is slow: stop waiting after a while.
        if pending.born.elapsed() > Duration::from_secs(10) {
            app.views.menus.pending = None;
        }
        return;
    };
    let Some(pending) = app.views.menus.pending.take() else {
        return;
    };
    for uri in pending.uris {
        let effect = app.session.add_to_playlist(id.clone(), uri);
        app.run(effect, cx);
    }
}
