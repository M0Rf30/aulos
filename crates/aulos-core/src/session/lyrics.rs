// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! Loading the lyrics of the current track from where its source keeps them.

use super::{PlaybackEvent, Session};
use crate::library::history::LOCAL_PROVIDER;
use crate::library::{Lyrics, LyricsProvider};
use crate::provider::MusicProvider;
use crate::task::Effect;

impl Session {
    /// Starts reading the current track's own lyrics: the tags and the `.lrc`
    /// next to a local file (read off the UI thread), the structured lyrics
    /// of a Subsonic server. Other sources have none; the online lookup is
    /// [`PlaybackState::fetch_lyrics_online`](super::PlaybackState::fetch_lyrics_online).
    /// The result arrives as [`PlaybackEvent::Lyrics`].
    pub fn load_lyrics(&mut self) -> Effect<PlaybackEvent> {
        let Some(track) = self.playback.current_track.clone() else {
            return Effect::none();
        };
        let source_uri = track.source_uri.clone();
        let subsonic = self
            .providers
            .subsonic_providers
            .iter()
            .find(|p| p.id() == &*track.provider_id)
            .cloned();
        if let Some(provider) = subsonic {
            self.playback.lyrics_loading = true;
            return Effect::future(async move {
                let lyrics: Option<Lyrics> = provider.get_lyrics(&track).await.ok().flatten();
                PlaybackEvent::Lyrics { source_uri, lyrics }
            });
        }
        if &*track.provider_id != LOCAL_PROVIDER {
            return Effect::none();
        }
        self.playback.lyrics_loading = true;
        Effect::future(async move {
            let path = track.path;
            let lyrics = crate::task::spawn_blocking(move || LyricsProvider::from_local(&path))
                .await
                .ok()
                .flatten();
            PlaybackEvent::Lyrics { source_uri, lyrics }
        })
    }
}
