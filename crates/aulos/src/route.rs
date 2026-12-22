//! Where the user is: the routes of the app and the back/forward history over them.
//!
//! The visualizer is not a route: it is a full-window mode on top of
//! whatever page is open (`AulosApp::visualizer_open`), so leaving it lands where the user was.

use crate::widgets::Icon;

/// A page of the app. Detail routes carry what they show (an album key, an artist name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Albums,
    /// One album, by its library key (`artist\u{1f}album`, see `Library::album_key`).
    Album(String),
    Artists,
    Artist(String),
    Songs,
    Genres,
    Genre(String),
    Folders,
    Playlists,
    Podcasts,
    Radio,
    Tagger,
    Converter,
    Settings,
    /// The phone layout's search destination (the desktop searches from the toolbar).
    Search,
}

impl Route {
    /// The sidebar entry a route belongs to: detail routes root at their list.
    pub fn root(&self) -> Self {
        match self {
            Self::Album(_) => Self::Albums,
            Self::Artist(_) => Self::Artists,
            Self::Genre(_) => Self::Genres,
            other => other.clone(),
        }
    }

    /// Whether this is a detail page (shown under its list's sidebar entry).
    pub fn is_detail(&self) -> bool {
        self.root() != *self
    }

    /// The persisted name (`Config::last_view`, `Config::startup_page`). Detail routes
    /// persist as their list.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Albums | Self::Album(_) => "albums",
            Self::Artists | Self::Artist(_) => "artists",
            Self::Songs => "songs",
            Self::Genres | Self::Genre(_) => "genres",
            Self::Folders => "folders",
            Self::Playlists => "playlists",
            Self::Podcasts => "podcasts",
            Self::Radio => "radio",
            Self::Tagger => "tagger",
            Self::Converter => "convert",
            Self::Settings => "settings",
            Self::Search => "search",
        }
    }

    /// The inverse of [`key`](Self::key) for list routes.
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key.trim() {
            "home" => Self::Home,
            "albums" => Self::Albums,
            "artists" => Self::Artists,
            "songs" => Self::Songs,
            "genres" => Self::Genres,
            "folders" => Self::Folders,
            "playlists" | "smart_playlists" => Self::Playlists,
            "podcasts" => Self::Podcasts,
            "radio" => Self::Radio,
            "tagger" => Self::Tagger,
            "convert" => Self::Converter,
            "settings" => Self::Settings,
            "search" => Self::Search,
            _ => return None,
        })
    }

    /// The route to open on start: `startup_page`, with `"last"` meaning `last_view`. The
    /// converter is only a place to start while `converter` (the experimental switch) is on;
    /// Search is never one, its query is gone.
    pub fn startup(startup_page: &str, last_view: &str, converter: bool) -> Self {
        let key = if startup_page.trim() == "last" {
            last_view
        } else {
            startup_page
        };
        match Self::from_key(key) {
            Some(Self::Converter) if !converter => Self::Home,
            Some(Self::Tagger | Self::Converter) if !crate::host::FILE_TOOLS => Self::Home,
            Some(Self::Search) | None => Self::Home,
            Some(route) => route,
        }
    }

    /// The sidebar label (fluent).
    pub fn label(&self) -> String {
        match self.root() {
            Self::Home => aulos_core::fl!("sidebar-home"),
            Self::Albums => aulos_core::fl!("sidebar-albums"),
            Self::Artists => aulos_core::fl!("sidebar-artists"),
            Self::Songs => aulos_core::fl!("sidebar-songs"),
            Self::Genres => aulos_core::fl!("sidebar-genres"),
            Self::Folders => aulos_core::fl!("sidebar-folders"),
            Self::Playlists => aulos_core::fl!("sidebar-playlists"),
            Self::Podcasts => aulos_core::fl!("sidebar-podcasts"),
            Self::Radio => aulos_core::fl!("sidebar-radio"),
            Self::Tagger => aulos_core::fl!("sidebar-tag-editor"),
            Self::Converter => aulos_core::fl!("sidebar-converter"),
            Self::Settings => aulos_core::fl!("sidebar-settings"),
            Self::Search => aulos_core::fl!("search"),
            Self::Album(_) | Self::Artist(_) | Self::Genre(_) => unreachable!("root() resolves"),
        }
    }

    pub fn icon(&self) -> Icon {
        match self.root() {
            Self::Home => Icon::House,
            Self::Albums => Icon::VinylRecord,
            Self::Artists => Icon::Microphone,
            Self::Songs => Icon::MusicNotes,
            Self::Genres => Icon::Shapes,
            Self::Folders => Icon::FolderSimple,
            Self::Playlists => Icon::Playlist,
            Self::Podcasts => Icon::MicrophoneStage,
            Self::Radio => Icon::Radio,
            Self::Tagger => Icon::Tag,
            Self::Converter => Icon::ArrowsLeftRight,
            Self::Settings => Icon::GearSix,
            Self::Search => Icon::MagnifyingGlass,
            Self::Album(_) | Self::Artist(_) | Self::Genre(_) => unreachable!("root() resolves"),
        }
    }

    /// The digit shortcut that jumps here (1-8), for the sidebar's key hints.
    pub fn digit(&self) -> Option<u8> {
        Some(match self {
            Self::Home => 1,
            Self::Albums => 2,
            Self::Artists => 3,
            Self::Songs => 4,
            Self::Genres => 5,
            Self::Folders => 6,
            Self::Playlists => 7,
            Self::Podcasts => 8,
            _ => return None,
        })
    }

    /// The route for the digit shortcut `n` (1-8).
    pub fn from_digit(n: u8) -> Option<Self> {
        [
            Self::Home,
            Self::Albums,
            Self::Artists,
            Self::Songs,
            Self::Genres,
            Self::Folders,
            Self::Playlists,
            Self::Podcasts,
        ]
        .get(usize::from(n).checked_sub(1)?)
        .cloned()
    }
}

/// The sidebar's library group, in order.
pub const LIBRARY: [Route; 7] = [
    Route::Home,
    Route::Albums,
    Route::Artists,
    Route::Songs,
    Route::Genres,
    Route::Folders,
    Route::Playlists,
];

/// The pages behind the phone layout's Library tab, as the chips of its hub.
pub const LIBRARY_HUB: [Route; 5] = [
    Route::Albums,
    Route::Artists,
    Route::Songs,
    Route::Genres,
    Route::Folders,
];

impl Route {
    /// The phone layout's tab bar destination this route belongs to (Home, Library, Search,
    /// Playlists); `None` for pages reached from the overflow menu.
    pub fn tab(&self) -> Option<Tab> {
        match self.root() {
            Self::Home => Some(Tab::Home),
            Self::Albums | Self::Artists | Self::Songs | Self::Genres | Self::Folders => {
                Some(Tab::Library)
            }
            Self::Search => Some(Tab::Search),
            Self::Playlists => Some(Tab::Playlists),
            _ => None,
        }
    }
}

/// A destination of the phone layout's tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Library,
    Search,
    Playlists,
}

/// The sidebar's listen group, in order.
pub const LISTEN: [Route; 2] = [Route::Podcasts, Route::Radio];

/// Pages visited, with a cursor for back/forward.
#[derive(Clone, Debug)]
pub struct History {
    stack: Vec<Route>,
    at: usize,
}

impl History {
    pub fn new(start: Route) -> Self {
        Self {
            stack: vec![start],
            at: 0,
        }
    }

    pub fn current(&self) -> &Route {
        &self.stack[self.at]
    }

    /// Visits `route`: forward history is dropped. Returns false (and changes nothing)
    /// when `route` is already the current page.
    pub fn push(&mut self, route: Route) -> bool {
        if self.current() == &route {
            return false;
        }
        self.stack.truncate(self.at + 1);
        self.stack.push(route);
        self.at += 1;
        true
    }

    /// Makes `route` the current page without adding a step (a Library chip switch).
    pub fn replace(&mut self, route: Route) {
        self.stack[self.at] = route;
    }

    pub fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.at + 1 < self.stack.len()
    }

    /// Steps back; the route now current.
    pub fn back(&mut self) -> Option<&Route> {
        self.can_go_back().then(|| {
            self.at -= 1;
            self.current()
        })
    }

    /// Steps forward; the route now current.
    pub fn forward(&mut self) -> Option<&Route> {
        self.can_go_forward().then(|| {
            self.at += 1;
            self.current()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_dedupes_and_drops_forward_history() {
        let mut h = History::new(Route::Home);
        assert!(!h.push(Route::Home));
        assert!(h.push(Route::Albums));
        assert!(h.push(Route::Songs));
        assert_eq!(h.back(), Some(&Route::Albums));
        assert!(h.can_go_forward());
        assert!(h.push(Route::Radio));
        assert!(!h.can_go_forward(), "a new visit drops the forward pages");
        assert_eq!(h.back(), Some(&Route::Albums));
        assert_eq!(h.back(), Some(&Route::Home));
        assert_eq!(h.back(), None);
        assert_eq!(h.forward(), Some(&Route::Albums));
    }

    #[test]
    fn detail_routes_persist_as_their_list() {
        assert_eq!(Route::Album("a".into()).key(), "albums");
        assert_eq!(Route::Artist("a".into()).root(), Route::Artists);
        assert!(Route::Genre("g".into()).is_detail());
        assert!(!Route::Genres.is_detail());
    }

    #[test]
    fn keys_round_trip_and_startup_follows_last_view() {
        for route in LIBRARY.iter().chain(&LISTEN) {
            assert_eq!(Route::from_key(route.key()).as_ref(), Some(route));
        }
        assert_eq!(Route::startup("last", "songs", false), Route::Songs);
        assert_eq!(Route::startup("radio", "songs", false), Route::Radio);
        assert_eq!(Route::startup("bogus", "songs", false), Route::Home);
        assert_eq!(Route::startup("last", "bogus", false), Route::Home);
    }

    #[test]
    fn the_converter_only_starts_with_its_switch_on() {
        assert_eq!(Route::startup("last", "convert", false), Route::Home);
        assert_eq!(Route::startup("convert", "songs", false), Route::Home);
        assert_eq!(Route::startup("last", "convert", true), Route::Converter);
        // The search page starts empty: it is no place to resume.
        assert_eq!(Route::startup("last", "search", true), Route::Home);
    }

    #[test]
    fn digits_match_the_sidebar_order() {
        for (i, route) in LIBRARY.iter().chain(&LISTEN[..1]).enumerate() {
            assert_eq!(route.digit(), Some(i as u8 + 1));
            assert_eq!(Route::from_digit(i as u8 + 1).as_ref(), Some(route));
        }
        assert_eq!(Route::from_digit(0), None);
        assert_eq!(Route::from_digit(9), None);
    }
}
