//! The tab of a session that a launch started with the kept sign-in, before
//! its server said a word (UI-151, D-563). Its first dial is no lost
//! connection, so nothing is said of it until it takes long or fails. The
//! same goes for a sign-in the server refuses, while the launch replaces it.

use owncord_client::types::{ConnectionState, SessionId, TerminalReason};

use super::{ConnectionBadge, Lost, ServerEntry, ServerList, SessionEnd};

/// What a session still waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Wait {
    /// Losing the connection is news: it was up, or is waited for.
    counts: bool,
    /// The first dial runs, and not for long yet.
    fresh: bool,
    renewal: Renewal,
}

/// What a launch does when the server refuses the kept sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Renewal {
    /// Nothing: the refusal shows.
    #[default]
    None,
    /// It signs in anew.
    Ready,
    /// It does so now.
    Refused,
    /// The same, and the refused session is gone.
    Over,
}

/// What became of the kept sign-in of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptSignIn {
    /// The server did not say yet.
    Open,
    /// The server refused it.
    Refused,
    /// It works, the session ended for another reason, or its tab is gone.
    Settled,
}

/// What is left to show after a refused sign-in was not replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The tab shows its page (UI-46).
    Shown,
    /// The session ended already: its tab has nothing to show.
    Over,
}

impl Wait {
    /// What the tab says of `lost`; `reached`: the session was connected.
    pub(super) fn news(&mut self, reached: bool, lost: Option<Lost>) -> Option<Lost> {
        self.counts |= reached;
        self.fresh &= !reached && matches!(lost, None | Some(Lost::Dialling));
        if reached {
            self.renewal = Renewal::None;
        }
        lost.filter(|_| self.counts && !self.fresh)
    }
}

impl ServerEntry {
    /// Whether `state` stays unseen, as the launch replaces the sign-in, and
    /// then whether anything changed all the same.
    pub(super) fn held(&mut self, state: &ConnectionState) -> Option<bool> {
        let refused = matches!(state, ConnectionState::Terminal(TerminalReason::AuthFailed));
        let news = refused && self.wait.renewal == Renewal::Ready;
        if news {
            self.wait.renewal = Renewal::Refused;
            self.badge = ConnectionBadge::Connecting;
            self.lost = (!self.wait.fresh).then_some(Lost::Dialling);
            self.missed = None;
        }
        matches!(self.wait.renewal, Renewal::Refused | Renewal::Over).then_some(news)
    }
}

impl ServerList {
    fn of(&mut self, session: SessionId) -> Option<&mut ServerEntry> {
        self.entries.iter_mut().find(|e| e.session == Some(session))
    }

    /// `session` started with the kept sign-in before its server said a word:
    /// it is waited for, and the launch replaces a sign-in that is refused.
    pub fn wait_for(&mut self, session: SessionId) {
        if let Some(e) = self.of(session).filter(|e| !e.reached) {
            e.wait = Wait {
                counts: true,
                fresh: true,
                renewal: Renewal::Ready,
            };
        }
    }

    /// The server of `session` had its time: a first dial that still runs, or
    /// a refused sign-in that is still being replaced, is said now. Returns
    /// whether anything shown changed.
    pub fn waits_long(&mut self, session: SessionId) -> bool {
        let Some(e) = self.of(session) else {
            return false;
        };
        let runs = std::mem::take(&mut e.wait.fresh)
            && e.badge == ConnectionBadge::Connecting
            && e.wait.renewal != Renewal::None;
        if runs {
            e.lost = Some(Lost::Dialling);
        }
        runs
    }

    /// What became of the kept sign-in of `session`.
    pub fn kept_sign_in(&self, session: SessionId) -> KeptSignIn {
        match self.entry(session) {
            Some(e) if e.ended.is_none() => match e.wait.renewal {
                Renewal::Ready => KeptSignIn::Open,
                Renewal::Refused | Renewal::Over => KeptSignIn::Refused,
                Renewal::None => KeptSignIn::Settled,
            },
            _ => KeptSignIn::Settled,
        }
    }

    /// `session` ended. Whether its tab stays for the session that takes its
    /// place.
    pub(crate) fn stays_for_the_next(&mut self, session: SessionId) -> bool {
        let e = self.of(session);
        let Some(e) = e.filter(|e| e.wait.renewal == Renewal::Refused) else {
            return false;
        };
        e.wait.renewal = Renewal::Over;
        true
    }

    /// The refused sign-in of `session` was not replaced. `None` when its tab
    /// is gone.
    pub fn not_replaced(&mut self, session: SessionId) -> Option<Refusal> {
        let e = self.of(session)?;
        match std::mem::take(&mut e.wait.renewal) {
            Renewal::Refused => {
                e.badge = ConnectionBadge::Ended;
                e.lost = None;
                e.ended = Some(SessionEnd::SignedOut);
                Some(Refusal::Shown)
            }
            Renewal::Over => Some(Refusal::Over),
            Renewal::None | Renewal::Ready => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use owncord_client::types::{AttemptId, Unreached};

    use super::*;

    fn s() -> SessionId {
        SessionId::new(3).unwrap()
    }

    fn dialling(attempt: u64) -> ConnectionState {
        let attempt = AttemptId(attempt);
        ConnectionState::Connecting { attempt }
    }

    fn away() -> ConnectionState {
        ConnectionState::Reconnecting {
            failures: 1,
            retry_at: Instant::now(),
            why: Some(Unreached::Offline),
            can_retry_now: true,
        }
    }

    fn connected() -> ConnectionState {
        ConnectionState::Connected {
            attempt: AttemptId(1),
            restart_at: None,
        }
    }

    const REFUSED: ConnectionState = ConnectionState::Terminal(TerminalReason::AuthFailed);

    /// A tab the launch opened with what was kept, dialling for the first
    /// time.
    fn launched() -> ServerList {
        let mut l = ServerList::new();
        l.signed_in("chat.example", "chat.example", s());
        l.wait_for(s());
        l.set_state(s(), &dialling(1));
        l
    }

    fn shown(l: &ServerList) -> (ConnectionBadge, Option<Lost>, Option<SessionEnd>) {
        let e = l.entry(s()).unwrap();
        (e.badge, e.lost, e.ended)
    }

    const CONNECTING: (ConnectionBadge, Option<Lost>, Option<SessionEnd>) =
        (ConnectionBadge::Connecting, None, None);

    #[test]
    fn the_first_dial_is_said_only_once_it_takes_long() {
        let mut l = launched();
        assert_eq!(shown(&l), CONNECTING);
        assert!(l.waits_long(s()));
        assert_eq!(l.entry(s()).unwrap().lost, Some(Lost::Dialling));
        assert!(!l.waits_long(s()), "said once");

        // Too late: it answered in time.
        let mut l = launched();
        l.set_state(s(), &connected());
        assert!(!l.waits_long(s()));
        assert_eq!(l.entry(s()).unwrap().lost, None);
        assert_eq!(l.kept_sign_in(s()), KeptSignIn::Settled);
        // From here on a dial is one to win the connection back.
        l.set_state(s(), &dialling(2));
        assert_eq!(l.entry(s()).unwrap().lost, Some(Lost::Dialling));
    }

    /// Edge case: a start without a network says so at once, and goes on
    /// saying it while the next dials run.
    #[test]
    fn a_first_dial_that_fails_is_said_at_once() {
        let mut l = launched();
        assert!(l.set_state(s(), &away()));
        let e = l.entry(s()).unwrap();
        assert!(matches!(e.lost, Some(Lost::Waiting { .. })));
        assert_eq!(e.missed, Some(Unreached::Offline));
        l.set_state(s(), &dialling(2));
        assert_eq!(l.entry(s()).unwrap().lost, Some(Lost::Dialling));
        assert_eq!(l.kept_sign_in(s()), KeptSignIn::Open, "still waited for");
    }

    #[test]
    fn a_refused_sign_in_stays_unseen_while_it_is_replaced() {
        let mut l = launched();
        assert!(l.set_state(s(), &REFUSED), "whoever follows it hears of it");
        assert_eq!(shown(&l), CONNECTING);
        assert_eq!(l.kept_sign_in(s()), KeptSignIn::Refused);
        // Its session goes, and the tab stays for the next.
        assert!(l.stays_for_the_next(s()));
        assert!(!l.set_state(s(), &ConnectionState::Closed));
        assert_eq!(shown(&l), CONNECTING);
        let next = SessionId::new(4).unwrap();
        l.signed_in("chat.example", "chat.example", next);
        assert_eq!(l.entries().len(), 1);
        assert!(l.set_state(next, &REFUSED));
        let e = l.entry(next).unwrap();
        assert_eq!(e.ended, Some(SessionEnd::SignedOut), "replaced only once");
    }

    /// A replacement that takes long looks like a first dial that does,
    /// whether the refusal came before the server had its time or after.
    #[test]
    fn a_slow_replacement_is_said_like_a_slow_first_dial() {
        let slow = (ConnectionBadge::Connecting, Some(Lost::Dialling), None);
        for late in [false, true] {
            let mut l = launched();
            if late {
                assert!(l.waits_long(s()));
            }
            assert!(l.set_state(s(), &REFUSED));
            assert_eq!(shown(&l) == slow, late);
            l.stays_for_the_next(s());
            assert_eq!(l.waits_long(s()), !late, "said once");
            assert_eq!(shown(&l), slow);
            let next = SessionId::new(4).unwrap();
            l.signed_in("chat.example", "chat.example", next);
            assert_eq!(l.entry(next).unwrap().lost, None);
        }
        // It did not work: only the page of the tab is left.
        let mut l = launched();
        l.waits_long(s());
        l.set_state(s(), &REFUSED);
        assert_eq!(l.not_replaced(s()), Some(Refusal::Shown));
        let ended = Some(SessionEnd::SignedOut);
        assert_eq!(shown(&l), (ConnectionBadge::Ended, None, ended));
    }

    #[test]
    fn a_refusal_that_was_not_replaced_shows() {
        let mut l = launched();
        l.set_state(s(), &REFUSED);
        assert_eq!(l.not_replaced(s()), Some(Refusal::Shown));
        let ended = Some(SessionEnd::SignedOut);
        assert_eq!(shown(&l), (ConnectionBadge::Ended, None, ended));
        assert_eq!(l.kept_sign_in(s()), KeptSignIn::Settled);
        assert!(!l.stays_for_the_next(s()));

        let mut l = launched();
        l.set_state(s(), &REFUSED);
        l.stays_for_the_next(s());
        assert_eq!(l.not_replaced(s()), Some(Refusal::Over));
        l.session_ended(s());
        assert_eq!(l.not_replaced(s()), None, "the user closed the tab");
    }

    /// Only a refused sign-in is replaced, and only before the server
    /// accepted it.
    #[test]
    fn other_ends_show_at_once() {
        for reason in [TerminalReason::Banned, TerminalReason::SessionReplaced] {
            let mut l = launched();
            l.set_state(s(), &ConnectionState::Terminal(reason));
            assert_eq!(l.entry(s()).unwrap().ended, Some(SessionEnd::from(reason)));
            assert_eq!(l.kept_sign_in(s()), KeptSignIn::Settled);
        }
        let mut l = launched();
        l.set_state(s(), &connected());
        l.set_state(s(), &REFUSED);
        let ended = l.entry(s()).unwrap().ended;
        assert_eq!(ended, Some(SessionEnd::SignedOut));
    }
}
