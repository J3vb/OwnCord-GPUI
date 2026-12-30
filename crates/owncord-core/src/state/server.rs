//! Server-wide state outside channels and members: the policies `auth_ok`
//! carries and their frames, the viewer's sidebar pins, the category list
//! (channel managers only), and custom emoji and stickers (section 5.5,
//! "Sidebar", "Emoji and stickers", "Policies").
//!
//! Every part is a whole value: a frame replaces it, and each change is one
//! whole-value delta (last write wins in the accumulator).

use owncord_proto::ChannelId;
use std::sync::Arc;

use owncord_proto::payloads::{
    AuthOk, Capabilities, NotificationLevel, ServerSettings, SidebarPins, UploadPolicy,
    UploadPolicyUpdate, WireCategory, WireEmoji, WireSticker,
};

use super::distinct;
use crate::delta::DeltaKind;
use crate::rows::DEFAULT_MAX_UPLOAD_BYTES;
use crate::rows::{CategoryRow, EmojiRow, ServerPolicies, StickerRow};

/// Most sidebar pins held; the server takes 50.
const MAX_PINS: usize = 200;

/// Server-wide state of one session.
#[derive(Debug, Default)]
pub struct ServerState {
    policies: Arc<ServerPolicies>,
    /// The policies went out at least once (the first `auth_ok` always
    /// publishes them, defaults included).
    policies_published: bool,
    /// The pins and their rev; `None` until the server sent a list.
    pins: Option<(Arc<[ChannelId]>, u64)>,
    categories: Arc<[Arc<CategoryRow>]>,
    emoji: Arc<[Arc<EmojiRow>]>,
    stickers: Arc<[Arc<StickerRow>]>,
    /// Bumped by every emoji frame and every list read started, so a list
    /// read only lands when nothing newer came meanwhile.
    emoji_epoch: u64,
    /// A list was published, an empty one too.
    emoji_published: bool,
    /// The same for stickers.
    sticker_epoch: u64,
}

/// Which emoji and sticker list read this is ([`ServerState::begin_list_read`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListRead {
    emoji: u64,
    stickers: u64,
}

fn apply_settings(p: &mut ServerPolicies, s: &ServerSettings) {
    if let Some(level) = s.default_notification_level {
        p.notification_default = level;
    }
    if let Some(on) = s.voice_text_chat_enabled {
        p.voice_text_chat = on;
    }
    if let Some(on) = s.game_activity_enabled {
        p.game_activity = Some(on);
    }
    if let Some(kbps) = s.voice_max_video_kbps {
        p.max_video_bitrate = kbps.saturating_mul(1_000);
    }
    if let Some(on) = s.voice_video_fec_enabled {
        p.video_fec = on;
    }
}

impl ServerState {
    /// Empty state: the protocol's defaults for every policy.
    pub fn new() -> Self {
        Self::default()
    }

    /// The policies in force.
    pub fn policies(&self) -> Arc<ServerPolicies> {
        Arc::clone(&self.policies)
    }

    /// The sidebar pins, oldest first (empty before the server sent any).
    pub fn sidebar_pins(&self) -> Arc<[ChannelId]> {
        self.pins
            .as_ref()
            .map_or_else(|| Arc::from([]), |(p, _)| Arc::clone(p))
    }

    /// The category list (empty for a viewer who does not manage channels).
    pub fn categories(&self) -> Arc<[Arc<CategoryRow>]> {
        Arc::clone(&self.categories)
    }

    /// Custom emoji, by shortcode.
    pub fn emoji(&self) -> Arc<[Arc<EmojiRow>]> {
        Arc::clone(&self.emoji)
    }

    /// Custom stickers, by name ignoring case.
    pub fn stickers(&self) -> Arc<[Arc<StickerRow>]> {
        Arc::clone(&self.stickers)
    }

    fn set_policies(&mut self, next: ServerPolicies) -> Vec<DeltaKind> {
        if self.policies_published && *self.policies == next {
            return Vec::new();
        }
        self.policies_published = true;
        self.policies = Arc::new(next);
        vec![DeltaKind::PoliciesChanged {
            policies: Arc::clone(&self.policies),
        }]
    }

    /// `auth_ok`, on every connect and resume: each policy it carries
    /// replaces the one held, an absent one falls back to the protocol's
    /// default. `server_settings` is applied after the older fields, so a
    /// key it carries wins.
    pub fn apply_auth_ok(&mut self, ok: &AuthOk) -> Vec<DeltaKind> {
        let mut p = ServerPolicies {
            upload: ok.upload_policy.clone().unwrap_or(UploadPolicy {
                max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
                blocked_extensions: Vec::new(),
                allowed_extensions: Vec::new(),
                thumbnails: false,
                staged_lifetime_seconds: None,
            }),
            game_activity: ok.game_activity_policy.map(|g| g.enabled),
            max_video_bitrate: ok.video_bitrate_cap.map_or(0, |c| c.max_video_bitrate),
            notification_default: ok
                .notification_default
                .map_or(NotificationLevel::Unset, |n| n.level),
            voice_text_chat: ok.voice_text_chat.is_none_or(|v| v.enabled),
            video_fec: false,
            // Only `ready` says; a reconnect keeps the last answer until then.
            link_cards: self.policies.link_cards,
            threads: self.policies.threads,
            forums: self.policies.forums,
            games_supported: self.policies.games_supported,
            songs_supported: self.policies.songs_supported,
            sidebar_pins: self.policies.sidebar_pins,
            new_member_wait_until_ms: self.policies.new_member_wait_until_ms,
            welcome: crate::rows::welcome(ok.motd.as_deref()),
        };
        if let Some(s) = &ok.server_settings {
            apply_settings(&mut p, s);
        }
        self.set_policies(p)
    }

    /// `ready.capabilities.link_previews`: whether the server builds link
    /// cards.
    pub fn apply_link_cards(&mut self, on: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.link_cards = on;
        self.set_policies(p)
    }

    /// `ready.capabilities.threads`: whether the server has threads.
    pub fn apply_threads(&mut self, on: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.threads = on;
        self.set_policies(p)
    }

    /// `ready.capabilities.forums`: whether the server has forums.
    pub fn apply_forums(&mut self, on: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.forums = on;
        self.set_policies(p)
    }

    /// `ready.capabilities.game_activity` and `listening_activity`: whether the
    /// server knows and shows games and songs.
    pub fn apply_shares_supported(&mut self, caps: &Capabilities) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.games_supported = caps.game_activity;
        p.songs_supported = caps.listening_activity;
        self.set_policies(p)
    }

    /// `ready.capabilities.sidebar_pins`: whether the server keeps them.
    pub fn apply_pins_supported(&mut self, on: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.sidebar_pins = on;
        self.set_policies(p)
    }

    /// `ready.new_member_wait_until` as Unix ms on this device's clock;
    /// absent once the wait is over.
    pub fn apply_new_member_wait(&mut self, until_ms: Option<i64>) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.new_member_wait_until_ms = until_ms;
        self.set_policies(p)
    }

    /// `upload_policy`: the two lists; the rest keeps its `auth_ok` value.
    pub fn apply_upload_policy(&mut self, u: &UploadPolicyUpdate) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.upload
            .blocked_extensions
            .clone_from(&u.blocked_extensions);
        p.upload
            .allowed_extensions
            .clone_from(&u.allowed_extensions);
        self.set_policies(p)
    }

    /// `server_settings`: the keys it carries.
    pub fn apply_server_settings(&mut self, s: &ServerSettings) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        apply_settings(&mut p, s);
        self.set_policies(p)
    }

    /// `game_activity_policy`.
    pub fn apply_game_activity(&mut self, enabled: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.game_activity = Some(enabled);
        self.set_policies(p)
    }

    /// `video_bitrate_cap` (bits per second; `0` = none).
    pub fn apply_video_cap(&mut self, bps: u64) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.max_video_bitrate = bps;
        self.set_policies(p)
    }

    /// `notification_default`.
    pub fn apply_notification_default(&mut self, level: NotificationLevel) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.notification_default = level;
        self.set_policies(p)
    }

    /// `voice_text_chat`.
    pub fn apply_voice_text_chat(&mut self, enabled: bool) -> Vec<DeltaKind> {
        let mut p = (*self.policies).clone();
        p.voice_text_chat = enabled;
        self.set_policies(p)
    }

    /// `ready.sidebar_pins`: authoritative after a full reconnect, so it is
    /// taken whatever its rev. Absent keeps the list held.
    pub fn apply_ready_pins(&mut self, pins: Option<&SidebarPins>) -> Vec<DeltaKind> {
        match pins {
            Some(p) => self.take_pins(p),
            None => Vec::new(),
        }
    }

    /// `sidebar_pins_update` and the list of `sidebar_pin_ok`: a lower rev
    /// than the one held is ignored, an equal rev is taken when its list
    /// differs (the same pins under a new access verdict).
    pub fn apply_pins(&mut self, pins: &SidebarPins) -> Vec<DeltaKind> {
        if self.pins.as_ref().is_some_and(|(_, rev)| pins.rev < *rev) {
            return Vec::new();
        }
        self.take_pins(pins)
    }

    fn take_pins(&mut self, pins: &SidebarPins) -> Vec<DeltaKind> {
        let list = distinct(&pins.channel_ids, MAX_PINS);
        let same = self.pins.as_ref().is_some_and(|(held, _)| *held == list);
        if same {
            if let Some((_, rev)) = self.pins.as_mut() {
                *rev = pins.rev;
            }
            return Vec::new();
        }
        self.pins = Some((Arc::clone(&list), pins.rev));
        vec![DeltaKind::SidebarPinsChanged { channels: list }]
    }

    /// `ready.categories` or `channel_categories`: the whole list, sorted by
    /// position then id. A viewer who does not manage channels gets none.
    pub fn apply_categories(&mut self, cats: &[WireCategory]) -> Vec<DeltaKind> {
        let mut rows: Vec<CategoryRow> = cats.iter().map(CategoryRow::from_wire).collect();
        rows.sort_by_key(|c| (c.position, c.id));
        if self.categories.len() == rows.len()
            && self.categories.iter().zip(&rows).all(|(a, b)| **a == *b)
        {
            return Vec::new();
        }
        let next: Vec<Arc<CategoryRow>> = rows
            .into_iter()
            .map(|r| {
                self.categories
                    .iter()
                    .find(|old| ***old == r)
                    .map_or_else(|| Arc::new(r), Arc::clone)
            })
            .collect();
        self.categories = next.into();
        vec![DeltaKind::CategoriesChanged {
            categories: Arc::clone(&self.categories),
        }]
    }

    /// A read of the emoji and sticker lists starts (at each `ready`): an
    /// older read still out no longer lands.
    pub fn begin_list_read(&mut self) -> ListRead {
        self.emoji_epoch += 1;
        self.sticker_epoch += 1;
        ListRead {
            emoji: self.emoji_epoch,
            stickers: self.sticker_epoch,
        }
    }

    /// The `GET /api/v1/emoji` list of `read`: taken only when no
    /// `emoji_update` and no newer read came since it started.
    pub fn apply_emoji_list(&mut self, read: ListRead, list: &[WireEmoji]) -> Vec<DeltaKind> {
        if read.emoji != self.emoji_epoch {
            return Vec::new();
        }
        self.apply_emoji(list)
    }

    /// The `GET /api/v1/stickers` list of `read`, as
    /// [`Self::apply_emoji_list`].
    pub fn apply_sticker_list(&mut self, read: ListRead, list: &[WireSticker]) -> Vec<DeltaKind> {
        if read.stickers != self.sticker_epoch {
            return Vec::new();
        }
        self.apply_stickers(list)
    }

    /// `emoji_update` or a list read: the whole set, sorted by shortcode.
    pub fn apply_emoji(&mut self, list: &[WireEmoji]) -> Vec<DeltaKind> {
        self.emoji_epoch += 1;
        let mut rows: Vec<EmojiRow> = list.iter().map(EmojiRow::from_wire).collect();
        rows.sort_by(|a, b| a.shortcode.cmp(&b.shortcode).then(a.id.cmp(&b.id)));
        rows.dedup_by(|a, b| a.shortcode == b.shortcode);
        // The first list counts even when it is empty: until then `:joy:`
        // may be the server's own emoji.
        let first = !std::mem::replace(&mut self.emoji_published, true);
        if !first
            && self.emoji.len() == rows.len()
            && self.emoji.iter().zip(&rows).all(|(a, b)| **a == *b)
        {
            return Vec::new();
        }
        self.emoji = rows.into_iter().map(Arc::new).collect();
        vec![DeltaKind::EmojiChanged {
            emoji: Arc::clone(&self.emoji),
        }]
    }

    /// `sticker_update` or a list read: the whole set, sorted by name
    /// ignoring case.
    pub fn apply_stickers(&mut self, list: &[WireSticker]) -> Vec<DeltaKind> {
        self.sticker_epoch += 1;
        let mut rows: Vec<StickerRow> = list.iter().map(StickerRow::from_wire).collect();
        rows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        if self.stickers.len() == rows.len()
            && self.stickers.iter().zip(&rows).all(|(a, b)| **a == *b)
        {
            return Vec::new();
        }
        self.stickers = rows.into_iter().map(Arc::new).collect();
        vec![DeltaKind::StickersChanged {
            stickers: Arc::clone(&self.stickers),
        }]
    }
}

/// Looks up a custom emoji by shortcode in a set sorted by shortcode
/// (`ServerState::emoji`, `DeltaKind::EmojiChanged`).
pub fn emoji_by_shortcode<'a>(set: &'a [Arc<EmojiRow>], shortcode: &str) -> Option<&'a EmojiRow> {
    set.binary_search_by(|e| (*e.shortcode).cmp(shortcode))
        .ok()
        .and_then(|i| set.get(i))
        .map(AsRef::as_ref)
}

#[cfg(test)]
mod tests;
