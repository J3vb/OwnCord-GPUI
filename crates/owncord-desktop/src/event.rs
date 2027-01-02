//! `PlatformEvent`: what the OS adapters hand to the app (design note
//! `docs/architecture/platform.md` section 1).
//!
//! Every adapter offers its events to one bounded queue and never waits: a
//! full queue drops the event and counts it. Events carry validated values
//! only; raw URLs and OS strings stop at the adapter.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, MessageId, SessionId};
use owncord_text::deep_link::{self, DeepLink};
use tokio::sync::mpsc;

/// Capacity of the platform event queue.
pub const PLATFORM_EVENT_QUEUE: usize = 32;

/// One thing the OS asked the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlatformEvent {
    /// Bring the main window forward (another launch without a link).
    Activate,
    /// Open a deep link (another launch, or this launch's own command line).
    OpenLink(DeepLink),
    /// The desktop's leave to take the focus, for the event that follows
    /// (Wayland's `xdg_activation_v1` token).
    FocusToken(String),
    /// A tray click or menu item.
    Tray(TrayCommand),
    /// The user clicked a notification.
    NotificationActivated(NoticeTarget),
    /// A link that carries a notice token (Windows launches it, an
    /// iPhone gives it back).
    /// A click on a live notice of this run, else an ordinary link.
    NoticeLink {
        /// The token the link carries.
        token: String,
        /// The link itself.
        link: DeepLink,
    },
    /// Whether a tray host shows the tray icon now (`false`: the desktop's
    /// tray went away, so a closed window can no longer be reopened from
    /// it).
    TrayShown(bool),
}

impl PlatformEvent {
    /// What the link `raw` asks for. One that does not parse still brings the
    /// window forward; its text is never logged.
    #[must_use]
    pub fn from_link(raw: &str) -> Self {
        match deep_link::parse(raw) {
            Ok(link) => match deep_link::notice_token(raw) {
                Some(token) => Self::NoticeLink {
                    token: token.to_owned(),
                    link,
                },
                None => Self::OpenLink(link),
            },
            Err(e) => {
                tracing::info!(error = %e, "ignoring a link");
                Self::Activate
            }
        }
    }
}

/// A tray click or menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayCommand {
    /// Left click on the icon, or the Open item: show the main window.
    Open,
    /// An item of the Status menu.
    Status(UserStatus),
    /// Mutes the microphone, or unmutes it.
    Mute,
    /// Deafens the user, or undoes it.
    Deafen,
    /// Opens the folder with the logs.
    LogFolder,
    /// The Quit item.
    Quit,
}

/// Where a notification click leads: the message in its channel on its
/// server. Handled exactly like a message deep link plus activation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NoticeTarget {
    /// The sign-in the notice belongs to; a click after it ended is dropped
    /// (D-29).
    pub session: SessionId,
    /// The server key (as `ServerKey::as_str` gives it).
    pub server: Arc<str>,
    /// The channel.
    pub channel: ChannelId,
    /// The newest message the notice showed.
    pub message: Option<MessageId>,
}

/// The sending side of the platform event queue. Cheap to clone; never
/// blocks.
#[derive(Debug, Clone)]
pub struct PlatformEventSender {
    tx: mpsc::Sender<PlatformEvent>,
    dropped: Arc<AtomicU64>,
}

impl PlatformEventSender {
    /// Offers an event; returns `false` (and counts it) when the queue is
    /// full or the app no longer listens.
    pub fn offer(&self, event: PlatformEvent) -> bool {
        let sent = self.tx.try_send(event).is_ok();
        if !sent {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        sent
    }

    /// Events dropped so far.
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// The receiving side, drained by the app on its UI thread. The receiver
/// works on any executor.
#[derive(Debug)]
pub struct PlatformEvents {
    rx: mpsc::Receiver<PlatformEvent>,
}

impl PlatformEvents {
    /// The next event; `None` once every sender is gone.
    pub async fn next(&mut self) -> Option<PlatformEvent> {
        self.rx.recv().await
    }
}

/// A new platform event queue of [`PLATFORM_EVENT_QUEUE`] events.
pub fn platform_events() -> (PlatformEventSender, PlatformEvents) {
    let (tx, rx) = mpsc::channel(PLATFORM_EVENT_QUEUE);
    (
        PlatformEventSender {
            tx,
            dropped: Arc::default(),
        },
        PlatformEvents { rx },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_queue_drops_and_counts_instead_of_waiting() {
        let (tx, mut rx) = platform_events();
        for _ in 0..PLATFORM_EVENT_QUEUE {
            assert!(tx.offer(PlatformEvent::Activate));
        }
        assert!(!tx.offer(PlatformEvent::Tray(TrayCommand::Quit)));
        assert_eq!(tx.dropped(), 1);
        assert_eq!(rx.rx.try_recv(), Ok(PlatformEvent::Activate));
        assert!(tx.offer(PlatformEvent::Tray(TrayCommand::Open)));
    }

    #[test]
    fn offering_after_the_app_stopped_listening_is_not_an_error() {
        let (tx, rx) = platform_events();
        drop(rx);
        assert!(!tx.offer(PlatformEvent::Activate));
    }
}
