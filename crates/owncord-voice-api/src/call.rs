//! The one call: who it belongs to, how it starts, who is in it, how it is
//! doing and why it ends.

use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use secrecy::SecretString;
use std::fmt;
use std::sync::Arc;

/// One voice join within a session. Bumped on every join and every leave, so
/// a late event for an earlier join (a `voice_moved` queued before a leave)
/// cannot act on the current call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JoinAttempt(pub u64);

impl JoinAttempt {
    /// The next attempt (saturating: 2^64 joins never happen).
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// Who a call belongs to. Every directive and output names it; the router
/// drops anything whose owner is not the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VoiceOwner {
    /// The sign-in that holds the call.
    pub session_id: SessionId,
    /// The voice channel.
    pub channel: ChannelId,
    /// The join within that session.
    pub join_attempt: JoinAttempt,
    /// The `voice_join` request the token answered.
    pub request_id: RequestId,
}

/// Where the account's one call is (section 9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallOwnership {
    /// No call on this account that this client knows of.
    #[default]
    None,
    /// This client holds the call.
    HeldHere(VoiceOwner),
    /// Another device of the account holds a call in `channel`: the UI shows
    /// "in a call on another device" with a "move call here" action; this
    /// client never sends `voice_leave` for it and never rejoins on its own.
    ElsewhereOnAccount {
        /// The channel the other device is in.
        channel: ChannelId,
    },
}

/// The E2EE role this client starts with (`voice_token.is_key_holder`). Only
/// the initial role: the holder is re-derived from the roster on every join
/// and leave (section 9.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyRole {
    /// Generates and distributes the room key.
    Holder,
    /// Receives the room key from the holder.
    Member,
}

/// A LiveKit access token: a secret (KEY-3), redacted in `Debug`.
#[derive(Clone)]
pub struct VoiceToken(pub SecretString);

impl fmt::Debug for VoiceToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("VoiceToken([redacted])")
    }
}

/// One participant's voice state (`voice_state`, roster entries).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VoiceParticipant {
    /// The voice channel.
    pub channel: ChannelId,
    /// The user.
    pub user: UserId,
    /// Self-muted.
    pub muted: bool,
    /// Self-deafened.
    pub deafened: bool,
    /// Muted by a moderator.
    pub server_muted: bool,
    /// Deafened by a moderator.
    pub server_deafened: bool,
    /// Camera on.
    pub camera: bool,
    /// Screen share on.
    pub screenshare: bool,
}

/// Why a call ended or must end.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DisconnectReason {
    /// The user left.
    UserLeft,
    /// `voice_disconnected` "Call moved to another device": sets
    /// [`CallOwnership::ElsewhereOnAccount`] and never triggers a rejoin.
    MovedToOtherDevice,
    /// The session ended (sign-out, server switch, shutdown).
    SessionEnded,
    /// The media connection was lost and could not be recovered.
    ConnectionLost,
    /// The SDK reported removal or a duplicate identity; the orchestrator
    /// waits for signalling before any rejoin.
    RemovedByServer,
    /// Another reason, as sanitised server text.
    Other(Arc<str>),
}

/// Engine connection state for the current call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineState {
    /// Joining the room.
    Connecting,
    /// In the room; `secured` once the room key is in use (E2E-5: never
    /// shown as secured before).
    Connected {
        /// Media is end-to-end encrypted with a verified key.
        secured: bool,
    },
    /// Media reconnecting.
    Reconnecting,
    /// Left the room.
    Disconnected(DisconnectReason),
}

/// What one direction of a call's media carries: sound, camera and screen
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Traffic {
    /// Media bytes in one second, over the time since the last statistics.
    pub bytes_per_sec: u32,
    /// Media packets of the streams that run now, each since it started; a
    /// stream that ends takes its packets with it.
    pub packets: u64,
    /// Every byte on the wire over the network path that carried the most;
    /// starts over when the room is connected again.
    pub total_bytes: u64,
}

/// Periodic call statistics, sent every two seconds while in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VoiceStats {
    /// Round trip to the media server, ms; `None` before the connection
    /// measured one.
    pub rtt_ms: Option<u32>,
    /// Recent audio packet loss, per mille: the worse of what this client
    /// receives and what the media server receives from it.
    pub packet_loss_permille: u16,
    /// Worst jitter of an audio stream that carried packets since the last
    /// statistics, ms, in either direction.
    pub jitter_ms: u16,
    /// From this client to the media server.
    pub sent: Traffic,
    /// From the media server to this client.
    pub received: Traffic,
    /// Outbound audio bitrate, bit/s.
    pub audio_send_bps: u32,
    /// Sound from someone else in the call was decoded since the statistics
    /// before these; not set by silence, or by gaps the decoder filled in.
    pub audio_heard: bool,
    /// The same for a picture of someone's camera or screen.
    pub video_seen: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::PeerVolume;

    #[test]
    fn volume_is_clamped_and_attempts_advance() {
        assert_eq!(PeerVolume::new(500).percent(), 200);
        assert_eq!(PeerVolume::DEFAULT.percent(), 100);
        assert_eq!(JoinAttempt(1).next(), JoinAttempt(2));
        assert_eq!(JoinAttempt(u64::MAX).next(), JoinAttempt(u64::MAX));
        assert_eq!(CallOwnership::default(), CallOwnership::None);
    }
}
