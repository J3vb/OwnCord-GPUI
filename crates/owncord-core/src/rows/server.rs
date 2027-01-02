//! What the server offers everyone: its welcome, emoji, stickers and policies.

use super::*;
use owncord_proto::payloads::{NotificationLevel, UploadPolicy, WireEmoji, WireSticker};
use owncord_text::{PlainTextLimits, is_blank, sanitize_plain};
use std::sync::Arc;

/// A welcome message: with its line breaks, as long as the server lets it be.
const WELCOME_LIMITS: PlainTextLimits = PlainTextLimits {
    max_chars: 500,
    ..PlainTextLimits::TEXT
};

/// The text a new server has; it says nothing.
const DEFAULT_WELCOME: &str = "Welcome!";

/// The server's welcome message (`motd`); `None` when it is empty.
pub(crate) fn welcome(motd: Option<&str>) -> Option<Arc<str>> {
    let text = sanitize_plain(motd?.trim(), WELCOME_LIMITS);
    (!is_blank(&text)).then(|| Arc::from(&*text))
}

/// A custom emoji of the server. Whether it is animated is not on the wire:
/// the image decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmojiRow {
    /// Emoji id.
    pub id: i64,
    /// Lowercase shortcode without colons.
    pub shortcode: Arc<str>,
    /// Server-relative image path (needs the session token).
    pub url: Arc<str>,
}

impl EmojiRow {
    /// Builds a row from the wire object.
    pub fn from_wire(e: &WireEmoji) -> Self {
        Self {
            id: e.id,
            shortcode: clean_name(&e.shortcode),
            url: Arc::from(e.url.as_str()),
        }
    }
}

/// A custom sticker of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickerRow {
    /// Sticker id.
    pub id: i64,
    /// Display name.
    pub name: Arc<str>,
    /// The related emoji or `:shortcode:` the picker searches by.
    pub emoji: Option<Arc<str>>,
    /// Server-relative image path (needs the session token).
    pub url: Arc<str>,
}

impl StickerRow {
    /// Builds a row from the wire object.
    pub fn from_wire(s: &WireSticker) -> Self {
        Self {
            id: s.id,
            name: clean_name(&s.name),
            emoji: s.emoji.as_deref().filter(|e| !e.is_empty()).map(clean_name),
            url: Arc::from(s.url.as_str()),
        }
    }
}

/// The server's policies as the client follows them (`auth_ok`, the policy
/// frames and `server_settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerPolicies {
    /// Upload limits and extension lists.
    pub upload: UploadPolicy,
    /// Member activity (games and music) shown; `None` leaves the answer to
    /// `ready.capabilities`.
    pub game_activity: Option<bool>,
    /// Video upload cap per person in bits per second; `0` = none.
    pub max_video_bitrate: u64,
    /// The admin's default notification level.
    pub notification_default: NotificationLevel,
    /// Voice channel text chat switched on server-wide.
    pub voice_text_chat: bool,
    /// Ask the media server for FlexFEC repair on received video.
    pub video_fec: bool,
    /// The server builds link cards (`ready.capabilities.link_previews`):
    /// a link without a card has none yet, and nothing is fetched from the
    /// linked site.
    pub link_cards: bool,
    /// `ready.capabilities.game_activity`; [`Self::shows_games`] decides.
    pub games_supported: bool,
    /// `ready.capabilities.listening_activity`, `None` for a server that knows
    /// no songs; [`Self::shows_songs`] decides.
    pub songs_supported: Option<bool>,
    /// The server has threads (`ready.capabilities.threads`): only then
    /// may a message start one.
    pub threads: bool,
    /// The server has forums (`ready.capabilities.forums`): only then may
    /// one be made.
    pub forums: bool,
    /// The server keeps sidebar pins (`ready.capabilities.sidebar_pins`):
    /// only then may a channel or DM be pinned.
    pub sidebar_pins: bool,
    /// When the viewer's new-member wait ends, Unix ms on this device's
    /// clock; `None` when there is none.
    pub new_member_wait_until_ms: Option<i64>,
    /// The server's welcome message (`motd`), also the one a new server has.
    pub welcome: Option<Arc<str>>,
}

impl ServerPolicies {
    /// The welcome message, if the server's owner wrote one.
    #[must_use]
    pub fn own_welcome(&self) -> Option<&Arc<str>> {
        (self.welcome.as_ref()).filter(|text| &***text != DEFAULT_WELCOME)
    }

    /// Whether the server shows what a member plays: its switch, or `ready`
    /// for a server that states none.
    #[must_use]
    pub fn shows_games(&self) -> bool {
        self.game_activity.unwrap_or(self.games_supported)
    }

    /// Whether the server shows what a member listens to: the switch of games
    /// is that of songs too, on a server that knows songs.
    #[must_use]
    pub fn shows_songs(&self) -> bool {
        (self.songs_supported).is_some_and(|on| self.game_activity.unwrap_or(on))
    }
}

impl Default for ServerPolicies {
    fn default() -> Self {
        Self {
            upload: UploadPolicy {
                max_upload_bytes: crate::rows::DEFAULT_MAX_UPLOAD_BYTES,
                blocked_extensions: Vec::new(),
                allowed_extensions: Vec::new(),
                thumbnails: false,
                staged_lifetime_seconds: None,
            },
            game_activity: None,
            max_video_bitrate: 0,
            notification_default: NotificationLevel::Unset,
            voice_text_chat: true,
            video_fec: false,
            link_cards: false,
            threads: false,
            forums: false,
            games_supported: false,
            songs_supported: None,
            sidebar_pins: false,
            new_member_wait_until_ms: None,
            welcome: None,
        }
    }
}

/// The size limit a server that sends no upload policy has (protocol.md
/// `auth_ok`: absent means 100 MiB).
pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_welcome_message_is_what_the_owner_wrote() {
        let own = |motd: Option<&str>| {
            let policies = ServerPolicies {
                welcome: welcome(motd),
                ..ServerPolicies::default()
            };
            policies.own_welcome().map(ToString::to_string)
        };
        let said = |motd: &str| own(Some(motd));
        assert_eq!(own(None), None);
        for nothing in ["", " \n ", "Welcome!", " Welcome! ", "\u{200b}"] {
            assert_eq!(said(nothing), None, "{nothing:?}");
        }
        assert_eq!(welcome(Some(" Welcome! ")).as_deref(), Some("Welcome!"));
        assert_eq!(welcome(Some(" \n ")), None);
        assert_eq!(said("One\r\nTwo\u{202e}"), Some("One\nTwo".into()));
        assert_eq!(said(&"a".repeat(900)).unwrap().chars().count(), 500);
    }
}
