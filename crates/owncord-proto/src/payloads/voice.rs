//! Voice signalling frames step 1 needs for call ownership (protocol.md
//! "Voice Signaling"; architecture section 9.2): `voice_join`,
//! `voice_leave` (both directions), `voice_token`, `voice_state`,
//! `voice_moved` and `voice_disconnected`.

use super::{ClientPayload, ServerPayload, is_false};
use crate::ids::{ChannelId, UserId};
use crate::{ClientMsgType, ServerMsgType};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `voice_join` (client to server). `user_initiated` is set only for a user
/// click; automatic rejoins omit it (section 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceJoin {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// The user chose this join.
    #[serde(skip_serializing_if = "is_false")]
    pub user_initiated: bool,
}

impl ClientPayload for VoiceJoin {
    const TYPE: ClientMsgType = ClientMsgType::VoiceJoin;
}

/// `voice_leave` (client to server): ends only the membership this socket
/// holds. Sent only while the call is held here (section 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct VoiceLeaveRequest {}

impl ClientPayload for VoiceLeaveRequest {
    const TYPE: ClientMsgType = ClientMsgType::VoiceLeave;
}

/// `voice_leave` (server to client, sequenced broadcast): a user left a
/// voice channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VoiceLeft {
    /// The channel left.
    pub channel_id: ChannelId,
    /// Who left.
    pub user_id: UserId,
}

impl ServerPayload for VoiceLeft {
    const TYPE: ServerMsgType = ServerMsgType::VoiceLeave;
}

/// `voice_token` (server to client, direct reply to `voice_join`). The token
/// is a secret: `Debug` never prints it.
#[derive(Deserialize)]
pub struct VoiceTokenFrame {
    /// The channel joined.
    pub channel_id: ChannelId,
    /// The LiveKit access token.
    pub token: SecretString,
    /// Signalling URL or path (validated by the engine, TLS-7).
    pub url: String,
    /// Loopback-only direct URL; empty or absent otherwise.
    #[serde(default)]
    pub direct_url: Option<String>,
    /// Initial E2EE role.
    #[serde(default)]
    pub is_key_holder: bool,
}

impl ServerPayload for VoiceTokenFrame {
    const TYPE: ServerMsgType = ServerMsgType::VoiceToken;
}

impl fmt::Debug for VoiceTokenFrame {
    /// Channel and role only: never the token or the URL (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceTokenFrame")
            .field("channel_id", &self.channel_id)
            .field("is_key_holder", &self.is_key_holder)
            .finish_non_exhaustive()
    }
}

/// `voice_state` (server to client): one participant's state; sequenced as a
/// broadcast, unsequenced when relayed to a joiner.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct VoiceStateFrame(pub super::VoiceStateRow);

impl ServerPayload for VoiceStateFrame {
    const TYPE: ServerMsgType = ServerMsgType::VoiceState;
}

/// `voice_moved` (server to client, direct): this user was moved.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceMoved {
    /// The channel to join next.
    pub to_channel_id: ChannelId,
    /// The moderator who moved the user, when there was one.
    #[serde(default)]
    pub by_user_id: Option<UserId>,
    /// `afk`, `temp_room`, or absent for a moderator move.
    #[serde(default)]
    pub reason: Option<String>,
}

impl ServerPayload for VoiceMoved {
    const TYPE: ServerMsgType = ServerMsgType::VoiceMoved;
}

/// `voice_disconnected` (server to client, direct): this connection's call
/// ended on the server side.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceDisconnected {
    /// The channel of the ended call.
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// Server text (shown only after sanitising).
    #[serde(default)]
    pub reason: String,
}

impl VoiceDisconnected {
    /// The reason text the server sends when another device of the account
    /// took the call (protocol.md "Connection model").
    pub const MOVED_TO_OTHER_DEVICE: &'static str = "Call moved to another device";

    /// Whether the call moved to another device of this account: the client
    /// then shows "in a call on another device" and never rejoins.
    pub fn is_moved_to_other_device(&self) -> bool {
        self.reason == Self::MOVED_TO_OTHER_DEVICE
    }
}

impl ServerPayload for VoiceDisconnected {
    const TYPE: ServerMsgType = ServerMsgType::VoiceDisconnected;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_shape_omits_false_flag() {
        let j = VoiceJoin {
            channel_id: ChannelId::new(3).unwrap(),
            user_initiated: false,
        };
        assert_eq!(serde_json::to_string(&j).unwrap(), r#"{"channel_id":3}"#);
        let j = VoiceJoin {
            user_initiated: true,
            ..j
        };
        assert_eq!(
            serde_json::to_string(&j).unwrap(),
            r#"{"channel_id":3,"user_initiated":true}"#
        );
        assert_eq!(
            serde_json::to_string(&VoiceLeaveRequest {}).unwrap(),
            "{}"
        );
    }

    #[test]
    fn token_never_reaches_debug() {
        let t: VoiceTokenFrame = serde_json::from_str(
            r#"{"channel_id":3,"token":"sentinel-token","url":"/livekit","is_key_holder":true}"#,
        )
        .unwrap();
        assert!(!format!("{t:?}").contains("sentinel-token"));
    }

    #[test]
    fn moved_to_other_device_is_recognised() {
        let d: VoiceDisconnected = serde_json::from_str(
            r#"{"channel_id":3,"reason":"Call moved to another device"}"#,
        )
        .unwrap();
        assert!(d.is_moved_to_other_device());
    }
}
