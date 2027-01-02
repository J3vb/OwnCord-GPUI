//! Presence shapes shared by `ready.members[]`, `member_join`, `presence`
//! and `presence_batch` (protocol.md "Presence", "Initial State (ready)").

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use std::fmt;

use super::members::present;
use super::{ClientPayload, ServerPayload};
use crate::ids::{ChannelId, UserId};
use crate::{ClientMsgType, ServerMsgType};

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

/// `typing_start` (client to server): the viewer types in a channel. The
/// server answers nothing, and drops all but one per channel every 3 s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TypingStart {
    /// The channel, DM or thread.
    pub channel_id: ChannelId,
}

impl ClientPayload for TypingStart {
    const TYPE: ClientMsgType = ClientMsgType::TypingStart;
}

/// `presence_update` (client to server): the viewer's own status and,
/// when `custom_status` is set, its custom status line (`""` clears it;
/// left out, the stored text stays). The server allows one a user every
/// 10 s (protocol.md "presence_update"). Content-bearing: `Debug` prints
/// sizes.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PresenceUpdate {
    /// Online, idle, do not disturb or invisible; never offline.
    pub status: UserStatus,
    /// The custom status line, at most 128 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_status: Option<String>,
    /// Seconds after which the server clears a non-empty custom status, 60
    /// to 604,800; left out, it stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_status_expires_in: Option<i64>,
}

impl ClientPayload for PresenceUpdate {
    const TYPE: ClientMsgType = ClientMsgType::PresenceUpdate;
}

impl fmt::Debug for PresenceUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PresenceUpdate")
            .field("status", &self.status)
            .field(
                "custom_status_len",
                &self.custom_status.as_ref().map(String::len),
            )
            .finish()
    }
}

/// `activity_update` (client to server): the game the viewer plays; `null`
/// clears it. Setting one is allowed once every 10 s (protocol.md
/// "activity_update").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActivityUpdate {
    /// The game, or none.
    pub activity: Option<SharedGame>,
}

/// The game in an [`ActivityUpdate`]. Content-bearing: `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct SharedGame {
    /// Its name, 1 to 128 characters.
    pub name: String,
    /// Start, Unix ms; the server keeps it within the last 24 hours.
    pub started_at: i64,
}

impl ClientPayload for ActivityUpdate {
    const TYPE: ClientMsgType = ClientMsgType::ActivityUpdate;
}

impl fmt::Debug for SharedGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedGame")
            .field("name_len", &self.name.len())
            .field("started_at", &self.started_at)
            .finish()
    }
}

/// `listening_update` (client to server): the song the viewer listens to;
/// `null` clears it. Setting one is allowed once every 10 s, apart from the
/// game's (protocol.md "listening_update").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListeningUpdate {
    /// The song, or none.
    pub listening: Option<SharedSong>,
}

/// The song in a [`ListeningUpdate`]. Content-bearing: `Debug` prints sizes.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct SharedSong {
    /// Its title, 1 to 128 characters.
    pub title: String,
    /// Who made it, at most 128 characters; may be empty.
    pub artist: String,
    /// The app that plays it, 1 to 64 characters.
    pub player: String,
    /// Now less the position, Unix ms; the server keeps it within the last 24
    /// hours.
    pub started_at: i64,
    /// Its length, 0 when unknown.
    pub duration_ms: i64,
}

impl ClientPayload for ListeningUpdate {
    const TYPE: ClientMsgType = ClientMsgType::ListeningUpdate;
}

impl fmt::Debug for SharedSong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedSong")
            .field("title_len", &self.title.len())
            .field("started_at", &self.started_at)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_update_names_the_game_or_says_null() {
        let playing = ActivityUpdate {
            activity: Some(SharedGame {
                name: "Hades".into(),
                started_at: 7,
            }),
        };
        assert_eq!(
            serde_json::to_value(&playing).unwrap(),
            serde_json::json!({"activity": {"name": "Hades", "started_at": 7}})
        );
        assert!(!format!("{playing:?}").contains("Hades"));
        let clear = ActivityUpdate { activity: None };
        assert_eq!(
            serde_json::to_value(&clear).unwrap(),
            serde_json::json!({"activity": null})
        );
    }

    #[test]
    fn listening_update_carries_every_field_or_says_null() {
        let song = ListeningUpdate {
            listening: Some(SharedSong {
                title: "Song".into(),
                artist: String::new(),
                player: "Spotify".into(),
                started_at: 7,
                duration_ms: 0,
            }),
        };
        assert_eq!(
            serde_json::to_value(&song).unwrap(),
            serde_json::json!({"listening": {
                "title": "Song", "artist": "", "player": "Spotify",
                "started_at": 7, "duration_ms": 0
            }})
        );
        assert!(!format!("{song:?}").contains("Spotify"));
        let clear = ListeningUpdate { listening: None };
        assert_eq!(
            serde_json::to_value(&clear).unwrap(),
            serde_json::json!({"listening": null})
        );
    }

    #[test]
    fn presence_update_leaves_out_an_unset_custom_status() {
        let plain = PresenceUpdate {
            status: UserStatus::Dnd,
            custom_status: None,
            custom_status_expires_in: None,
        };
        let json = serde_json::to_value(&plain).unwrap();
        assert_eq!(json, serde_json::json!({"status": "dnd"}));
        let clear = PresenceUpdate {
            status: UserStatus::Online,
            custom_status: Some(String::new()),
            custom_status_expires_in: None,
        };
        let json = serde_json::to_value(&clear).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"status": "online", "custom_status": ""})
        );
        assert!(!format!("{plain:?}").contains("dnd\""));
    }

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
