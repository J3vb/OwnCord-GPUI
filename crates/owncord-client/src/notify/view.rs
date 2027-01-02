//! What the alert policy asks about a session.

use std::sync::Arc;

use owncord_proto::{ChannelId, MessageId, RoleId, SessionId, UserId};

pub use owncord_text::RunKind;

use super::Level;

/// What the client knows about a channel id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceInfo {
    /// A server channel (name without `#`).
    Channel {
        /// The channel's name.
        name: String,
    },
    /// A direct message conversation.
    Dm {
        /// The conversation's shown name.
        name: String,
    },
    /// A thread or forum post; it notifies as its parent does.
    Thread {
        /// The parent channel.
        parent: ChannelId,
        /// The parent's name (without `#`).
        parent_name: String,
        /// The thread's name.
        name: String,
        /// The reader has the thread open.
        watching: bool,
        /// The reader follows the thread. The server tells every reader of a
        /// forum about each of its posts, so a hint alone does not say so.
        followed: bool,
    },
}

impl PlaceInfo {
    /// Whether news from here, told without the message, is for the reader:
    /// not from a thread they do not follow.
    pub(super) fn hints_count(&self) -> bool {
        !matches!(
            self,
            Self::Thread {
                followed: false,
                ..
            }
        )
    }
}

/// The reader's notification preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertPrefs {
    /// Show popups.
    pub desktop_notifications: bool,
    /// Flash the taskbar.
    pub flash_taskbar: bool,
    /// The mention chime's switch.
    pub mention_sound: bool,
    /// The plain message chime's switch.
    pub message_sound: bool,
    /// Drop alerts only `@everyone`/`@here` caused.
    pub suppress_everyone: bool,
}

impl Default for AlertPrefs {
    /// The current client's defaults.
    fn default() -> Self {
        Self {
            desktop_notifications: true,
            flash_taskbar: true,
            mention_sound: true,
            message_sound: true,
            suppress_everyone: false,
        }
    }
}

/// A read-only view of the session, asked at the moment of each decision.
pub trait AlertView {
    /// The signed-in user.
    fn me(&self) -> UserId;
    /// Whether the signed-in user holds `role`.
    fn has_role(&self, role: RoleId) -> bool;
    /// What `channel` is; `None` for an id the client does not know.
    fn place(&self, channel: ChannelId) -> Option<PlaceInfo>;
    /// Whether the reader blocked `user`.
    fn blocked(&self, user: UserId) -> bool;
    /// The name shown for `user`, if known.
    fn user_name(&self, user: UserId) -> Option<String>;
    /// What a mention or a time in a message reads as; `None` for its own
    /// text.
    fn token_text(&self, token: &RunKind) -> Option<String>;
    /// The notification level of a channel (never a thread: its parent).
    fn level(&self, channel: ChannelId) -> Level;
    /// Whether a channel is muted.
    fn muted(&self, channel: ChannelId) -> bool;
    /// The preferences.
    fn prefs(&self) -> AlertPrefs;
    /// Do Not Disturb is on.
    fn dnd(&self) -> bool;
    /// The app window has focus.
    fn window_focused(&self) -> bool;
    /// The app runs on a phone. That has no taskbar to flash, so its popups
    /// also show while the app is in front.
    fn on_a_phone(&self) -> bool {
        false
    }
    /// The channel the main pane shows.
    fn main_channel(&self) -> Option<ChannelId>;
    /// The main pane's rows go up to the newest message, wherever it is
    /// scrolled to (not so after a jump into history).
    fn main_at_live_tail(&self) -> bool;
    /// The DM open in the popup, and whether its rows go up to the newest
    /// message.
    fn dm_popup(&self) -> Option<(ChannelId, bool)>;
    /// The newest message of `channel` the reader has read or the client has
    /// loaded: the larger of the unread pointer and the newest loaded row.
    fn watermark(&self, channel: ChannelId) -> Option<MessageId>;
    /// Streamer mode is active now.
    fn streamer_mode(&self) -> bool;
    /// The server key, as a notice target names it.
    fn server_key(&self) -> Arc<str>;
    /// This sign-in.
    fn session(&self) -> SessionId;
    /// The server's name when more than one server is signed in.
    fn server_label(&self) -> Option<String>;
}

/// One `channel_activity` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivityEntry {
    /// The channel (or thread).
    pub channel: ChannelId,
    /// The new message.
    pub message: MessageId,
    /// Its author, when the frame names one.
    pub author: Option<UserId>,
    /// The reader is mentioned.
    pub mentions_you: bool,
    /// `@everyone` or `@here` was used.
    pub mentions_everyone: bool,
}
