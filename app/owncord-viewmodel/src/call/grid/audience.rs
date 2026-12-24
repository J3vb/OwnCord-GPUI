//! Who watches a shared screen and who listens to shared music.

use std::sync::Arc;

use owncord_client::types::{SessionId, UserId, VoiceWatching};

use super::{CallGrid, CallPerson};

impl CallGrid {
    /// Takes whose screens and music the others watch and hear. Whether that
    /// changed.
    pub fn set_others(&mut self, others: Arc<[VoiceWatching]>) -> bool {
        let changed = self.others != others;
        self.others = others;
        changed
    }

    /// The others in the call of whom `does` says so, after the user when
    /// `me`.
    fn who(&self, me: bool, does: impl Fn(&VoiceWatching) -> bool) -> Vec<&CallPerson> {
        let one = |p: &&CallPerson| {
            if p.me {
                return me;
            }
            self.others.iter().any(|w| w.user_id == p.user && does(w))
        };
        let mut who: Vec<_> = self.people.iter().filter(one).collect();
        who.sort_by_key(|p| !p.me);
        who
    }

    /// Who watches the screen `user` shares, the user first.
    pub fn viewers(&self, user: UserId) -> Vec<&CallPerson> {
        self.who(self.watched.contains(&user), |w| w.user_ids.contains(&user))
    }

    /// Who listens to the music `user` shares, the user first.
    pub fn listeners(&self, user: UserId) -> Vec<&CallPerson> {
        self.who(self.listening == Some(user), |w| w.music_id == Some(user))
    }

    /// Whose music the user listens to. They may have stopped sharing a
    /// moment ago.
    pub fn listening(&self) -> Option<UserId> {
        self.listening
    }

    /// Whose music the user hears now.
    pub fn hears(&self) -> Option<&CallPerson> {
        self.person(self.listening?).filter(|p| p.music)
    }

    /// [`Self::listening`], when the call is on `session`.
    pub(crate) fn hears_in(&self, session: SessionId) -> Option<UserId> {
        self.listening
            .filter(|_| self.place.is_some_and(|p| p.0 == session))
    }

    /// Listens to the music of `user`, or to nobody's. Whether that changed
    /// anything.
    pub fn listen(&mut self, user: Option<UserId>) -> bool {
        if user.is_some_and(|u| !self.person(u).is_some_and(|p| p.music && !p.me)) {
            return false;
        }
        std::mem::replace(&mut self.listening, user) != user
    }

    /// Whose music has a tile, in order.
    pub(in crate::call) fn music(&self) -> impl Iterator<Item = UserId> {
        let shares = |p: &&CallPerson| p.music && !p.me;
        self.people.iter().filter(shares).map(|p| p.user)
    }
}
