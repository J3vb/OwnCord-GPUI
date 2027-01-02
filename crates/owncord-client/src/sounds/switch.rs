//! The switches of the sounds in Settings (UI-37).

use super::AppSound;
use crate::settings::{GroupValues, registry};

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

/// The sounds one main switch in Settings turns off together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundGroup {
    /// The chimes of messages.
    Messages,
    /// A call that rings, either way.
    Calls,
    /// The sounds of the call the user is in.
    Voice,
}

impl SoundGroup {
    /// Every group, in the order Settings shows them.
    pub const ALL: [Self; 3] = [Self::Messages, Self::Calls, Self::Voice];

    /// The setting of its main switch.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Messages => registry::SOUNDS_MESSAGES,
            Self::Calls => registry::SOUNDS_CALLS,
            Self::Voice => registry::SOUNDS_VOICE,
        }
    }

    /// The switches under it, in the order Settings shows them.
    pub fn switches(self) -> impl Iterator<Item = SoundSwitch> {
        SoundSwitch::ALL
            .into_iter()
            .filter(move |s| s.group() == self)
    }

    /// The current client's preference for it.
    pub(crate) const fn in_current_client(self) -> &'static str {
        match self {
            Self::Messages => "notificationSounds",
            Self::Calls => "callSounds",
            Self::Voice => "voiceSounds",
        }
    }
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
        Self::Stream,
        Self::Connection,
        Self::Talk,
    ];

    /// The group whose main switch turns it off too.
    #[must_use]
    pub const fn group(self) -> SoundGroup {
        match self {
            Self::Message | Self::Mention => SoundGroup::Messages,
            Self::Ring | Self::Ringback => SoundGroup::Calls,
            Self::JoinLeave | Self::MuteDeafen | Self::Talk | Self::Stream | Self::Connection => {
                SoundGroup::Voice
            }
        }
    }

    /// Whether its sounds play as `set`, the notification settings, says:
    /// its own switch and the main one of its group are both on.
    #[must_use]
    pub fn on(self, set: &GroupValues) -> bool {
        set.bool(self.group().key()) && set.bool(self.key())
    }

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

    /// The current client's preference for it.
    pub(crate) const fn in_current_client(self) -> &'static str {
        match self {
            Self::Message => "soundMessage",
            Self::Mention => "soundMention",
            Self::Ring => "soundRing",
            Self::Ringback => "soundRingback",
            Self::JoinLeave => "soundJoinLeave",
            Self::MuteDeafen => "soundMuteDeafen",
            Self::Talk => "soundPtt",
            Self::Stream => "soundStream",
            Self::Connection => "soundConnection",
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
