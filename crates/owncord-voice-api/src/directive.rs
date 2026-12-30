//! What goes towards the engine: the signalling core reads from the server
//! and what the client tells the engine to do.

use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use std::sync::Arc;

use crate::call::{DisconnectReason, KeyRole, VoiceOwner, VoiceParticipant, VoiceToken};
use crate::camera::VideoSettings;
use crate::devices::{AudioProcessing, DeviceSelection, MicPreview};
use crate::screen::ScreenShare;
use crate::security::{CallSecurity, PeerAnnounce, PeerOffer};
use crate::sound::{PeerVolume, SharedSound, SoundSource, SoundTarget};

/// Signalling for the current call, produced by core from server frames and
/// routed by the client (section 9.2). Roster changes and E2EE frames keep
/// their relative order.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceInboundEvent {
    /// `voice_token`: accepted only for the one outstanding join.
    Token {
        /// The channel the token is for.
        channel: ChannelId,
        /// The `voice_join` request it answers, when the reply carries it.
        request_id: Option<RequestId>,
        /// Signalling URL as the server sent it (validated by the engine
        /// with `owncord_parse::voice::validate_voice_url`, TLS-7).
        url: Arc<str>,
        /// Pre-3.1 loopback-only direct URL; usually empty.
        direct_url: Option<Arc<str>>,
        /// The access token.
        token: VoiceToken,
        /// Initial E2EE role.
        role: KeyRole,
    },
    /// A participant joined or changed state.
    State(VoiceParticipant),
    /// A participant left a channel.
    Left {
        /// The channel.
        channel: ChannelId,
        /// The user.
        user: UserId,
    },
    /// A full roster snapshot (join, resume, `ready` diff).
    Roster {
        /// The channel.
        channel: ChannelId,
        /// Everyone in it.
        participants: Vec<VoiceParticipant>,
    },
    /// The queue to the orchestrator overflowed or a gap was seen: rebuild
    /// the call state from this snapshot (section 3.3).
    Resync {
        /// The channel.
        channel: ChannelId,
        /// Everyone in it.
        participants: Vec<VoiceParticipant>,
        /// Their latest announces, so a resync never loses a peer's key.
        announces: Vec<PeerAnnounce>,
        /// Offers may have been lost too: the engine re-announces, which
        /// makes the holder offer again.
        lost: bool,
    },
    /// This user was moved to another channel.
    Moved {
        /// The new channel.
        to: ChannelId,
    },
    /// This connection's call ended on the server side.
    Disconnected(DisconnectReason),
    /// A peer's E2EE announce.
    Announce(PeerAnnounce),
    /// A wrapped room key for this client.
    Offer(PeerOffer),
    /// `voice_speaking`: the ring a peer reports for itself; `None` hands it
    /// back to the media server's detection.
    Speaking {
        /// The peer.
        user: UserId,
        /// Lit, dark or no verdict.
        speaking: Option<bool>,
    },
}

/// A [`VoiceInboundEvent`] tagged with the session it came from.
#[derive(Debug, Clone)]
pub struct VoiceInbound {
    /// The sign-in that produced it.
    pub session_id: SessionId,
    /// The event.
    pub event: VoiceInboundEvent,
}

/// What the client tells the engine. Each names the owner it is for; the
/// engine ignores directives for an owner other than its current one.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum VoiceDirective {
    /// Join the room for `owner` with a fresh ephemeral key (section 9.4).
    /// The call starts muted and deafened: nothing is captured, published
    /// or played until the client sends [`VoiceDirective::SetMuted`] and
    /// [`VoiceDirective::SetDeafened`] for it (the orchestrator sends both
    /// right after each `Connect`).
    Connect {
        /// The call.
        owner: VoiceOwner,
        /// Signalling URL (validated by the engine, TLS-7).
        url: Arc<str>,
        /// Access token.
        token: VoiceToken,
        /// Initial E2EE role.
        initial_role: KeyRole,
        /// Devices to open.
        devices: DeviceSelection,
        /// E2EE identity and pins for this call.
        security: CallSecurity,
        /// The call goes on after it was lost with the connection: its room
        /// may take as long to come up as after a loss.
        rejoin: bool,
    },
    /// Signalling for the current call.
    Signal {
        /// The call.
        owner: VoiceOwner,
        /// The event.
        event: VoiceInboundEvent,
    },
    /// Re-announce, recompute the key holder and re-offer after a socket
    /// resume while the call is held here (section 4.5 step 7).
    Resumed {
        /// The call.
        owner: VoiceOwner,
    },
    /// Replace the access token (`voice_token_refresh`).
    RefreshToken {
        /// The call.
        owner: VoiceOwner,
        /// New token.
        token: VoiceToken,
    },
    /// The bit rate the server wants the microphone sent with
    /// (`voice_config`); used from the next publish on.
    SetMicBitrate {
        /// The call.
        owner: VoiceOwner,
        /// Bit/s, as the server sent it.
        bitrate: u32,
    },
    /// Turn the camera on or off (a call starts with it off). It comes back
    /// by itself when the media connection does.
    SetCamera {
        /// The call.
        owner: VoiceOwner,
        /// On.
        on: bool,
    },
    /// The most the server lets a person send in video, in bit/s (`0`: no
    /// limit, as a call starts).
    SetVideoCap {
        /// The call.
        owner: VoiceOwner,
        /// Bit/s.
        bps: u64,
    },
    /// Mute or unmute the microphone (a call starts muted).
    SetMuted {
        /// The call.
        owner: VoiceOwner,
        /// Muted.
        muted: bool,
    },
    /// Deafen or undeafen (a call starts deafened).
    SetDeafened {
        /// The call.
        owner: VoiceOwner,
        /// Deafened.
        deafened: bool,
    },
    /// Local playback volume of one peer.
    SetPeerVolume {
        /// The call.
        owner: VoiceOwner,
        /// The peer.
        user: UserId,
        /// Volume.
        volume: PeerVolume,
    },
    /// Local playback volumes of several peers at once: the ones saved for
    /// the call's server, sent right after its `Connect`. They need not be
    /// in the call; a peer not named plays at its last volume, or at
    /// [`PeerVolume::DEFAULT`].
    SetPeerVolumes {
        /// The call.
        owner: VoiceOwner,
        /// Each peer's volume.
        volumes: Arc<[(UserId, PeerVolume)]>,
    },
    /// Plays exactly these shared sounds from now on, each at its volume (a
    /// call starts with none). They need not be shared yet; one that is not
    /// named, or at volume 0, is not received either.
    Hear {
        /// The call.
        owner: VoiceOwner,
        /// Each sound to play.
        sounds: Arc<[(SoundSource, PeerVolume)]>,
    },
    /// Shares a sound of this computer (a call starts with none), or stops
    /// that with `None`. Another target takes the place of the one before.
    /// It comes back by itself when the media connection does.
    ShareSound {
        /// The call.
        owner: VoiceOwner,
        /// Shared as this.
        sound: SharedSound,
        /// Whose sound.
        target: Option<SoundTarget>,
    },
    /// Shares a screen or window (a call starts with none), changes how the
    /// running share is sent, or stops it with `None`. It comes back by
    /// itself when the media connection does. Its sound is a
    /// [`Self::ShareSound`] of its own.
    ShareScreen {
        /// The call.
        owner: VoiceOwner,
        /// What to share, and how.
        share: Option<ScreenShare>,
    },
    /// Whether somebody watches the shared screen (a call starts with
    /// `true`). With nobody for a while only a few pictures go out, until
    /// somebody watches again.
    ScreenWatched {
        /// The call.
        owner: VoiceOwner,
        /// Somebody does.
        watched: bool,
    },
    /// The user confirmed or removed one of `user`'s pinned keys: the engine
    /// re-reads the pins, re-checks the peer's announce, sends a new
    /// [`VoiceOutputKind::Peer`](crate::VoiceOutputKind::Peer), and stops or resumes offering to it.
    PinsChanged {
        /// The call.
        owner: VoiceOwner,
        /// The peer.
        user: UserId,
    },
    /// Switch devices (also outside a call, for the next one).
    SetDevices(DeviceSelection),
    /// Process audio like this from now on (also outside a call, for the
    /// next one). An engine starts with [`AudioProcessing::default`].
    SetProcessing(AudioProcessing),
    /// Send video like this from now on (also outside a call, for the next
    /// one). An engine starts with [`VideoSettings::default`].
    SetVideo(VideoSettings),
    /// Opens the microphone outside a call, so that
    /// [`crate::VoiceEngine::mic_level`] has something to show or the user
    /// hears themselves; nothing is sent. A call opens and closes the
    /// microphone by its own rules: muted, it stays closed.
    PreviewMicrophone(MicPreview),
    /// Try the microphones that did not open once more, without the wait.
    RetryMicrophone,
    /// Leave the room, unpublish, zeroize keys (E2E-4).
    Disconnect {
        /// The call.
        owner: VoiceOwner,
        /// Why.
        reason: DisconnectReason,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::SecretString;

    #[test]
    fn tokens_never_reach_debug() {
        let t = VoiceToken(SecretString::from("lk-jwt-sentinel"));
        let event = VoiceInboundEvent::Token {
            channel: ChannelId::new(1).unwrap(),
            request_id: None,
            url: Arc::from("/livekit"),
            direct_url: None,
            token: t.clone(),
            role: KeyRole::Member,
        };
        let shown = format!("{t:?} {event:?}");
        assert!(!shown.contains("lk-jwt-sentinel"), "{shown}");
    }
}
