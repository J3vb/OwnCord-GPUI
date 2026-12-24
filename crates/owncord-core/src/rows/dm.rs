//! A direct message and its peers.

use super::*;
use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, MessageId, UserId};
use owncord_text::RichText;
use std::fmt;
use std::sync::Arc;

/// A DM participant other than the viewer, as the DM summary carries them.
/// The member list's rows are fresher for names and presence; this is the
/// fallback for someone it does not hold.
#[derive(Clone, PartialEq, Eq)]
pub struct DmPeer {
    /// User id.
    pub id: UserId,
    /// Handle.
    pub username: Arc<str>,
    /// Nickname; empty when unset.
    pub display_name: Arc<str>,
    /// Avatar path or URL; empty when none.
    pub avatar: Arc<str>,
    /// Presence as this viewer sees it.
    pub status: UserStatus,
}

impl fmt::Debug for DmPeer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmPeer")
            .field("id", &self.id)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// One open DM conversation (protocol.md "Direct Messages"). Its unread
/// counters travel as `UnreadChanged` like a channel's. Content-bearing
/// (the last line, a group's name): `Debug` prints ids and sizes.
#[derive(Clone, PartialEq, Eq)]
pub struct DmRow {
    /// The DM's channel id.
    pub id: ChannelId,
    /// Group name; empty for a 1:1 DM and an unnamed group.
    pub name: Arc<str>,
    /// A group DM.
    pub is_group: bool,
    /// Everyone but the viewer, in the server's order.
    pub peers: Arc<[DmPeer]>,
    /// A group's owner.
    pub owner: Option<UserId>,
    /// A group's icon file URL; empty when none.
    pub icon: Arc<str>,
    /// The newest message, `None` when empty.
    pub last_message: Option<MessageId>,
    /// Who wrote it, when it arrived while connected: a summary does not say.
    pub last_author: Option<UserId>,
    /// The newest message's text, parsed whole: a cut could open a spoiler
    /// (D-371).
    pub preview: Arc<RichText>,
    /// The newest message's time (RFC 3339); empty when unknown.
    pub last_at: Arc<str>,
}

impl DmRow {
    /// The row of a wire summary.
    pub fn from_wire(s: &owncord_proto::payloads::DmSummary) -> Self {
        let peers: Vec<DmPeer> = s
            .others()
            .into_iter()
            .map(|u| DmPeer {
                id: u.id,
                username: clean_name(&u.username),
                display_name: clean_name(&u.display_name),
                avatar: Arc::from(u.avatar),
                status: u.status,
            })
            .collect();
        Self {
            id: s.channel_id,
            name: clean_name(&s.name),
            is_group: s.is_group,
            peers: peers.into(),
            owner: s.owner_id,
            icon: Arc::from(s.icon.as_str()),
            last_message: s.last_message_id,
            last_author: None,
            preview: rich_of(&s.last_message),
            last_at: Arc::from(s.last_message_at.as_str()),
        }
    }

    /// The row after a newer message: its id, author, text and time.
    #[must_use]
    pub fn with_message(&self, id: MessageId, author: UserId, text: &str, at: &str) -> Self {
        Self {
            last_message: Some(id),
            last_author: Some(author),
            preview: rich_of(text),
            last_at: Arc::from(at),
            ..self.clone()
        }
    }

    /// The row after its newest message was deleted: no text until the
    /// list is read again.
    #[must_use]
    pub fn without_preview(&self) -> Self {
        Self {
            last_author: None,
            last_at: Arc::from(""),
            ..self.with_preview("")
        }
    }

    /// The row after its newest message was edited.
    #[must_use]
    pub fn with_preview(&self, text: &str) -> Self {
        Self {
            preview: rich_of(text),
            ..self.clone()
        }
    }
}

impl fmt::Debug for DmRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DmRow")
            .field("id", &self.id)
            .field("is_group", &self.is_group)
            .field("peers", &self.peers.len())
            .field("last_message", &self.last_message)
            .field("preview_len", &self.preview.text().len())
            .finish_non_exhaustive()
    }
}
