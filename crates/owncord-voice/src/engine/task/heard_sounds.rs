//! The sounds others share in the call: which ones this client plays, and
//! how loud.

use std::sync::Arc;

use owncord_proto::UserId;
use owncord_voice_api::{PeerVolume, SoundSource, VoiceOutputKind};

use super::{Call, EngineTask, Media};
use crate::audio::Sound;
use crate::room::WantedSounds;

/// The shared sounds of one call, over its rooms.
#[derive(Default)]
pub(super) struct CallSounds {
    /// What the user plays, each at a volume above 0.
    wanted: WantedSounds,
    /// What is shared, as last told.
    told: Vec<SoundSource>,
}

impl CallSounds {
    pub(super) fn any(&self) -> bool {
        !self.wanted.is_empty()
    }

    /// Whether `user` shares a sound that is not played.
    pub(super) fn unplayed(&self, user: UserId) -> bool {
        let mut shared = self.told.iter().filter(|s| s.user == user);
        shared.any(|s| !self.wanted.contains(s))
    }
}

impl EngineTask {
    /// Plays exactly `sounds` from now on.
    pub(super) fn hear(&mut self, sounds: &[(SoundSource, PeerVolume)]) {
        for (source, volume) in sounds {
            self.audio
                .set_volume(source.user, Sound::Shared(source.sound), *volume);
        }
        let Some(call) = self.call.as_mut() else {
            return;
        };
        let audible = sounds.iter().filter(|(_, volume)| volume.percent() > 0);
        let wanted: WantedSounds = audible.map(|(source, _)| *source).collect();
        if call.sounds.wanted != wanted {
            call.sounds.wanted = wanted;
            call.want_sounds();
        }
    }

    /// The sounds shared in room `id` are these now.
    pub(super) async fn sounds_shared(&mut self, id: u64, shared: Vec<SoundSource>) {
        if self.is_live_room(id) {
            self.tell_sounds(shared).await;
        }
    }

    /// Tells the client what is shared, when that changed.
    pub(super) async fn tell_sounds(&mut self, shared: Vec<SoundSource>) {
        let Some(call) = self.call.as_mut().filter(|c| c.sounds.told != shared) else {
            return;
        };
        let owner = call.owner;
        let out = Arc::from(shared.as_slice());
        call.sounds.told = shared;
        self.emit(owner, VoiceOutputKind::SharedSounds(out)).await;
    }
}

impl Call {
    /// Asks the live room for the sounds the user plays.
    pub(super) fn want_sounds(&self) {
        if let Media::Live { room, .. } = &self.media {
            room.receive_sounds(self.sounds.wanted.clone());
        }
    }
}
