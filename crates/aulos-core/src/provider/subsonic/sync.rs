// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Reading the server's catalogue: pages of albums, with the albums that did
//! not change since the last sync reused instead of fetched again.

use super::{
    ALBUM_FETCH_CONCURRENCY, MAX_LIST_PAGES, SubsonicProvider, classify, is_auth_rejection,
    release_type_tag,
};
use crate::library::{Album, CoverSource, Track};
use crate::provider::ProviderError;
use opensubsonic::data::{AlbumId3, AlbumWithSongsId3};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// One page of the album listing.
#[derive(Debug, Default)]
pub struct AlbumPage {
    /// The page's albums, in server order.
    pub albums: Vec<Arc<Album>>,
    /// Whether the server may have more pages.
    pub has_more: bool,
    /// Albums of this page that could not be read and are missing from
    /// `albums` (the first error was logged). A caller that prunes what the
    /// server no longer lists must not prune after a page with skips: the
    /// albums are still there, only unreachable right now.
    pub skipped: usize,
}

/// Albums of the cached library that a sync may reuse as they are, so only
/// new and changed albums cost a `getAlbum` request.
///
/// An album counts as unchanged when the server's listing entry has the
/// cached album's artist and name, song count and total length. A tag edit
/// that alters none of those (a retitled song, say) is therefore picked up
/// only when the album is fetched in full, which a removed and re-added
/// source does.
#[derive(Default)]
pub struct KnownAlbums {
    albums: Mutex<HashMap<(String, String), Arc<Album>>>,
    /// Ids of the songs the server has starred right now: the cached stars
    /// of a reused album are refreshed from it.
    starred: HashSet<String>,
}

impl KnownAlbums {
    /// Reuse nothing: every album is fetched.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    fn new(cached: &[Arc<Album>], starred: HashSet<String>) -> Self {
        let mut albums: HashMap<(String, String), Arc<Album>> = HashMap::new();
        let mut ambiguous: HashSet<(String, String)> = HashSet::new();
        for album in cached {
            let key = (album.artist.clone(), album.name.clone());
            if albums.insert(key.clone(), Arc::clone(album)).is_some() {
                ambiguous.insert(key);
            }
        }
        // Same-named albums of one artist (editions) cannot be told apart
        // from the listing entry alone.
        for key in ambiguous {
            albums.remove(&key);
        }
        Self {
            albums: Mutex::new(albums),
            starred,
        }
    }

    /// The cached album that `stub` describes, if it is unchanged. Each
    /// cached album is handed out once.
    fn take(&self, stub: &AlbumId3) -> Option<Arc<Album>> {
        let key = (stub.artist.clone()?, stub.name.clone());
        let mut albums = self.albums.lock();
        let cached = albums.get(&key)?;
        let secs: u64 = cached.tracks.iter().map(|t| t.duration.as_secs()).sum();
        let unchanged = i64::try_from(cached.tracks.len()).ok() == stub.song_count
            && i64::try_from(secs).ok() == stub.duration;
        if !unchanged {
            return None;
        }
        let mut album = albums.remove(&key)?;
        drop(albums);
        let stale = |t: &Arc<Track>| {
            t.is_favorite != t.path.to_str().is_some_and(|id| self.starred.contains(id))
        };
        if album.tracks.iter().any(stale) {
            let album = Arc::make_mut(&mut album);
            for track in album.tracks.iter_mut().filter(|t| stale(t)) {
                let track = Arc::make_mut(track);
                track.is_favorite = !track.is_favorite;
            }
        }
        Some(album)
    }
}

/// Whether retrying `error` may help: the request did not get a verdict from
/// the server (no connection, timeout) or the server is overloaded.
fn is_transient(error: &opensubsonic::Error) -> bool {
    match error {
        opensubsonic::Error::Http(e) => e
            .status()
            .is_none_or(|s| s.is_server_error() || matches!(s.as_u16(), 408 | 429)),
        _ => false,
    }
}

impl SubsonicProvider {
    /// The cached albums a sync may reuse (see [`KnownAlbums`]). Without the
    /// server's current stars nothing is reused: a stale star would be shown
    /// as the truth.
    pub async fn known_albums(&self, cached: &[Arc<Album>]) -> KnownAlbums {
        if cached.is_empty() {
            return KnownAlbums::none();
        }
        match self.client.get_starred2(None).await {
            Ok(starred) => KnownAlbums::new(
                cached,
                starred.song.into_iter().map(|song| song.id).collect(),
            ),
            Err(e) => {
                tracing::warn!("Subsonic getStarred2 failed, syncing in full: {e}");
                KnownAlbums::none()
            }
        }
    }

    /// One page of albums with their songs: up to `page_size` listing
    /// entries from `getAlbumList2`, each either reused from `known` or read
    /// with `getAlbum` (concurrently, in server order). The building block of
    /// the incremental library load.
    ///
    /// An album that cannot be read is skipped and counted in
    /// [`AlbumPage::skipped`]; the page fails only when the server rejects the
    /// credentials or when every album that needed fetching failed.
    pub async fn browse_albums_page(
        &self,
        offset: i32,
        page_size: i32,
        known: &KnownAlbums,
    ) -> Result<AlbumPage, ProviderError> {
        let stubs = self.fetch_album_list(page_size, offset).await?;
        let has_more = stubs.len() >= usize::try_from(page_size).unwrap_or(usize::MAX);

        let mut slots: Vec<Option<Arc<Album>>> = stubs
            .iter()
            .map(|stub| {
                let mut album = known.take(stub)?;
                if album.cover_source.is_none() {
                    Arc::make_mut(&mut album).cover_source =
                        self.cover_source_from_id(&stub.cover_art);
                }
                Some(album)
            })
            .collect();
        let missing: Vec<usize> = (0..slots.len()).filter(|&i| slots[i].is_none()).collect();
        let fetched = self
            .fetch_album_details(missing.iter().map(|&i| stubs[i].id.clone()).collect())
            .await;

        let mut skipped = 0;
        let mut first_error = None;
        for (&slot, result) in missing.iter().zip(fetched) {
            match result {
                Ok(detail) => slots[slot] = Some(Arc::new(self.album_from_detail(&detail))),
                Err(e @ ProviderError::Unauthorized(_)) => return Err(e),
                Err(e) => {
                    skipped += 1;
                    tracing::warn!("Subsonic album '{}' skipped: {e}", stubs[slot].name);
                    first_error.get_or_insert(e);
                }
            }
        }
        if let Some(e) = first_error
            && skipped == missing.len()
            && slots.iter().all(Option::is_none)
        {
            return Err(e);
        }
        Ok(AlbumPage {
            albums: slots.into_iter().flatten().collect(),
            has_more,
            skipped,
        })
    }

    /// Every album, page by page.
    async fn all_albums(&self) -> Result<Vec<Arc<Album>>, ProviderError> {
        const PAGE_SIZE: i32 = 500;
        let known = KnownAlbums::none();
        let mut albums = Vec::new();
        let mut offset = 0;
        let mut skipped = 0;
        for _ in 0..MAX_LIST_PAGES {
            let page = self.browse_albums_page(offset, PAGE_SIZE, &known).await?;
            let more = page.has_more;
            offset += PAGE_SIZE;
            skipped += page.skipped;
            albums.extend(page.albums);
            if !more {
                break;
            }
        }
        if skipped > 0 {
            tracing::warn!("Subsonic listing is missing {skipped} album(s) that could not be read");
        }
        Ok(albums)
    }

    pub(super) async fn albums(&self) -> Result<Vec<Album>, ProviderError> {
        let mut albums: Vec<Album> = self
            .all_albums()
            .await?
            .into_iter()
            .map(Arc::unwrap_or_clone)
            .collect();
        albums.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(albums)
    }

    /// Every artist with their albums, from the albums themselves: the
    /// artist and album views cannot disagree, and no request per artist is
    /// needed.
    pub(super) async fn artists(&self) -> Result<Vec<crate::library::Artist>, ProviderError> {
        let mut by_artist: HashMap<String, Vec<Arc<Album>>> = HashMap::new();
        for album in self.all_albums().await? {
            by_artist
                .entry(album.artist.clone())
                .or_default()
                .push(album);
        }
        let mut artists: Vec<crate::library::Artist> = by_artist
            .into_iter()
            .map(|(name, mut albums)| {
                albums.sort_by_key(|a| a.year);
                crate::library::Artist::new(name, albums)
            })
            .collect();
        artists.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(artists)
    }

    /// Every track of every album.
    pub(super) async fn tracks(&self) -> Result<Vec<Track>, ProviderError> {
        let mut tracks: Vec<Track> = self
            .all_albums()
            .await?
            .iter()
            .flat_map(|album| album.tracks.iter().map(|t| Track::clone(t)))
            .collect();
        tracks.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(tracks)
    }

    /// The library model of a `getAlbum` response.
    fn album_from_detail(&self, detail: &AlbumWithSongsId3) -> Album {
        let release_type = release_type_tag(detail);
        let mut tracks: Vec<Track> = detail
            .song
            .iter()
            .map(|s| {
                let mut track = self.child_to_track(s);
                track.release_type.clone_from(&release_type);
                track
            })
            .collect();
        Track::sort_by_disc_and_track(&mut tracks);

        let cover_source = self.cover_source_from_id(&detail.cover_art);
        let mut album = Album::from_tracks(detail.name.clone(), tracks, cover_source);
        // The album's own artist is more reliable than the first track's.
        if let Some(artist) = &detail.artist {
            album.artist.clone_from(artist);
        }
        album.year = crate::provider::non_negative(detail.year.unwrap_or(0));
        album.refresh_derived();
        album
    }

    /// `getAlbum` (songs included) for each of `ids`, in order. `buffered`
    /// keeps the server's order while overlapping the round trips (one
    /// serial request per album made a first sync cost hundreds of RTTs).
    async fn fetch_album_details(
        &self,
        ids: Vec<String>,
    ) -> Vec<Result<AlbumWithSongsId3, ProviderError>> {
        use futures::StreamExt;
        futures::stream::iter(ids)
            .map(|id| async move { self.fetch_album(&id).await })
            .buffered(ALBUM_FETCH_CONCURRENCY)
            .collect()
            .await
    }

    /// `getAlbum` for one album, retried once when the failure looks
    /// transient.
    async fn fetch_album(&self, id: &str) -> Result<AlbumWithSongsId3, ProviderError> {
        let mut attempt = 0;
        loop {
            match self.client.get_album(id).await {
                Ok(album) => return Ok(album),
                Err(e) if attempt == 0 && is_transient(&e) && !is_auth_rejection(&e) => {
                    attempt += 1;
                    crate::task::sleep(Duration::from_millis(400)).await;
                }
                Err(e) => {
                    return Err(classify(
                        &self.config.url,
                        "getAlbum",
                        &e,
                        ProviderError::Io,
                    ));
                }
            }
        }
    }

    /// The server's library-change marker (`getIndexes` `lastModified`,
    /// the last scan time on Navidrome and OpenSubsonic servers); `None`
    /// when the server does not report one or the request fails.
    pub async fn library_marker(&self) -> Option<i64> {
        self.client
            .get_indexes(None, None)
            .await
            .ok()
            .and_then(|indexes| indexes.last_modified)
    }

    /// Build a `CoverSource` from a Subsonic cover art ID.
    pub(super) fn cover_source_from_id(&self, cover_id: &Option<String>) -> Option<CoverSource> {
        cover_id.as_ref().and_then(|id| {
            self.client
                .cover_art_url(id, Some(300))
                .ok()
                .map(|url| CoverSource::Url(url.to_string()))
        })
    }

    /// A page of album stubs from `getAlbumList2`.
    async fn fetch_album_list(
        &self,
        page_size: i32,
        offset: i32,
    ) -> Result<Vec<AlbumId3>, ProviderError> {
        self.client
            .get_album_list2(
                opensubsonic::AlbumListType::AlphabeticalByName,
                &opensubsonic::AlbumListOptions::new()
                    .size(page_size)
                    .offset(offset),
            )
            .await
            .map_err(self.err("getAlbumList2"))
    }

    /// Asks the server to rescan its music folders (`startScan`). Reading the
    /// catalogue never does this by itself: a scan is heavy on the server and
    /// needs rights a plain user may not have, so it is its own action.
    ///
    /// # Errors
    /// The server's refusal, e.g. for a user who is not an administrator.
    pub async fn start_scan(&self) -> Result<(), ProviderError> {
        self.client
            .start_scan()
            .await
            .map(|status| tracing::info!("Subsonic library scan requested ({status:?})"))
            .map_err(self.err("startScan"))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::provider::subsonic::SubsonicConfig;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn ok(payload: &str) -> String {
        format!(r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1",{payload}}}}}"#)
    }

    const BROKEN: &str = r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Album not found"}}}"#;

    /// A catalogue of three one-song albums. `broken` ids answer `getAlbum`
    /// with an API error; the number of `getAlbum` requests is counted.
    async fn catalogue(broken: &'static [&'static str]) -> (SubsonicProvider, Arc<AtomicUsize>) {
        let listing = ok(r#""albumList2":{"album":[
              {"id":"a1","name":"One","artist":"X","songCount":1,"duration":100},
              {"id":"a2","name":"Two","artist":"X","songCount":1,"duration":200},
              {"id":"a3","name":"Three","artist":"Y","songCount":1,"duration":300}]}"#);
        let fetched = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&fetched);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let listing = listing.clone();
                let counter = Arc::clone(&counter);
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let line = request.lines().next().unwrap_or_default().to_owned();
                    let body = if line.contains("getAlbumList2") {
                        // One page only: later offsets are empty.
                        if line.contains("offset=0") {
                            listing
                        } else {
                            ok(r#""albumList2":{}"#)
                        }
                    } else if line.contains("getAlbum") {
                        counter.fetch_add(1, Ordering::SeqCst);
                        let id = line
                            .split("id=")
                            .nth(1)
                            .and_then(|s| s.split(['&', ' ']).next())
                            .unwrap_or_default()
                            .to_owned();
                        if broken.contains(&id.as_str()) {
                            BROKEN.to_owned()
                        } else {
                            ok(&format!(
                                r#""album":{{"id":"{id}","name":"N{id}","artist":"X","songCount":1,
                                   "duration":100,"song":[{{"id":"s{id}","title":"T{id}",
                                   "isDir":false,"duration":100}}]}}"#
                            ))
                        }
                    } else {
                        ok(r#""starred2":{}"#)
                    };
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                });
            }
        });
        let provider = SubsonicProvider::new(SubsonicConfig {
            id: "sub".into(),
            url: format!("http://{addr}"),
            username: "u".into(),
            password: "p".into(),
            ..SubsonicConfig::default()
        })
        .expect("provider");
        (provider, fetched)
    }

    #[tokio::test]
    async fn one_unreadable_album_does_not_lose_the_page() {
        let (provider, _) = catalogue(&["a2"]).await;
        let page = provider
            .browse_albums_page(0, 500, &KnownAlbums::none())
            .await
            .expect("page");
        assert_eq!(page.albums.len(), 2);
        assert_eq!(page.skipped, 1, "the caller must not prune after this");
    }

    #[tokio::test]
    async fn a_page_where_every_album_fails_is_an_error() {
        let (provider, _) = catalogue(&["a1", "a2", "a3"]).await;
        let result = provider
            .browse_albums_page(0, 500, &KnownAlbums::none())
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn unchanged_albums_are_reused_and_only_the_rest_is_fetched() {
        let (provider, fetched) = catalogue(&[]).await;
        let first = provider
            .browse_albums_page(0, 500, &KnownAlbums::none())
            .await
            .expect("first sync");
        assert_eq!(first.albums.len(), 3);
        assert_eq!(fetched.swap(0, Ordering::SeqCst), 3);

        // The fake songs are 100 s each, so a listing of "One" (100 s, one
        // song) matches the cache of that album but "Two" (200 s) does not.
        let mut cached = first.albums.clone();
        for album in &mut cached {
            let a = Arc::make_mut(album);
            let (name, artist) = match a.name.as_str() {
                "Na1" => ("One", "X"),
                "Na2" => ("Two", "X"),
                _ => ("Three", "Y"),
            };
            a.name = name.into();
            a.artist = artist.into();
        }
        let known = KnownAlbums::new(&cached, HashSet::new());
        let second = provider
            .browse_albums_page(0, 500, &known)
            .await
            .expect("second sync");
        assert_eq!(second.albums.len(), 3);
        // Only the albums whose listing no longer matches were fetched.
        assert_eq!(fetched.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_reused_album_takes_the_servers_current_stars() {
        let stub: AlbumId3 = serde_json::from_str(
            r#"{"id":"a","name":"One","artist":"X","songCount":1,"duration":100}"#,
        )
        .expect("stub");
        let mut track = crate::session::test_support::track(1);
        track.path = "s1".into();
        track.duration = Duration::from_secs(100);
        track.is_favorite = true;
        let mut album = Album::from_tracks("One".into(), vec![track], None);
        album.artist = "X".into();
        let album = Arc::new(album);
        let known = KnownAlbums::new(&[album], HashSet::new());
        let reused = known.take(&stub).expect("unchanged");
        assert!(!reused.tracks[0].is_favorite, "unstarred on the server");
        assert!(known.take(&stub).is_none(), "handed out once");
    }
}
