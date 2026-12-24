//! Which publication of a source (a user's microphone, their camera, a sound
//! they share) is received when the room has more than one of it.

/// One publication of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Candidate<P> {
    pub(super) sid: String,
    /// When its participant joined: after a lost connection the earlier one
    /// of the same user can still be listed.
    pub(super) joined_at: i64,
    /// Encrypted with the call's scheme.
    pub(super) encrypted: bool,
    /// Its track is here and was checked.
    pub(super) arrived: bool,
    pub(super) publication: P,
}

/// Every publication of one source, in the order they came. The newest is
/// received; the others are kept for when it ends.
#[derive(Debug)]
pub(super) struct Candidates<P>(Vec<Candidate<P>>);

/// What a change makes of the one that is received.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Turn<P> {
    /// Still there, but no longer the newest.
    pub(super) old: Option<Candidate<P>>,
    /// The newest now.
    pub(super) new: Option<Candidate<P>>,
}

impl<P> Default for Turn<P> {
    fn default() -> Self {
        Self {
            old: None,
            new: None,
        }
    }
}

impl<P> Default for Candidates<P> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<P: Clone> Candidates<P> {
    /// The one to receive: of the participant that joined last, and of those
    /// the one published last. One that is not encrypted comes after all.
    pub(super) fn newest(&self) -> Option<&Candidate<P>> {
        self.0.iter().max_by_key(|c| (c.encrypted, c.joined_at))
    }

    pub(super) fn is_newest(&self, sid: &str) -> bool {
        self.newest().is_some_and(|c| c.sid == sid)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &P> {
        self.0.iter().map(|c| &c.publication)
    }

    /// A publication appears. One that is known already stays as it is.
    pub(super) fn meet(&mut self, candidate: Candidate<P>) -> Turn<P> {
        self.change(|all| {
            if all.iter().all(|c| c.sid != candidate.sid) {
                all.push(candidate);
            }
        })
    }

    /// A publication ended.
    pub(super) fn gone(&mut self, sid: &str) -> Turn<P> {
        self.change(|all| all.retain(|c| c.sid != sid))
    }

    /// A track turned out not to be encrypted.
    pub(super) fn refuse(&mut self, sid: &str) -> Turn<P> {
        self.change(|all| {
            for c in all.iter_mut().filter(|c| c.sid == sid) {
                (c.encrypted, c.arrived) = (false, false);
            }
        })
    }

    /// A track is here and was checked.
    pub(super) fn arrived(&mut self, sid: &str) {
        for c in self.0.iter_mut().filter(|c| c.sid == sid) {
            c.arrived = true;
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Candidate<P>>)) -> Turn<P> {
        let before = self.newest().map(|c| c.sid.clone());
        change(&mut self.0);
        let new = self.newest();
        if new.map(|c| &c.sid) == before.as_ref() {
            return Turn::default();
        }
        Turn {
            old: self
                .0
                .iter()
                .find(|c| Some(&c.sid) == before.as_ref())
                .cloned(),
            new: new.cloned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(sid: &'static str, joined_at: i64, encrypted: bool) -> Candidate<&'static str> {
        Candidate {
            sid: sid.into(),
            joined_at,
            encrypted,
            arrived: false,
            publication: sid,
        }
    }

    /// Who hands over to whom.
    fn sids(turn: Turn<&'static str>) -> (Option<&'static str>, Option<&'static str>) {
        let sid = |c: Option<Candidate<_>>| c.map(|c| c.publication);
        (sid(turn.old), sid(turn.new))
    }

    #[test]
    fn the_participant_that_joined_last_is_received_in_either_order() {
        let (ghost, new) = (one("ghost", 10, true), one("new", 20, true));
        let mut all = Candidates::default();
        assert_eq!(sids(all.meet(ghost.clone())), (None, Some("ghost")));
        assert_eq!(sids(all.meet(new.clone())), (Some("ghost"), Some("new")));
        assert_eq!(sids(all.gone("ghost")), (None, None));
        assert!(all.is_newest("new"));

        let mut all = Candidates::default();
        assert_eq!(sids(all.meet(new)), (None, Some("new")));
        assert_eq!(sids(all.meet(ghost)), (None, None));
        assert!(all.is_newest("new"));
    }

    #[test]
    fn of_one_participant_the_last_published_is_received() {
        let mut all = Candidates::default();
        all.meet(one("first", 10, true));
        assert_eq!(
            sids(all.meet(one("second", 10, true))),
            (Some("first"), Some("second"))
        );
        // Reported once more: nothing changes, also not the order.
        assert_eq!(sids(all.meet(one("first", 10, true))), (None, None));
        assert!(all.is_newest("second"));
    }

    #[test]
    fn a_newer_one_that_is_not_encrypted_takes_no_place() {
        let mut all = Candidates::default();
        all.meet(one("old", 10, true));
        assert_eq!(sids(all.meet(one("clear", 20, false))), (None, None));
        assert!(all.is_newest("old"));
        // One found out when its track is here hands back.
        assert_eq!(
            sids(all.meet(one("later", 30, true))),
            (Some("old"), Some("later"))
        );
        assert_eq!(sids(all.refuse("later")), (Some("later"), Some("old")));
        // Alone, it is the newest, to be refused by who asks for it.
        all.gone("old");
        all.gone("later");
        assert!(
            all.newest()
                .is_some_and(|c| c.sid == "clear" && !c.encrypted)
        );
    }

    #[test]
    fn an_older_one_takes_over_when_the_newer_one_ends() {
        let mut all = Candidates::default();
        all.meet(one("a", 10, true));
        all.arrived("a");
        all.meet(one("b", 20, true));
        all.meet(one("c", 15, true));
        assert_eq!(sids(all.gone("b")), (None, Some("c")));
        let turn = all.gone("c");
        // It arrived before: the room does not report it again (G-643).
        assert!(turn.new.as_ref().is_some_and(|c| c.arrived));
        assert_eq!(sids(turn), (None, Some("a")));
        assert_eq!(sids(all.gone("a")), (None, None));
        assert!(all.is_empty());
    }
}
