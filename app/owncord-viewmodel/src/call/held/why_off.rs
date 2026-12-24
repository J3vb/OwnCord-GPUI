//! Why the buttons for a camera, a shared screen and music are off, after
//! J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/shareGate.ts`.

use std::collections::HashMap;

use owncord_client::types::{
    CallStatus, CameraState, ChannelId, ScreenShareState, SessionId, SoundShareState,
};

use super::VoiceCall;
use crate::call::roster::VoiceRoster;

/// What the user can add to a call besides their voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallExtra {
    /// Their camera.
    Camera,
    /// A shared screen.
    Screen,
    /// Music.
    Music,
}

impl CallExtra {
    /// All of them, in the order of their buttons.
    pub const ALL: [Self; 3] = [Self::Camera, Self::Screen, Self::Music];
}

/// Why the user cannot turn a [`CallExtra`] on now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyOff {
    /// The call is still joined.
    Joining,
    /// They have no right to it in this channel, and nobody has in the AFK
    /// channel.
    NotAllowed,
    /// The channel has as many cameras and shared screens as it takes.
    VideoLimit,
}

impl VoiceCall {
    /// Why the button for `what` is off. Never while that is on: it can
    /// always be turned off.
    pub fn why_off(&self, what: CallExtra) -> Option<WhyOff> {
        let on = match what {
            CallExtra::Camera => self.camera() != CameraState::Off,
            CallExtra::Screen => self.screen() != ScreenShareState::Off,
            CallExtra::Music => self.music() != SoundShareState::Off,
        };
        if on {
            return None;
        }
        let CallStatus::Held { owner, media, .. } = &self.status else {
            return Some(WhyOff::Joining);
        };
        let allowed = match what {
            CallExtra::Camera => media.rights.camera,
            CallExtra::Screen => media.rights.screen,
            CallExtra::Music => media.rights.sound,
        };
        if !allowed {
            return Some(WhyOff::NotAllowed);
        }
        let limits = self.video_limits.get(&owner.session_id);
        let full = limits
            .and_then(|l| l.get(&owner.channel))
            .is_some_and(|limit| self.videos >= *limit);
        (full && what != CallExtra::Music).then_some(WhyOff::VideoLimit)
    }

    /// Takes how many cameras and shared screens `session`'s channels take,
    /// where there is a limit; returns whether that changed.
    pub fn set_video_limits(
        &mut self,
        session: SessionId,
        limits: HashMap<ChannelId, u32>,
    ) -> bool {
        let before = self.video_limits.insert(session, limits);
        before.as_ref() != self.video_limits.get(&session)
    }

    /// Sets how many cameras and shared screens the call's channel has;
    /// returns whether it changed.
    pub fn set_videos(&mut self, videos: u32) -> bool {
        std::mem::replace(&mut self.videos, videos) != videos
    }
}

impl VoiceRoster {
    /// How many cameras and shared screens `channel` has, as the server
    /// counts them.
    pub fn videos(&self, channel: ChannelId) -> u32 {
        let rows = self.rows().iter().filter(|r| r.channel_id == channel);
        rows.map(|r| u32::from(r.camera) + u32::from(r.screenshare))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use owncord_client::types::{CallMedia, JoinAttempt, RequestId, ShareRights, VoiceOwner};

    use super::*;
    use crate::call::held::{Moderation, OwnMic, Talk};

    fn held(media: CallMedia) -> VoiceCall {
        let owner = VoiceOwner {
            session_id: SessionId::new(1).unwrap(),
            channel: ChannelId::new(10).unwrap(),
            join_attempt: JoinAttempt(1),
            request_id: RequestId::from_random_bytes([1; 16]),
        };
        let mut call = VoiceCall::new();
        let status = CallStatus::Held {
            owner,
            media,
            moved: false,
        };
        call.set_status(status, Instant::now());
        call
    }

    /// Nobody hears who may not speak or has no microphone, whatever else
    /// keeps it closed or open; a moderator's mute says more.
    #[test]
    fn a_microphone_nobody_can_hear_is_not_open() {
        let not_allowed = CallMedia {
            listen_only: true,
            ..CallMedia::default()
        };
        let none = CallMedia {
            no_microphone: true,
            ..CallMedia::default()
        };
        for (media, want) in [
            (not_allowed, OwnMic::NotAllowed),
            (none, OwnMic::NoMicrophone),
        ] {
            let mut call = held(media);
            assert_eq!(call.own_mic(), want);
            call.set_talk(Talk::Open);
            assert_eq!(call.own_mic(), want);
            assert!(!call.view().can_talk && want.locked());
            let _ = call.controls_mut().toggle_mute(Moderation::default());
            assert_eq!(call.own_mic(), want);
            call.set_moderation(Moderation {
                muted: true,
                deafened: false,
            });
            assert_eq!(call.own_mic(), OwnMic::MutedByModerator);
        }
        // One that could not be sent: the user can still mute it.
        let mut call = held(CallMedia {
            mic_not_sent: true,
            ..CallMedia::default()
        });
        call.set_talk(Talk::Open);
        assert_eq!(call.own_mic(), OwnMic::NotSent);
        assert!(!call.view().can_talk && !call.own_mic().locked());
        let _ = call.controls_mut().toggle_mute(Moderation::default());
        assert_eq!(call.own_mic(), OwnMic::Muted);
        // The mute that came with a deafen was lifted, the deafen was not.
        let mut call = held(CallMedia::default());
        call.set_talk(Talk::Open);
        assert!(call.view().can_talk);
        call.set_moderation(Moderation {
            muted: false,
            deafened: true,
        });
        assert_eq!(call.own_mic(), OwnMic::MutedByModerator);
        assert!(!call.view().can_talk);
    }

    #[test]
    fn a_button_says_why_it_is_off() {
        let all = |call: &VoiceCall| CallExtra::ALL.map(|what| call.why_off(what));
        assert_eq!(all(&VoiceCall::new()), [Some(WhyOff::Joining); 3]);
        assert_eq!(all(&held(CallMedia::default())), [None; 3]);

        let rights = ShareRights {
            camera: false,
            screen: true,
            sound: false,
        };
        let mut call = held(CallMedia {
            rights,
            ..CallMedia::default()
        });
        let (no, full) = (Some(WhyOff::NotAllowed), Some(WhyOff::VideoLimit));
        assert_eq!(all(&call), [no, None, no]);
        let (session, channel) = call.place().unwrap();
        assert!(call.set_video_limits(session, HashMap::from([(channel, 2)])));
        assert!(!call.set_video_limits(session, HashMap::from([(channel, 2)])));
        assert!(call.set_videos(1));
        assert_eq!(all(&call), [no, None, no]);
        assert!(call.set_videos(2));
        assert_eq!(all(&call), [no, full, no]);

        // What is on can go off.
        let call = held(CallMedia {
            rights,
            camera: CameraState::On,
            music: SoundShareState::On,
            ..CallMedia::default()
        });
        assert_eq!(all(&call), [None; 3]);
    }
}
