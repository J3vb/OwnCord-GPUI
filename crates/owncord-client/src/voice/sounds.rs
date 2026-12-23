//! The music and screen sounds of the held call: what this user shares, and
//! what of the others they hear.
//!
//! The sound of a screen is heard while the screen is watched; music only of
//! the one person the user listens to, and the server hears who that is
//! (`voice_watch`). A call lost with the connection goes on with both when it
//! is joined again; every other call starts with neither.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use owncord_proto::{SessionId, UserId};
use owncord_voice_api::{
    PeerVolume, SharedSound, SoundSource, SoundTarget, VoiceDirective, VoiceOwner,
};

use super::{State, VoiceOrchestrator};
use crate::peer_volumes::PeerSound;

/// The sounds of the held call.
#[derive(Debug, Default)]
pub(super) struct HeldSounds {
    /// What this user shares.
    sharing: BTreeMap<SharedSound, SoundTarget>,
    /// Whose music they listen to.
    listening: Option<UserId>,
    /// How loud each sound plays, while the app runs.
    volumes: HashMap<(SessionId, SoundSource), PeerSound>,
    /// What the engine was last told to play.
    heard: Vec<(SoundSource, PeerVolume)>,
    /// The call is joined again after it was lost with the connection.
    back: bool,
}

impl HeldSounds {
    pub(super) fn listening(&self) -> Option<UserId> {
        self.listening
    }

    /// The held call ended; `lost`: with the connection, and it is joined
    /// again.
    pub(super) fn lost(&mut self, lost: bool) {
        self.back = lost;
    }

    /// A join is sent; `lost`: for a call that was lost.
    pub(super) fn joining(&mut self, lost: bool) {
        self.back &= lost;
    }

    /// A shared sound stopped by itself.
    pub(super) fn stopped(&mut self, sound: SharedSound) {
        self.sharing.remove(&sound);
    }
}

impl VoiceOrchestrator {
    /// Shares a sound of this computer in the held call, or stops that with
    /// `None`; without a call it does nothing. How it goes is in
    /// [`super::CallMedia`], and a problem comes as a
    /// [`super::VoiceNotice::SoundShare`].
    pub fn share_sound(&self, sound: SharedSound, target: Option<SoundTarget>) {
        let mut st = self.lock();
        if let Some(owner) = st.held {
            match &target {
                Some(target) => st.sounds.sharing.insert(sound, target.clone()),
                None => st.sounds.sharing.remove(&sound),
            };
            let share = VoiceDirective::ShareSound {
                owner,
                sound,
                target,
            };
            self.submit(&mut st, share);
        }
        self.release(st);
    }

    /// Listens to the music of `user` in the held call, or to nobody's.
    pub fn set_listening(&self, user: Option<UserId>) {
        let mut st = self.lock();
        if let Some(owner) = st.held {
            st.sounds.listening = user;
            self.sync_self(&mut st, owner);
            self.sync_heard(&mut st, owner);
        }
        self.release(st);
    }

    /// Changes how a shared sound of somebody on `session`'s server plays,
    /// in the held call and later ones, until the app ends.
    pub fn set_shared_sound(&self, session: SessionId, source: SoundSource, sound: PeerSound) {
        let mut st = self.lock();
        st.sounds.volumes.insert((session, source), sound);
        if let Some(owner) = st.held {
            self.sync_heard(&mut st, owner);
        }
        self.release(st);
    }

    /// How a shared sound of somebody on `session`'s server plays.
    pub fn shared_sound(&self, session: SessionId, source: SoundSource) -> PeerSound {
        let volumes = &self.lock().sounds.volumes;
        let sound = volumes.get(&(session, source));
        sound.copied().unwrap_or(PeerSound::DEFAULT)
    }

    /// Hands the engine what the user hears, when that changed.
    pub(super) fn sync_heard(&self, st: &mut State, owner: VoiceOwner) {
        let screens = st.watching.iter().map(|user| (*user, SharedSound::Stream));
        let music = st.sounds.listening.map(|user| (user, SharedSound::Music));
        let heard: Vec<_> = screens
            .chain(music)
            .map(|(user, sound)| {
                let source = SoundSource { user, sound };
                let plays = st.sounds.volumes.get(&(owner.session_id, source));
                (source, plays.map_or(PeerVolume::DEFAULT, |p| p.heard()))
            })
            .collect();
        if st.sounds.heard != heard {
            let sounds = Arc::from(heard.as_slice());
            st.sounds.heard = heard;
            self.submit(st, VoiceDirective::Hear { owner, sounds });
        }
    }

    /// A new call starts: with the sounds of the one before when that was
    /// lost, or none.
    pub(super) fn start_sounds(&self, st: &mut State, owner: VoiceOwner) {
        st.sounds.heard.clear();
        if !std::mem::take(&mut st.sounds.back) {
            st.sounds.listening = None;
            st.sounds.sharing.clear();
        }
        for (sound, target) in st.sounds.sharing.clone() {
            let target = Some(target);
            let share = VoiceDirective::ShareSound {
                owner,
                sound,
                target,
            };
            self.submit(st, share);
        }
        self.sync_heard(st, owner);
    }
}
