//! The toast model: transient messages stacked above the now bar.
//!
//! The model is plain data (see `AulosApp::toast*` for raising one and `views::toasts` for how
//! they draw). Time is `web_time::Instant`; a toast raised through the app also schedules a
//! timer that expires it, so no frame loop is needed to retire toasts.

use web_time::{Duration, Instant};

use aulos_core::online::store::RadioStation;

use crate::theme::motion;
use crate::widgets::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

/// What a toast's action chip does when clicked (see `views::toasts::run_action`).
pub enum ToastAction {
    /// Re-save a removed radio station.
    RestoreStation(RadioStation),
    /// Ask for access to the music folders waiting for it.
    AllowMusicFolders,
    /// Put back what was just taken out of the queue.
    UndoQueue,
}

impl ToastAction {
    pub fn label(&self) -> String {
        match self {
            Self::RestoreStation(_) | Self::UndoQueue => aulos_core::fl!("app-toast-undo"),
            Self::AllowMusicFolders => aulos_core::fl!("app-toast-allow"),
        }
    }
}

pub struct Toast {
    /// Unique per app run: lets the expiry timer find its toast again.
    pub id: u64,
    /// The text, or its part before `subject` when there is one.
    pub text: String,
    /// A bold name inside the text, followed by `suffix`.
    pub subject: Option<String>,
    pub suffix: String,
    pub icon: Option<Icon>,
    pub action: Option<ToastAction>,
    pub kind: ToastKind,
    pub born: Instant,
    pub life: Duration,
}

/// The most toasts kept at once: more would pile up past the window when many things fail
/// at once.
pub const MAX_TOASTS: usize = 5;

/// How long a toast with an action chip stays (long enough to react).
pub const ACTION_LIFE: Duration = Duration::from_secs(8);

impl Toast {
    pub fn new(id: u64, text: String, kind: ToastKind, now: Instant) -> Self {
        Self {
            id,
            text,
            subject: None,
            suffix: String::new(),
            icon: None,
            action: None,
            kind,
            born: now,
            life: Duration::from_secs_f32(match kind {
                ToastKind::Info => motion::TOAST_LIFE,
                ToastKind::Error => motion::TOAST_ERROR_LIFE,
            }),
        }
    }

    /// Whether its time is up at `now`.
    pub fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.born) >= self.life
    }

    /// Adds `toast`, dropping the oldest ones beyond [`MAX_TOASTS`].
    pub fn push_capped(toasts: &mut Vec<Toast>, toast: Toast) {
        if toasts.len() >= MAX_TOASTS {
            toasts.drain(..=toasts.len() - MAX_TOASTS);
        }
        toasts.push(toast);
    }

    /// Drops every toast whose time is up at `now`; whether any went.
    pub fn retire(toasts: &mut Vec<Toast>, now: Instant) -> bool {
        let before = toasts.len();
        toasts.retain(|t| !t.expired(now));
        toasts.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toast(id: u64, born: Instant, life: Duration) -> Toast {
        let mut t = Toast::new(id, id.to_string(), ToastKind::Info, born);
        t.life = life;
        t
    }

    #[test]
    fn a_toast_expires_after_its_life() {
        let t0 = Instant::now();
        let t = toast(1, t0, Duration::from_secs(4));
        assert!(!t.expired(t0 + Duration::from_millis(3900)));
        assert!(t.expired(t0 + Duration::from_secs(4)));
    }

    #[test]
    fn toasts_are_capped_to_the_newest() {
        let now = Instant::now();
        let mut toasts = Vec::new();
        for n in 0..MAX_TOASTS as u64 + 3 {
            Toast::push_capped(&mut toasts, toast(n, now, Duration::from_secs(4)));
        }
        let ids: Vec<_> = toasts.iter().map(|t| t.id).collect();
        assert_eq!(ids, [3, 4, 5, 6, 7]);
    }

    #[test]
    fn retire_keeps_the_live_ones() {
        let t0 = Instant::now();
        let mut toasts = vec![
            toast(1, t0, Duration::from_secs(1)),
            toast(2, t0, Duration::from_secs(8)),
        ];
        assert!(!Toast::retire(&mut toasts, t0));
        assert!(Toast::retire(&mut toasts, t0 + Duration::from_secs(2)));
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].id, 2);
    }
}
