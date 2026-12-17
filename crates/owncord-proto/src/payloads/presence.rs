//! Presence shapes shared by `ready.members[]`, `member_join`, `presence`
//! and `presence_batch` (protocol.md "Presence", "Initial State (ready)").

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use std::fmt;

use super::ServerPayload;
use super::members::present;
use crate::ServerMsgType;
use crate::ids::{ChannelId, UserId};

/// A member's presence status as this viewer sees it. `status` is
/// per-viewer: an invisible member is `Offline` to everyone but
/// themselves (protocol.md "ready", rule 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UserStatus {
    /// `online`.
    Online,
    /// `idle`.
    Idle,
    /// `dnd`.
    Dnd,
    /// `invisible`: only ever the viewer's own status.
    Invisible,
    /// `offline`, and any status text this build does not know: an unknown
    /// value never shows someone as present (fail safe, additive rule).
    #[default]
    Offline,
}

impl UserStatus {
    /// Parses the wire text; unknown text is [`UserStatus::Offline`].
    pub fn from_wire(s: &str) -> Self {
        match s {
            "online" => Self::Online,
            "idle" => Self::Idle,
            "dnd" => Self::Dnd,
            "invisible" => Self::Invisible,
            _ => Self::Offline,
        }
    }

    /// The wire text.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Idle => "idle",
            Self::Dnd => "dnd",
            Self::Invisible => "invisible",
            Self::Offline => "offline",
        }
    }

    /// Shown as present (not offline or invisible).
    pub const fn is_present(self) -> bool {
        matches!(self, Self::Online | Self::Idle | Self::Dnd)
    }
}

impl Serialize for UserStatus {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for UserStatus {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Ok(Self::from_wire(&raw))
    }
}

/// A game as `presence.activity` carries it. Content-bearing: `Debug`
/// prints sizes. Text fields default to empty (no game) so one odd entry
/// cannot fail a whole `ready`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct WireActivity {
    /// Game name; a blank name is no game.
    #[serde(default)]
    pub name: String,
    /// Start, Unix ms.
    pub started_at: i64,
}

/// A song as `presence.listening` carries it. Content-bearing: `Debug`
/// prints sizes. Text fields default to empty (no song).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct WireListening {
    /// Title; blank is no song.
    #[serde(default)]
    pub title: String,
    /// Artist, may be empty or `null`.
    #[serde(default)]
    pub artist: Option<String>,
    /// Player app; blank is no song.
    #[serde(default)]
    pub player: String,
    /// Start, Unix ms.
    pub started_at: i64,
    /// Length, ms; 0 when unknown.
    #[serde(default)]
    pub duration_ms: u64,
}

impl fmt::Debug for WireActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireActivity")
            .field("name_len", &self.name.len())
            .field("started_at", &self.started_at)
            .finish()
    }
}

impl fmt::Debug for WireListening {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireListening")
            .field("title_len", &self.title.len())
            .field("started_at", &self.started_at)
            .finish_non_exhaustive()
    }
}

/// One entry of `ready.activities[]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyActivity {
    /// The member.
    pub user_id: UserId,
    /// The game.
    #[serde(flatten)]
    pub activity: WireActivity,
}

/// One entry of `ready.listening[]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyListening {
    /// The member.
    pub user_id: UserId,
    /// The song.
    #[serde(flatten)]
    pub listening: WireListening,
}

/// `presence` (sequenced broadcast) and each `presence_batch` entry: a
/// user's whole presence as this viewer may see it. `custom_status`,
/// `activity` and `listening` are always present on current servers
/// (`null` when unset); an absent one keeps what the client holds (an
/// older server, or one without the capability).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Presence {
    /// The user.
    pub user_id: UserId,
    /// Status.
    pub status: UserStatus,
    /// Custom status line.
    #[serde(default, deserialize_with = "present")]
    pub custom_status: Option<Option<String>>,
    /// Game.
    #[serde(default, deserialize_with = "present")]
    pub activity: Option<Option<WireActivity>>,
    /// Song.
    #[serde(default, deserialize_with = "present")]
    pub listening: Option<Option<WireListening>>,
    /// On the phone app; omitted when false.
    #[serde(default)]
    pub mobile: bool,
}

impl fmt::Debug for Presence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Presence")
            .field("user_id", &self.user_id)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl ServerPayload for Presence {
    const TYPE: ServerMsgType = ServerMsgType::Presence;
}

/// `presence_batch` (broadcast): connect and disconnect presence coalesced
/// over 300 ms. With `full`, a snapshot after dropped presence frames:
/// every member it leaves out is offline.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PresenceBatch {
    /// The entries, applied in order.
    pub updates: Vec<Presence>,
    /// A full snapshot.
    #[serde(default)]
    pub full: bool,
}

impl ServerPayload for PresenceBatch {
    const TYPE: ServerMsgType = ServerMsgType::PresenceBatch;
}

/// `typing` (broadcast, not replayed): a user is typing in a channel.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Typing {
    /// The channel or DM.
    pub channel_id: ChannelId,
    /// The user.
    pub user_id: UserId,
}

impl ServerPayload for Typing {
    const TYPE: ServerMsgType = ServerMsgType::Typing;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_tells_absent_from_null() {
        let p: Presence = serde_json::from_str(
            r#"{"user_id":1,"status":"idle","custom_status":null,"activity":{"name":"g","started_at":1}}"#,
        )
        .unwrap();
        assert_eq!(p.custom_status, Some(None));
        assert!(matches!(p.activity, Some(Some(_))));
        assert_eq!(p.listening, None);
        assert!(!p.mobile);
        let b: PresenceBatch = serde_json::from_str(r#"{"updates":[],"full":true}"#).unwrap();
        assert!(b.full);
    }

    #[test]
    fn statuses_round_trip_and_unknown_is_offline() {
        for s in [
            UserStatus::Online,
            UserStatus::Idle,
            UserStatus::Dnd,
            UserStatus::Invisible,
            UserStatus::Offline,
        ] {
            assert_eq!(UserStatus::from_wire(s.as_str()), s);
        }
        let s: UserStatus = serde_json::from_str("\"streaming\"").unwrap();
        assert_eq!(s, UserStatus::Offline);
        assert!(serde_json::from_str::<UserStatus>("1").is_err());
        assert!(!UserStatus::Invisible.is_present());
    }
}
