//! DM call signalling, voice moderation and voice channel sessions
//! (protocol.md "DM Calls", "Voice Moderation", "voice_channel_session" and
//! "voice_room_warning").
//!
//! A DM call is not an object on the server: it is somebody being in that
//! DM's voice channel. `call_ring` and `call_decline` are passing signals on
//! top of it.

use super::{ClientPayload, ServerPayload};
use crate::ids::{ChannelId, UserId, zero_as_none};
use crate::{ClientMsgType, ServerMsgType};
use serde::{Deserialize, Serialize};

/// Longest voice channel status the server takes, in characters.
pub const MAX_VOICE_STATUS_CHARS: usize = 128;

/// `call_ring` (client to server): ring everyone else in a DM. The server
/// refuses it unless the sender is in the DM's voice channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CallRing {
    /// The DM.
    pub channel_id: ChannelId,
}

impl ClientPayload for CallRing {
    const TYPE: ClientMsgType = ClientMsgType::CallRing;
}

/// `call_decline` (client to server): this user does not pick up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CallDecline {
    /// The DM.
    pub channel_id: ChannelId,
}

impl ClientPayload for CallDecline {
    const TYPE: ClientMsgType = ClientMsgType::CallDecline;
}

/// `call_incoming` (server to client, direct): somebody in the DM's voice
/// channel rings.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CallIncoming {
    /// The DM.
    pub channel_id: ChannelId,
    /// Who rings.
    pub from_user: UserId,
    /// Their username.
    #[serde(default)]
    pub username: String,
}

impl std::fmt::Debug for CallIncoming {
    /// Never the name (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallIncoming")
            .field("channel_id", &self.channel_id)
            .field("from_user", &self.from_user)
            .finish_non_exhaustive()
    }
}

impl ServerPayload for CallIncoming {
    const TYPE: ServerMsgType = ServerMsgType::CallIncoming;
}

/// `call_declined` (server to client, direct): a participant does not pick
/// up; the decliner's own devices get it too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct CallDeclined {
    /// The DM.
    pub channel_id: ChannelId,
    /// Who declined.
    pub from_user: UserId,
}

impl ServerPayload for CallDeclined {
    const TYPE: ServerMsgType = ServerMsgType::CallDeclined;
}

/// `voice_mod_mute` (client to server): mute someone for everybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceModMute {
    /// Where the moderator believes the target is.
    pub channel_id: ChannelId,
    /// The target.
    pub user_id: UserId,
    /// Mute, or lift the mute.
    pub muted: bool,
}

impl ClientPayload for VoiceModMute {
    const TYPE: ClientMsgType = ClientMsgType::VoiceModMute;
}

/// `voice_mod_deafen` (client to server): deafen someone; it mutes them too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceModDeafen {
    /// Where the moderator believes the target is.
    pub channel_id: ChannelId,
    /// The target.
    pub user_id: UserId,
    /// Deafen, or lift it.
    pub deafened: bool,
}

impl ClientPayload for VoiceModDeafen {
    const TYPE: ClientMsgType = ClientMsgType::VoiceModDeafen;
}

/// `voice_mod_move` (client to server): move someone to another channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceModMove {
    /// The target.
    pub user_id: UserId,
    /// Where to.
    pub to_channel_id: ChannelId,
}

impl ClientPayload for VoiceModMove {
    const TYPE: ClientMsgType = ClientMsgType::VoiceModMove;
}

/// `voice_mod_kick` (client to server): take someone out of voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceModKick {
    /// The target.
    pub user_id: UserId,
}

impl ClientPayload for VoiceModKick {
    const TYPE: ClientMsgType = ClientMsgType::VoiceModKick;
}

/// `voice_status_set` (client to server): the status line of the voice
/// channel this client is in; empty clears it.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct VoiceStatusSet {
    /// The channel, so a text typed before a switch never lands in the next
    /// one.
    pub channel_id: ChannelId,
    /// The text.
    pub status: String,
}

impl std::fmt::Debug for VoiceStatusSet {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceStatusSet")
            .field("channel_id", &self.channel_id)
            .field("status_len", &self.status.len())
            .finish()
    }
}

impl ClientPayload for VoiceStatusSet {
    const TYPE: ClientMsgType = ClientMsgType::VoiceStatusSet;
}

/// `voice_channel_session` (server to client, sequenced broadcast), and an
/// entry of `ready.voice_channel_sessions`: since when a server voice
/// channel is in use, and its status line.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceChannelSession {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// When the session started (server clock, Unix ms); 0 when unknown.
    #[serde(default)]
    pub started_at_ms: i64,
    /// The status line; empty for none.
    #[serde(default)]
    pub status: String,
    /// Who set it; `0` with none.
    #[serde(default, deserialize_with = "zero_as_none")]
    pub status_by: Option<UserId>,
    /// Rises with every change to the channel's session, across sessions.
    #[serde(default)]
    pub rev: u64,
}

impl std::fmt::Debug for VoiceChannelSession {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceChannelSession")
            .field("channel_id", &self.channel_id)
            .field("started_at_ms", &self.started_at_ms)
            .field("status_len", &self.status.len())
            .field("rev", &self.rev)
            .finish_non_exhaustive()
    }
}

impl ServerPayload for VoiceChannelSession {
    const TYPE: ServerMsgType = ServerMsgType::VoiceChannelSession;
}

/// `voice_room_warning` (server to client, direct to administrators): a
/// voice channel is close to the largest room size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VoiceRoomWarning {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// People in it now.
    pub users: u32,
    /// The server-wide limit; 0 for none.
    #[serde(default)]
    pub limit: u32,
    /// The room size measured as safe on a small server.
    #[serde(default)]
    pub measured: u32,
}

impl ServerPayload for VoiceRoomWarning {
    const TYPE: ServerMsgType = ServerMsgType::VoiceRoomWarning;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: i64) -> ChannelId {
        ChannelId::new(id).unwrap()
    }

    fn user(id: i64) -> UserId {
        UserId::new(id).unwrap()
    }

    #[test]
    fn commands_have_the_documented_shape() {
        let json = |v: serde_json::Result<String>| v.unwrap();
        assert_eq!(
            json(serde_json::to_string(&CallRing {
                channel_id: ch(100)
            })),
            r#"{"channel_id":100}"#
        );
        assert_eq!(
            json(serde_json::to_string(&VoiceModMute {
                channel_id: ch(10),
                user_id: user(7),
                muted: true
            })),
            r#"{"channel_id":10,"user_id":7,"muted":true}"#
        );
        assert_eq!(
            json(serde_json::to_string(&VoiceModDeafen {
                channel_id: ch(10),
                user_id: user(7),
                deafened: false
            })),
            r#"{"channel_id":10,"user_id":7,"deafened":false}"#
        );
        assert_eq!(
            json(serde_json::to_string(&VoiceModMove {
                user_id: user(7),
                to_channel_id: ch(12)
            })),
            r#"{"user_id":7,"to_channel_id":12}"#
        );
        assert_eq!(
            json(serde_json::to_string(&VoiceModKick { user_id: user(7) })),
            r#"{"user_id":7}"#
        );
    }

    #[test]
    fn a_session_without_a_status_has_no_author() {
        let s: VoiceChannelSession = serde_json::from_str(
            r#"{"channel_id":10,"started_at_ms":1794657600000,"status":"","status_by":0,"rev":4}"#,
        )
        .unwrap();
        assert_eq!((s.status_by, s.rev), (None, 4));
    }

    #[test]
    fn the_doc_sample_of_a_room_warning_decodes() {
        let w: VoiceRoomWarning =
            serde_json::from_str(r#"{"channel_id":10,"users":160,"limit":200,"measured":200}"#)
                .unwrap();
        assert_eq!((w.users, w.limit, w.measured), (160, 200, 200));
    }

    #[test]
    fn texts_and_names_never_reach_debug() {
        let set = VoiceStatusSet {
            channel_id: ch(10),
            status: "sentinel".into(),
        };
        let ring: CallIncoming =
            serde_json::from_str(r#"{"channel_id":3,"from_user":2,"username":"sentinel"}"#)
                .unwrap();
        let session: VoiceChannelSession =
            serde_json::from_str(r#"{"channel_id":10,"status":"sentinel"}"#).unwrap();
        for text in [
            format!("{set:?}"),
            format!("{ring:?}"),
            format!("{session:?}"),
        ] {
            assert!(!text.contains("sentinel"), "{text}");
        }
    }
}
