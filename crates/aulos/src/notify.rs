//! Turns the session's notices into toasts (and dialogs).

use aulos_core::session::{
    ConvertNotice, MaintenanceNotice, PlaybackNotice, PodcastNotice, RadioNotice, SessionNotice,
};
use gpui::Context;

use crate::app::AulosApp;
use crate::views;

impl AulosApp {
    pub(crate) fn show_notice(&mut self, notice: &SessionNotice, cx: &mut Context<Self>) {
        match notice {
            SessionNotice::Playback(PlaybackNotice::Queued(n)) => {
                self.toast(aulos_core::fl!("app-toast-queued", count = (*n)), cx);
            }
            SessionNotice::PlaylistTracksAdded { playlist, count } => self.toast(
                aulos_core::fl!(
                    "app-toast-added-to-playlist",
                    count = (*count),
                    playlist = playlist.to_string()
                ),
                cx,
            ),
            SessionNotice::Playback(PlaybackNotice::OpenFilesFailed) => {
                self.toast_error(aulos_core::fl!("app-toast-open-files-failed"), cx);
            }
            SessionNotice::Playback(PlaybackNotice::PlayFailed(reason)) => {
                log::error!("playback failed: {reason}");
                self.toast_error(
                    aulos_core::fl!("app-toast-playback-failed", reason = reason.to_string()),
                    cx,
                );
            }
            SessionNotice::ProviderActionFailed(reason) => self.toast_error(
                aulos_core::fl!("app-toast-action-failed", reason = reason.to_string()),
                cx,
            ),
            SessionNotice::LibraryLoadFailed(reason) => {
                // The library pages' source card already shows the error.
                if views::sources::offline_source(&self.session).is_none() {
                    self.toast_error(
                        aulos_core::fl!("app-toast-action-failed", reason = reason.to_string()),
                        cx,
                    );
                }
            }
            SessionNotice::ProviderConnectFailed {
                provider,
                reason,
                unauthorized,
            } => views::overlays::on_connect_failed(self, provider, reason, *unauthorized, cx),
            SessionNotice::SubsonicScanStarted(server) => self.toast(
                aulos_core::fl!("app-toast-scan-started", server = server.to_string()),
                cx,
            ),
            SessionNotice::PlaylistsImported(files) => self.toast(
                aulos_core::fl!("app-toast-playlists-imported", count = files.len()),
                cx,
            ),
            SessionNotice::PlaylistImportFailed(reason) => self.toast_error(
                aulos_core::fl!(
                    "app-toast-playlist-import-failed",
                    reason = reason.to_string()
                ),
                cx,
            ),
            SessionNotice::Maintenance(notice) => self.show_maintenance_notice(notice, cx),
            SessionNotice::Podcast(notice) => self.show_podcast_notice(notice, cx),
            SessionNotice::Radio(notice) => self.show_radio_notice(notice, cx),
            SessionNotice::Convert(ConvertNotice::QueueFinished { done, failed }) => {
                if *failed == 0 {
                    self.toast(aulos_core::fl!("app-toast-converted", count = (*done)), cx);
                } else {
                    self.toast_error(
                        aulos_core::fl!(
                            "app-toast-converted-failed",
                            count = (*done),
                            failed = (*failed)
                        ),
                        cx,
                    );
                }
            }
        }
    }

    fn show_maintenance_notice(&mut self, notice: &MaintenanceNotice, cx: &mut Context<Self>) {
        match notice {
            MaintenanceNotice::Purged(count) => {
                self.toast(
                    aulos_core::fl!("settings-missing-purged", count = (*count)),
                    cx,
                );
            }
            MaintenanceNotice::Failed(reason) => self.toast_error(
                aulos_core::fl!("settings-data-failed", reason = reason.to_string()),
                cx,
            ),
        }
    }

    fn show_podcast_notice(&mut self, notice: &PodcastNotice, cx: &mut Context<Self>) {
        match notice {
            PodcastNotice::Subscribed { name } => self.toast(
                aulos_core::fl!("app-toast-subscribed", name = name.to_string()),
                cx,
            ),
            PodcastNotice::SubscribeFailed { reason } => self.toast_error(
                aulos_core::fl!("app-toast-subscribe-failed", reason = reason.to_string()),
                cx,
            ),
            PodcastNotice::UnsubscribeFailed { reason } => self.toast_error(
                aulos_core::fl!("app-toast-unsubscribe-failed", reason = reason.to_string()),
                cx,
            ),
            PodcastNotice::DownloadFailed { reason } => self.toast_error(
                aulos_core::fl!("app-toast-download-failed", reason = reason.to_string()),
                cx,
            ),
        }
    }

    fn show_radio_notice(&mut self, notice: &RadioNotice, cx: &mut Context<Self>) {
        match notice {
            RadioNotice::Saved { name } => self.toast(
                aulos_core::fl!("app-toast-station-saved", name = name.to_string()),
                cx,
            ),
            RadioNotice::AlreadySaved { name } => self.toast(
                aulos_core::fl!("app-toast-station-already-saved", name = name.to_string()),
                cx,
            ),
            RadioNotice::SaveFailed { reason } => self.toast_error(
                aulos_core::fl!("app-toast-station-save-failed", reason = reason.to_string()),
                cx,
            ),
            RadioNotice::PlayFailed { reason } => self.toast_error(
                aulos_core::fl!("app-toast-station-play-failed", reason = reason.to_string()),
                cx,
            ),
        }
    }
}
