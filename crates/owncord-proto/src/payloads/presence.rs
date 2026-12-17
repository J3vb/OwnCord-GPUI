//! Presence shapes shared by `ready.members[]`, `member_join`, `presence`
//! and `presence_batch` (protocol.md "Presence", "Initial State (ready)").

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::UserId;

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

/// A game as `presence.activity` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireActivity {
    /// Game name; a blank name is no game.
    pub name: String,
    /// Start, Unix ms.
    pub started_at: i64,
}

/// A song as `presence.listening` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireListening {
    /// Title; blank is no song.
    pub title: String,
    /// Artist, may be empty or `null`.
    #[serde(default)]
    pub artist: Option<String>,
    /// Player app; blank is no song.
    pub player: String,
    /// Start, Unix ms.
    pub started_at: i64,
    /// Length, ms; 0 when unknown.
    #[serde(default)]
    pub duration_ms: u64,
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

#[cfg(test)]
mod tests {
    use super::*;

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
