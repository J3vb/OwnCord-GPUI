//! Where one account stands with the status chosen on this computer. That
//! status is for every server (D-533): it goes to each account once, also to
//! one that was offline or that is signed in to later. What the account says
//! after that is newer, another device's choice included, and counts for its
//! own server only.

/// See the module.
#[derive(Debug, Default)]
pub(crate) struct ChosenStatus {
    /// When the choice in force here, or on its way, was made.
    at: Option<i64>,
    /// The last one the server took (kept over a restart).
    told: Option<i64>,
    /// The server refused the Do Not Disturb chosen here. This computer
    /// stays quiet all the same.
    quiet: Option<Quiet>,
    /// The user does not know of a refusal yet.
    refused: bool,
}

#[derive(Debug)]
struct Quiet {
    /// When it ends, Unix ms; `None` with the next choice.
    until_ms: Option<i64>,
}

impl ChosenStatus {
    /// The last run left `told`.
    pub(crate) fn after(told: Option<i64>) -> Self {
        Self {
            told,
            ..Self::default()
        }
    }

    /// A status is set. `at` is when it was chosen, `None` for the end of
    /// one. Returns `false` for a choice this account had before.
    pub(crate) fn set(&mut self, at: Option<i64>) -> bool {
        if at.is_some() {
            if at == self.told || at == self.at {
                return false;
            }
            self.at = at;
            self.quiet = None;
        }
        true
    }

    /// The last choice the server took, while a newer one still `waits` or
    /// not.
    pub(crate) fn told(&self, waits: bool) -> Option<i64> {
        self.at.filter(|_| !waits).or(self.told)
    }

    /// The server refused the status in force here for good.
    pub(crate) fn refused(&mut self, dnd: bool, until_ms: Option<i64>) {
        self.at = None;
        self.quiet = dnd.then_some(Quiet { until_ms });
    }

    /// Something the user chose was refused.
    pub(crate) fn tell(&mut self) {
        self.refused = true;
    }

    /// Whether to tell the user of a refusal: once.
    pub(crate) fn take_refusal(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    /// Whether this computer is quiet for a server that refused it.
    pub(crate) fn quiet(&self) -> bool {
        self.quiet.is_some()
    }

    /// When that ends, Unix ms.
    pub(crate) fn quiet_until(&self) -> Option<i64> {
        self.quiet.as_ref()?.until_ms
    }

    /// Ends it when its time is up.
    pub(crate) fn end_quiet(&mut self, now_ms: i64) {
        if self.quiet_until().is_some_and(|at| at <= now_ms) {
            self.quiet = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use owncord_proto::payloads::UserStatus::{self, Dnd, Idle, Online};
    use owncord_proto::{RequestId, WsErrorCode};
    use tokio::time::Instant;

    use crate::session::{PRESENCE_GAP, PresenceChange, PresenceOut};

    fn chosen(status: UserStatus, at: i64) -> PresenceChange {
        PresenceChange {
            status: Some(status),
            chosen_ms: Some(at),
            ..PresenceChange::default()
        }
    }

    fn id(n: u8) -> RequestId {
        RequestId::from_random_bytes([n; 16])
    }

    /// Sends what is due as frame `n`; the status in it.
    fn send(p: &mut PresenceOut, n: u8, now: Instant) -> Option<UserStatus> {
        let (waiting, frame) = p.take_due(now, 0)?;
        p.sent(id(n), waiting, frame.status, now);
        Some(frame.status)
    }

    /// A choice goes to an account once. It counts as taken when the server
    /// has answered, so one that was still on its way goes again after a
    /// restart, and one another device replaced does not.
    #[test]
    fn a_choice_goes_to_an_account_once() {
        let t0 = Instant::now();
        let mut p = PresenceOut::new(false, None);
        p.set(chosen(Dnd, 7));
        p.signed_in(Some(Online));
        assert_eq!(p.told(t0), None);
        assert_eq!(send(&mut p, 1, t0), Some(Dnd));
        assert_eq!(p.told(t0), None, "not answered yet");
        p.heard(Dnd, t0);
        assert_eq!(p.told(t0), Some(7));
        p.heard(Online, t0);
        p.set(chosen(Dnd, 7));
        assert_eq!(p.own(), Some(Online), "the same choice again is no news");

        let mut p = PresenceOut::new(false, None).told_before(Some(7));
        p.set(chosen(Dnd, 7));
        p.signed_in(Some(Online));
        assert_eq!((p.own(), p.due_at(t0)), (Some(Online), None));
        assert!(!p.dnd(), "another device's choice counts here");
        p.set(chosen(Dnd, 8));
        assert_eq!(send(&mut p, 1, t0), Some(Dnd));
    }

    /// The server says nothing about an Idle while another device is active:
    /// it is taken after one window. An automatic Idle is no choice.
    #[test]
    fn an_idle_without_an_answer_was_taken() {
        let t0 = Instant::now();
        let mut p = PresenceOut::new(false, None);
        p.set(chosen(Online, 1));
        p.signed_in(Some(Online));
        assert_eq!(p.told(t0), Some(1), "the account had it already");
        assert!(p.away(true));
        assert_eq!(p.told(t0), Some(1));
        assert_eq!(send(&mut p, 1, t0), Some(Idle));
        assert!(p.away(false), "back to what was chosen");
        assert_eq!(p.own(), Some(Online));

        let mut p = PresenceOut::new(false, None);
        p.set(chosen(Idle, 2));
        p.signed_in(Some(Online));
        assert_eq!(send(&mut p, 1, t0), Some(Idle));
        assert_eq!(p.told(t0 + Duration::from_secs(1)), None);
        assert_eq!(p.told(t0 + PRESENCE_GAP), Some(2));
    }

    /// A server that refuses Do Not Disturb keeps its status, the computer
    /// stays quiet for as long as was chosen, and the user hears of it once.
    /// After a restart the server is asked again.
    #[test]
    fn a_refused_do_not_disturb_is_quiet_all_the_same() {
        let t0 = Instant::now();
        let refuse = |p: &mut PresenceOut| {
            send(p, 1, t0);
            assert!((p.refused(id(1), Some(WsErrorCode::BadRequest), t0)).is_some());
        };
        let mut p = PresenceOut::new(false, None);
        p.signed_in(Some(Online));
        p.set(PresenceChange {
            until_ms: Some(60_000),
            ..chosen(Dnd, 3)
        });
        refuse(&mut p);
        assert_eq!((p.own(), p.dnd(), p.told(t0)), (Some(Online), true, None));
        assert!(p.take_refusal() && !p.take_refusal());
        p.connection_lost(t0);
        p.signed_in(Some(Online));
        assert!(p.dnd() && p.due_at(t0).is_none(), "not sent again");
        assert!(p.timer_at(t0, 0).is_some());
        p.end_timer(60_000);
        assert!(!p.dnd(), "its hour is over");

        let mut p = PresenceOut::new(false, None);
        p.signed_in(Some(Online));
        p.set(chosen(Dnd, 4));
        refuse(&mut p);
        assert!(p.dnd() && p.timer_at(t0, 0).is_none());
        p.set(chosen(Online, 5));
        assert!(!p.dnd());
    }
}
