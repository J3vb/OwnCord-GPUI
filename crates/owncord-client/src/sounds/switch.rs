//! The switches of the sounds in Settings (UI-37).

use super::AppSound;
use crate::settings::registry;

/// The sounds that share one switch in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundSwitch {
    /// [`AppSound::Message`].
    Message,
    /// [`AppSound::Mention`].
    Mention,
    /// [`AppSound::Ring`].
    Ring,
    /// [`AppSound::Ringback`] and [`AppSound::CallEnded`].
    Ringback,
    /// Joins, leaves and moves.
    JoinLeave,
    /// Mute and deafen, both ways.
    MuteDeafen,
    /// Push-to-talk, both ways.
    Talk,
    /// Shared screens in the call, and who watches the user's own.
    Stream,
    /// The call dropping, and coming back.
    Connection,
}

impl AppSound {
    /// The switch it answers to. A [`Self::Join`] that says the user is back
    /// in a call that dropped answers to [`SoundSwitch::Connection`].
    #[must_use]
    pub const fn switch(self) -> SoundSwitch {
        match self {
            Self::Message => SoundSwitch::Message,
            Self::Mention => SoundSwitch::Mention,
            Self::Join | Self::Leave | Self::Moved => SoundSwitch::JoinLeave,
            Self::Mute | Self::Unmute | Self::Deafen | Self::Undeafen => SoundSwitch::MuteDeafen,
            Self::TalkOn | Self::TalkOff => SoundSwitch::Talk,
            Self::StreamStart | Self::StreamEnd | Self::ViewerJoin | Self::ViewerLeave => {
                SoundSwitch::Stream
            }
            Self::ConnectionLost => SoundSwitch::Connection,
            Self::Ring => SoundSwitch::Ring,
            Self::Ringback | Self::CallEnded => SoundSwitch::Ringback,
        }
    }
}

impl SoundSwitch {
    /// Every switch, in the order Settings shows them.
    pub const ALL: [Self; 9] = [
        Self::Message,
        Self::Mention,
        Self::Ring,
        Self::Ringback,
        Self::JoinLeave,
        Self::MuteDeafen,
        Self::Talk,
        Self::Stream,
        Self::Connection,
    ];

    /// Its setting.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Message => registry::SOUND_MESSAGE,
            Self::Mention => registry::SOUND_MENTION,
            Self::Ring => registry::SOUND_RING,
            Self::Ringback => registry::SOUND_RINGBACK,
            Self::JoinLeave => registry::SOUND_JOIN_LEAVE,
            Self::MuteDeafen => registry::SOUND_MUTE_DEAFEN,
            Self::Talk => registry::SOUND_TALK,
            Self::Stream => registry::SOUND_STREAM,
            Self::Connection => registry::SOUND_CONNECTION,
        }
    }

    /// The current client's preferences for it: the one of its group, off
    /// silences it too, and its own.
    pub(crate) const fn in_current_client(self) -> (&'static str, &'static str) {
        match self {
            Self::Message => ("notificationSounds", "soundMessage"),
            Self::Mention => ("notificationSounds", "soundMention"),
            Self::Ring => ("callSounds", "soundRing"),
            Self::Ringback => ("callSounds", "soundRingback"),
            Self::JoinLeave => ("voiceSounds", "soundJoinLeave"),
            Self::MuteDeafen => ("voiceSounds", "soundMuteDeafen"),
            Self::Talk => ("voiceSounds", "soundPtt"),
            Self::Stream => ("voiceSounds", "soundStream"),
            Self::Connection => ("voiceSounds", "soundConnection"),
        }
    }

    /// What its play button plays, in order.
    #[must_use]
    pub const fn preview(self) -> &'static [AppSound] {
        use AppSound::{
            CallEnded, ConnectionLost, Deafen, Join, Leave, Mention, Message, Moved, Mute, Ring,
            Ringback, StreamEnd, StreamStart, TalkOff, TalkOn, Undeafen, Unmute, ViewerJoin,
            ViewerLeave,
        };
        match self {
            Self::Message => &[Message],
            Self::Mention => &[Mention],
            Self::Ring => &[Ring],
            Self::Ringback => &[Ringback, CallEnded],
            Self::JoinLeave => &[Join, Leave, Moved],
            Self::MuteDeafen => &[Mute, Unmute, Deafen, Undeafen],
            Self::Talk => &[TalkOn, TalkOff],
            Self::Stream => &[StreamStart, StreamEnd, ViewerJoin, ViewerLeave],
            // Coming back sounds as a join.
            Self::Connection => &[ConnectionLost, Join],
        }
    }
}
