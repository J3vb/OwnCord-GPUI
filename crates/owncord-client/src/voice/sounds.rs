//! The music and screen sounds of the held call: what this user shares, and
//! what of the others they hear.
//!
//! The sound of a screen is heard while the screen is watched; music only of
//! the one person the user listens to, and the server hears who that is
//! (`voice_watch`). A call lost with the connection goes on with both when it
//! is joined again; every other call starts with neither.

mod mutes;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use owncord_proto::{SessionId, UserId};
use owncord_voice_api::{
    PeerVolume, SharedSound, SoundSource, SoundTarget, VoiceDirective, VoiceOwner,
};

use super::{State, VoiceOrchestrator};
use crate::peer_volumes::PeerSound;

/// A sound this user shares.
#[derive(Debug)]
struct Shared {
    target: SoundTarget,
    /// It ended by itself: a lost call goes on without it. A target picked
    /// just then runs after that was said, so this may be taken back.
    ended: bool,
}

/// The sounds of the held call.
#[derive(Debug, Default)]
pub(super) struct HeldSounds {
    /// What this user shares.
    sharing: BTreeMap<SharedSound, Shared>,
    /// Whose music they listen to.
    listening: Option<UserId>,
    /// How loud each screen's sound plays that is not at the default, by
    /// server key (user ids are per server), while the app runs. How loud
    /// music plays is saved.
    screens: HashMap<(Arc<str>, UserId), PeerSound>,
    /// What the engine was last told to play.
    heard: Vec<(SoundSource, PeerVolume)>,
    /// The call is joined again after it was lost with the connection.
    back: bool,
}

impl HeldSounds {
    pub(super) fn listening(&self) -> Option<UserId> {
        self.listening
    }

    /// The held call was lost with the connection, and is joined again.
    pub(super) fn lost(&mut self) {
        self.back = true;
    }

    /// A join is sent; `lost`: for a call that was lost.
    pub(super) fn joining(&mut self, lost: bool) {
        self.back &= lost;
    }

    /// Music is shared, or once the lost call is back.
    pub(super) fn shares_music(&self) -> bool {
        let music = self.sharing.get(&SharedSound::Music);
        music.is_some_and(|s| !s.ended)
    }

    /// Music goes on once the lost call is back.
    pub(super) fn resumes_music(&self) -> bool {
        self.back && self.shares_music()
    }

    /// The engine said that a shared sound ended by itself, or runs.
    pub(super) fn runs(&mut self, sound: SharedSound, runs: bool) {
        if let Some(shared) = self.sharing.get_mut(&sound) {
            shared.ended = !runs;
        }
    }

    fn share(&mut self, sound: SharedSound, target: Option<SoundTarget>) {
        match target {
            Some(target) => {
                let ended = false;
                self.sharing.insert(sound, Shared { target, ended });
            }
            None => {
                self.sharing.remove(&sound);
            }
        }
    }
}

impl State {
    /// How `source` on `session`'s server plays.
    fn plays(&self, session: SessionId, source: SoundSource) -> PeerSound {
        let Some(saved) = self.sessions.get(&session).map(|s| &s.volumes) else {
            return PeerSound::DEFAULT;
        };
        match source.sound {
            SharedSound::Music => saved.music(source.user),
            SharedSound::Stream => {
                let of = (saved.key(), source.user);
                let sound = self.sounds.screens.get(&of).copied();
                sound.unwrap_or(PeerSound::DEFAULT)
            }
        }
    }
}

impl VoiceOrchestrator {
    /// Drops how loud the screens of `server`'s people play.
    pub(crate) fn forget_screen_volumes(&self, server: &str) {
        let screens = &mut self.lock().sounds.screens;
        screens.retain(|(key, _), _| &**key != server);
    }

    /// Shares a sound of this computer in the held call, or stops that with
    /// `None`; without a call it does nothing. While a lost call is joined
    /// again it counts for when that is back. How it goes is in
    /// [`super::CallMedia`], and a problem comes as a
    /// [`super::VoiceNotice::SoundShare`].
    pub fn share_sound(&self, sound: SharedSound, target: Option<SoundTarget>) {
        let mut st = self.lock();
        self.set_shared(&mut st, sound, target);
        self.release(st);
    }

    pub(super) fn set_shared(
        &self,
        st: &mut State,
        sound: SharedSound,
        target: Option<SoundTarget>,
    ) {
        if let Some(owner) = st.held {
            st.sounds.share(sound, target.clone());
            let share = VoiceDirective::ShareSound {
                owner,
                sound,
                target,
            };
            self.submit(st, share);
        } else if st.sounds.back {
            st.sounds.share(sound, target);
        }
    }

    /// Listens to the music of `user` in the held call, or in the lost one
    /// once it is back; or to nobody's.
    pub fn set_listening(&self, user: Option<UserId>) {
        let mut st = self.lock();
        if let Some(owner) = st.held {
            st.sounds.listening = user;
            self.sync_self(&mut st, owner);
            self.sync_heard(&mut st, owner);
        } else if st.sounds.back {
            st.sounds.listening = user;
        }
        self.release(st);
    }

    /// Changes how a shared sound of somebody on `session`'s server plays,
    /// in the held call and later ones; for a screen until the app ends.
    pub fn set_shared_sound(&self, session: SessionId, source: SoundSource, sound: PeerSound) {
        let mut st = self.lock();
        let Some(saved) = st.sessions.get(&session).map(|s| &s.volumes) else {
            return;
        };
        match source.sound {
            SharedSound::Music => saved.set_music(source.user, sound),
            SharedSound::Stream => {
                let of = (saved.key(), source.user);
                if sound == PeerSound::DEFAULT {
                    st.sounds.screens.remove(&of);
                } else {
                    st.sounds.screens.insert(of, sound);
                }
            }
        }
        if let Some(owner) = st.held {
            self.sync_heard(&mut st, owner);
        }
        self.release(st);
    }

    /// How a shared sound of somebody on `session`'s server plays.
    pub fn shared_sound(&self, session: SessionId, source: SoundSource) -> PeerSound {
        self.lock().plays(session, source)
    }

    /// Hands the engine what the user hears, when that changed.
    pub(super) fn sync_heard(&self, st: &mut State, owner: VoiceOwner) {
        if !st.sessions.contains_key(&owner.session_id) {
            return;
        }
        let screens = st.watching.iter().map(|user| (*user, SharedSound::Stream));
        let music = st.sounds.listening.map(|user| (user, SharedSound::Music));
        let heard: Vec<_> = screens
            .chain(music)
            .map(|(user, sound)| {
                let source = SoundSource { user, sound };
                (source, st.plays(owner.session_id, source).heard())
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
        st.sounds.sharing.retain(|_, shared| !shared.ended);
        let sharing = st.sounds.sharing.iter();
        let sharing: Vec<_> = sharing.map(|(s, of)| (*s, of.target.clone())).collect();
        for (sound, target) in sharing {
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
