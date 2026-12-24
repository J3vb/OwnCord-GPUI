//! Voice signalling frames step 1 needs for call ownership (protocol.md
//! "Voice Signaling"; architecture section 9.2): `voice_join`,
//! `voice_leave` (both directions), `voice_token`, `voice_state`,
//! `voice_moved` and `voice_disconnected`; the user's own `voice_mute` and
//! `voice_deafen`; and the E2EE and presence frames
//! of a call (protocol.md "Voice End-to-End Encryption"): `voice_e2ee_announce`
//! and `voice_e2ee_offer` (both directions), `voice_roster`, `voice_speak`
//! and `voice_watch`.

use super::{ClientPayload, ServerPayload, expose_secret_opt, is_false};
use crate::ids::{ChannelId, UserId};
use crate::{ClientMsgType, ServerMsgType, WsErrorCode};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `voice_join` (client to server). `user_initiated` is set only for a user
/// click; automatic rejoins omit it (section 9.2).
#[derive(Debug, Clone, Serialize)]
pub struct VoiceJoin {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// The user chose this join.
    #[serde(skip_serializing_if = "is_false")]
    pub user_initiated: bool,
    /// The channel's password, when the user typed one.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "expose_secret_opt"
    )]
    pub password: Option<SecretString>,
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

/// `voice_token_refresh` (client to server): asks for a fresh access token
/// for the call this socket holds; answered with a `voice_token`. The server
/// takes one a minute from a user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct VoiceTokenRefresh {}

impl ClientPayload for VoiceTokenRefresh {
    const TYPE: ClientMsgType = ClientMsgType::VoiceTokenRefresh;
}

/// `voice_config` (server to client, to a joiner): the voice channel's audio
/// settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VoiceConfig {
    /// The channel.
    pub channel_id: ChannelId,
    /// Bit rate to send the microphone with, bit/s.
    pub bitrate: u32,
    /// The server's name for that sound.
    #[serde(default)]
    pub quality: VoiceQuality,
}

/// How a server names the sound of its voice channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceQuality {
    /// The least data.
    Low,
    /// The default.
    Medium,
    /// The best sound.
    High,
    /// A name this client does not know, or none.
    #[default]
    #[serde(other)]
    Other,
}

impl ServerPayload for VoiceConfig {
    const TYPE: ServerMsgType = ServerMsgType::VoiceConfig;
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

/// `voice_token` (server to client, direct reply to `voice_join` and
/// `voice_token_refresh`). The token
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

/// Why a call ended on the server's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEnd {
    /// Another device of the account took the call (protocol.md "Connection
    /// model"): the client then shows "in a call on another device" and
    /// never rejoins.
    OtherDevice,
    /// A moderator disconnected the user.
    Moderator,
    /// The channel was deleted or archived.
    ChannelGone,
    /// The user may not be in the channel, or not come back to it.
    Refused(WsErrorCode),
    /// The server did not say, or in words this build does not know.
    Unsaid,
}

impl VoiceDisconnected {
    /// Why, from the texts the server sends as `reason`.
    pub fn end(&self) -> CallEnd {
        match self.reason.as_str() {
            "Call moved to another device" => CallEnd::OtherDevice,
            "You were disconnected from voice by a moderator" => CallEnd::Moderator,
            "This voice channel was deleted or archived" => CallEnd::ChannelGone,
            _ => CallEnd::Unsaid,
        }
    }
}

impl ServerPayload for VoiceDisconnected {
    const TYPE: ServerMsgType = ServerMsgType::VoiceDisconnected;
}

/// Longest key text kept from a peer (the server caps it at 128).
const MAX_KEY_TEXT: usize = 128;
/// Most `video_decode` entries the server relays.
const MAX_CODECS: usize = 8;

/// `voice_e2ee_announce` (server to client): a peer's ephemeral key, as
/// relayed live or replayed in `voice_roster`. Key texts are base64 and
/// parsed by the engine (`owncord-crypto`), never here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceE2eeAnnounceIn {
    /// The announcing user (stamped by the server).
    pub user_id: UserId,
    /// Ephemeral ECDH public key.
    pub public_key: String,
    /// Identity signature over the key.
    pub signature: String,
    /// The announcing device's identity key.
    #[serde(default)]
    pub identity_public_key: Option<String>,
    /// Decodable video codecs; absent or empty means `vp8`, `h264`.
    #[serde(default)]
    pub video_decode: Vec<String>,
    /// Holds two key slots.
    #[serde(default)]
    pub key_slots: bool,
    /// Unwraps v3 offers.
    #[serde(default)]
    pub bound_offers: bool,
}

impl VoiceE2eeAnnounceIn {
    /// Whether every field is within the server's limits; an announce
    /// outside them did not come from a well-behaved server and is dropped.
    pub fn within_limits(&self) -> bool {
        self.public_key.len() <= MAX_KEY_TEXT
            && self.signature.len() <= MAX_KEY_TEXT
            && self
                .identity_public_key
                .as_ref()
                .is_none_or(|k| k.len() <= MAX_KEY_TEXT)
            && self.video_decode.len() <= MAX_CODECS
            && self
                .video_decode
                .iter()
                .all(|c| (1..=16).contains(&c.len()))
    }
}

impl ServerPayload for VoiceE2eeAnnounceIn {
    const TYPE: ServerMsgType = ServerMsgType::VoiceE2eeAnnounce;
}

/// `voice_e2ee_announce` (client to server). Always carries the identity
/// key and both capability flags (section 5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceE2eeAnnounceOut {
    /// Ephemeral ECDH public key.
    pub public_key: String,
    /// Identity signature over it.
    pub signature: String,
    /// This device's identity key.
    pub identity_public_key: String,
    /// Decodable video codecs.
    pub video_decode: Vec<String>,
    /// Two key slots supported.
    pub key_slots: bool,
    /// v3 offers supported.
    pub bound_offers: bool,
}

impl ClientPayload for VoiceE2eeAnnounceOut {
    const TYPE: ClientMsgType = ClientMsgType::VoiceE2eeAnnounce;
}

/// `voice_e2ee_offer` (server to client): a wrapped room key relayed to
/// this client.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceE2eeOfferIn {
    /// The sender (stamped by the server).
    pub from_user_id: UserId,
    /// Header and ciphertext, base64.
    pub encrypted_key: String,
    /// GCM nonce, base64.
    pub iv: String,
}

impl VoiceE2eeOfferIn {
    /// Whether both texts are within the server's limits.
    pub fn within_limits(&self) -> bool {
        self.encrypted_key.len() <= MAX_KEY_TEXT && self.iv.len() <= MAX_KEY_TEXT
    }
}

impl ServerPayload for VoiceE2eeOfferIn {
    const TYPE: ServerMsgType = ServerMsgType::VoiceE2eeOffer;
}

/// `voice_e2ee_offer` (client to server): the key holder's offer to one
/// peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceE2eeOfferOut {
    /// The recipient.
    pub target_user_id: UserId,
    /// Header and ciphertext, base64.
    pub encrypted_key: String,
    /// GCM nonce, base64.
    pub iv: String,
}

impl ClientPayload for VoiceE2eeOfferOut {
    const TYPE: ClientMsgType = ClientMsgType::VoiceE2eeOffer;
}

/// One member's watch set, as `voice_watching` and `voice_roster` carry it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceWatching {
    /// The watcher.
    pub user_id: UserId,
    /// Whose screen shares it watches.
    #[serde(default)]
    pub user_ids: Vec<UserId>,
    /// Whose music it listens to.
    #[serde(default)]
    pub music_id: Option<UserId>,
}

impl ServerPayload for VoiceWatching {
    const TYPE: ServerMsgType = ServerMsgType::VoiceWatching;
}

/// `voice_roster` (server to client, direct, unsequenced): the other members
/// on a join or a resume while in voice; applied as every state, then every
/// key, then every watch set.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VoiceRosterFrame {
    /// The voice channel.
    pub channel_id: ChannelId,
    /// Other members' states (empty on a resume).
    #[serde(default)]
    pub states: Vec<super::VoiceStateRow>,
    /// Their stored announces.
    #[serde(default)]
    pub keys: Vec<VoiceE2eeAnnounceIn>,
    /// Their watch sets.
    #[serde(default)]
    pub watching: Vec<VoiceWatching>,
}

impl ServerPayload for VoiceRosterFrame {
    const TYPE: ServerMsgType = ServerMsgType::VoiceRoster;
}

/// `voice_speak` (client to server): this client's own speaking ring;
/// `None` hands it back to the media server's detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceSpeak {
    /// Lit, dark, or no verdict (`null`).
    pub speaking: Option<bool>,
}

impl ClientPayload for VoiceSpeak {
    const TYPE: ClientMsgType = ClientMsgType::VoiceSpeak;
}

/// `voice_speaking` (server to client, unsequenced): the ring another member
/// of this user's voice channel reports for itself; `None` hands it back to
/// the media server's detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct VoiceSpeaking {
    /// The member, stamped by the server.
    pub user_id: UserId,
    /// Lit, dark, or no verdict (`null`).
    #[serde(default)]
    pub speaking: Option<bool>,
}

impl ServerPayload for VoiceSpeaking {
    const TYPE: ServerMsgType = ServerMsgType::VoiceSpeaking;
}

/// `voice_mute` (client to server): this user's own microphone mute, sent
/// while a call is held so the others see it (protocol.md
/// "voice_mute / voice_deafen").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceMute {
    /// Muted.
    pub muted: bool,
}

impl ClientPayload for VoiceMute {
    const TYPE: ClientMsgType = ClientMsgType::VoiceMute;
}

/// `voice_deafen` (client to server): this user's own deafen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceDeafen {
    /// Deafened.
    pub deafened: bool,
}

impl ClientPayload for VoiceDeafen {
    const TYPE: ClientMsgType = ClientMsgType::VoiceDeafen;
}

/// `voice_camera` (client to server): this user's camera is on or off.
/// Setting what the server already has changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceCamera {
    /// On.
    pub enabled: bool,
}

impl ClientPayload for VoiceCamera {
    const TYPE: ClientMsgType = ClientMsgType::VoiceCamera;
}

/// `voice_screenshare` (client to server): this user's screen is shared or
/// not. Setting what the server already has changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct VoiceScreenshare {
    /// Shared.
    pub enabled: bool,
}

impl ClientPayload for VoiceScreenshare {
    const TYPE: ClientMsgType = ClientMsgType::VoiceScreenshare;
}

/// `voice_watch` (client to server): the whole watch set, idempotent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceWatch {
    /// Watched screen sharers (at most 16).
    pub user_ids: Vec<UserId>,
    /// The music sharer listened to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music_id: Option<UserId>,
}

impl ClientPayload for VoiceWatch {
    const TYPE: ClientMsgType = ClientMsgType::VoiceWatch;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_shape_omits_false_flag() {
        let j = VoiceJoin {
            channel_id: ChannelId::new(3).unwrap(),
            user_initiated: false,
            password: None,
        };
        assert_eq!(serde_json::to_string(&j).unwrap(), r#"{"channel_id":3}"#);
        let j = VoiceJoin {
            user_initiated: true,
            password: Some("sentinel-word".into()),
            ..j
        };
        assert_eq!(
            serde_json::to_string(&j).unwrap(),
            r#"{"channel_id":3,"user_initiated":true,"password":"sentinel-word"}"#
        );
        assert!(!format!("{j:?}").contains("sentinel-word"));
        assert_eq!(serde_json::to_string(&VoiceLeaveRequest {}).unwrap(), "{}");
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
    fn the_reasons_the_server_ends_a_call_with_are_recognised() {
        for (reason, end) in [
            ("Call moved to another device", CallEnd::OtherDevice),
            (
                "You were disconnected from voice by a moderator",
                CallEnd::Moderator,
            ),
            (
                "This voice channel was deleted or archived",
                CallEnd::ChannelGone,
            ),
            ("Something new", CallEnd::Unsaid),
        ] {
            let d: VoiceDisconnected =
                serde_json::from_value(serde_json::json!({"channel_id": 3, "reason": reason}))
                    .unwrap();
            assert_eq!(d.end(), end);
        }
    }

    #[test]
    fn e2ee_frames_round_the_wire() {
        let a: VoiceE2eeAnnounceIn = serde_json::from_str(
            r#"{"user_id":2,"public_key":"QUJD","signature":"REVG","key_slots":true}"#,
        )
        .unwrap();
        assert!(a.key_slots && !a.bound_offers && a.video_decode.is_empty());
        assert!(a.within_limits());
        let long = VoiceE2eeAnnounceIn {
            public_key: "A".repeat(129),
            ..a
        };
        assert!(!long.within_limits());
        let out = VoiceE2eeAnnounceOut {
            public_key: "QUJD".into(),
            signature: "REVG".into(),
            identity_public_key: "R0hJ".into(),
            video_decode: vec!["vp8".into()],
            key_slots: true,
            bound_offers: true,
        };
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"public_key":"QUJD","signature":"REVG","identity_public_key":"R0hJ","video_decode":["vp8"],"key_slots":true,"bound_offers":true}"#
        );
        assert_eq!(
            serde_json::to_string(&VoiceSpeak { speaking: None }).unwrap(),
            r#"{"speaking":null}"#
        );
        let w = VoiceWatch {
            user_ids: vec![UserId::new(2).unwrap()],
            music_id: None,
        };
        assert_eq!(serde_json::to_string(&w).unwrap(), r#"{"user_ids":[2]}"#);
        let r: VoiceRosterFrame = serde_json::from_str(
            r#"{"channel_id":10,"states":[],"keys":[{"user_id":2,"public_key":"QUJD","signature":"REVG"}],"watching":[{"user_id":2,"user_ids":[5]}]}"#,
        )
        .unwrap();
        assert_eq!(r.keys.len(), 1);
        assert_eq!(r.watching[0].user_ids, vec![UserId::new(5).unwrap()]);
    }
}
