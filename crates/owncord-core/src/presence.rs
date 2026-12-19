//! The viewer's own `presence_update` sender (UI-14). The server takes one a
//! user every 10 s and drops the rest with `RATE_LIMITED`, so changes wait
//! here: a newer choice merges into a waiting one, and a refused frame comes
//! back to wait again. The member list shows the server's own `presence`
//! echo.
//!
//! Rules as the current client's sender
//! (`Client/src/features/presence/presence.ts` in J3vb/OwnCord): one budget
//! per session, a second of slack past the server's window, a status change
//! keeps a waiting custom status, and a custom status change keeps the last
//! status the user chose.
//!
//! Auto-idle (as the current client's `lib/presence/autoIdle.ts`): the app
//! reports when the user is away ([`PresenceOut::away`]); only an Online
//! becomes an automatic Idle, and only that automatic Idle becomes Online
//! again. Do Not Disturb, Invisible and a chosen Idle are never touched, nor
//! a status another device set meanwhile.

use std::time::Duration;

use owncord_proto::payloads::{PresenceUpdate, UserStatus};
use owncord_proto::{RequestId, WsErrorCode};
use tokio::time::Instant;

/// The server's window plus a second of slack (it measures from receipt).
pub const PRESENCE_GAP: Duration = Duration::from_secs(11);

/// How long a frame the writer could not take waits before the next try.
pub const PRESENCE_RETRY: Duration = Duration::from_secs(1);

/// One change the user made: a new status, a new custom status line
/// (`""` clears it), or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresenceChange {
    /// The status chosen, `None` to keep the last one.
    pub status: Option<UserStatus>,
    /// The custom status, `None` to leave it alone.
    pub custom_status: Option<String>,
    /// The status the server last echoed, used when no status was ever
    /// chosen in this session.
    pub current: UserStatus,
}

/// Presence changes waiting for the server's budget.
#[derive(Debug, Default)]
pub struct PresenceOut {
    pending: Option<PresenceChange>,
    /// The last status the user chose that went out (or is going out).
    chosen: Option<UserStatus>,
    last_sent: Option<Instant>,
    /// No write before this (a write the writer refused).
    retry_at: Option<Instant>,
    /// Sent and not refused yet; it goes again after a lost connection.
    in_flight: Option<(RequestId, PresenceChange)>,
    /// The current Idle is the auto-idle's own, not a choice.
    auto_idle: bool,
    /// The status of the last frame sent and when, until the server echoes
    /// it or a window passes (an echo the session did not sample).
    unechoed: Option<(UserStatus, Instant)>,
}

fn merge(older: PresenceChange, newer: PresenceChange) -> PresenceChange {
    PresenceChange {
        status: newer.status.or(older.status),
        custom_status: newer.custom_status.or(older.custom_status),
        current: newer.current,
    }
}

impl PresenceOut {
    /// Queues `next`, merged into anything waiting: the newer status and the
    /// newer custom status win, each on its own.
    pub fn set(&mut self, next: PresenceChange) {
        if next.status.is_some() {
            self.auto_idle = false;
        }
        self.queue(next);
    }

    fn queue(&mut self, next: PresenceChange) {
        self.pending = Some(match self.pending.take() {
            Some(older) => merge(older, next),
            None => next,
        });
    }

    /// The status this device is about to send or sent and the server has
    /// not echoed yet, else `echoed`. A status another device set after
    /// ours went out is the echo, so it wins once it arrives.
    fn effective(&mut self, echoed: UserStatus, now: Instant) -> UserStatus {
        self.unechoed = self
            .unechoed
            .filter(|&(s, at)| s != echoed && now < at + PRESENCE_GAP);
        self.pending
            .as_ref()
            .and_then(|p| p.status)
            .or(self.unechoed.map(|(s, _)| s))
            .unwrap_or(echoed)
    }

    /// The user is `away` (no input for the auto-idle delay) or back.
    /// `echoed` is the viewer's own status as the server last sent it.
    /// Another device's manual Idle, set while this one is auto-idle, reads
    /// as ours and becomes Online on return, as in the current client.
    /// Going away turns an Online into an automatic Idle; coming back turns
    /// only that Idle into Online. A repeat is a no-op, so the app may
    /// report on every poll. Returns whether a change was queued.
    pub fn away(&mut self, away: bool, echoed: UserStatus, now: Instant) -> bool {
        let effective = self.effective(echoed, now);
        let next = if away {
            let online = |s| s == UserStatus::Online;
            (!self.auto_idle && online(effective) && online(echoed)).then_some(UserStatus::Idle)
        } else {
            // Another device's choice (an echo other than our Idle or the
            // Online it may still be catching up from) ends the claim.
            let ours = matches!(echoed, UserStatus::Idle | UserStatus::Online);
            (self.auto_idle && ours && effective == UserStatus::Idle).then_some(UserStatus::Online)
        };
        if !away {
            if self.auto_idle && next.is_none() {
                self.drop_waiting_idle();
            }
            self.auto_idle = false;
        }
        let Some(status) = next else {
            return false;
        };
        self.auto_idle = away;
        self.queue(PresenceChange {
            status: Some(status),
            custom_status: None,
            current: echoed,
        });
        true
    }

    /// The claim ended without a change of ours (another device's status
    /// is the echo): an automatic Idle still waiting for the budget must not
    /// go out over it. A waiting custom status stays.
    fn drop_waiting_idle(&mut self) {
        if let Some(p) = self.pending.as_mut()
            && p.status == Some(UserStatus::Idle)
        {
            p.status = None;
            if p.custom_status.is_none() {
                self.pending = None;
            }
        }
    }

    /// When the waiting change may go, `None` when nothing waits. A time in
    /// the past means now.
    pub fn due_at(&self, now: Instant) -> Option<Instant> {
        self.pending.as_ref()?;
        let window = self.last_sent.map_or(now, |t| t + PRESENCE_GAP);
        Some(self.retry_at.map_or(window, |r| window.max(r)))
    }

    /// Takes the waiting change when it is due, as the frame to write.
    pub fn take_due(&mut self, now: Instant) -> Option<(PresenceChange, PresenceUpdate)> {
        if self.due_at(now)? > now {
            return None;
        }
        let change = self.pending.take()?;
        let status = change.status.or(self.chosen).unwrap_or(change.current);
        let frame = PresenceUpdate {
            status,
            custom_status: change.custom_status.clone(),
        };
        Some((change, frame))
    }

    /// The frame for `change` went to the writer as `id` at `now`.
    pub fn sent(&mut self, id: RequestId, change: PresenceChange, now: Instant) {
        if let Some(s) = change.status {
            self.chosen = Some(s);
            self.unechoed = Some((s, now));
        }
        self.last_sent = Some(now);
        self.retry_at = None;
        self.in_flight = Some((id, change));
    }

    /// The writer could not take the frame: it waits again, behind any
    /// newer change, for [`PRESENCE_RETRY`] without spending the window.
    pub fn unsent(&mut self, change: PresenceChange, now: Instant) {
        self.retry_at = Some(now + PRESENCE_RETRY);
        self.requeue(change);
    }

    /// An error answered `id`. A rate-limited frame of ours waits for the
    /// next window; any other refusal is final. Returns whether `id` was
    /// ours.
    pub fn refused(&mut self, id: RequestId, code: Option<WsErrorCode>, now: Instant) -> bool {
        let Some((_, change)) = self.in_flight.take_if(|(sent, _)| *sent == id) else {
            return false;
        };
        self.unechoed = None;
        if code == Some(WsErrorCode::RateLimited) {
            self.last_sent = Some(now);
            self.requeue(change);
        }
        true
    }

    /// The connection ended: a frame not yet refused may never have
    /// reached the server, so it goes again (sending the same status twice
    /// is harmless) behind any newer change.
    pub fn connection_lost(&mut self) {
        if let Some((_, change)) = self.in_flight.take() {
            self.requeue(change);
        }
    }

    fn requeue(&mut self, older: PresenceChange) {
        self.pending = Some(match self.pending.take() {
            Some(newer) => merge(older, newer),
            None => older,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(status: Option<UserStatus>, custom: Option<&str>) -> PresenceChange {
        PresenceChange {
            status,
            custom_status: custom.map(str::to_owned),
            current: UserStatus::Online,
        }
    }

    fn frame(status: UserStatus, custom: Option<&str>) -> PresenceUpdate {
        PresenceUpdate {
            status,
            custom_status: custom.map(str::to_owned),
        }
    }

    fn id(n: u8) -> RequestId {
        RequestId::from_random_bytes([n; 16])
    }

    /// Takes the due frame and records it as sent.
    fn send(p: &mut PresenceOut, n: u8, now: Instant) -> Option<PresenceUpdate> {
        let (c, f) = p.take_due(now)?;
        p.sent(id(n), c, now);
        Some(f)
    }

    #[test]
    fn changes_inside_one_window_merge_and_go_out_once() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        assert_eq!(p.due_at(t0), None);
        p.set(change(Some(UserStatus::Idle), None));
        assert_eq!(send(&mut p, 1, t0), Some(frame(UserStatus::Idle, None)));
        // Do Not Disturb, then a custom status, inside the window: neither
        // undoes the other.
        p.set(change(Some(UserStatus::Dnd), None));
        p.set(change(None, Some("lunch")));
        assert_eq!(send(&mut p, 2, t0 + Duration::from_secs(5)), None);
        assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_GAP));
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(UserStatus::Dnd, Some("lunch")))
        );
        // A custom status alone keeps the status last chosen, not the echo.
        let t1 = t0 + PRESENCE_GAP * 2;
        p.set(change(None, Some("")));
        assert_eq!(send(&mut p, 3, t1), Some(frame(UserStatus::Dnd, Some(""))));
    }

    #[test]
    fn with_nothing_chosen_a_custom_status_keeps_the_echoed_status() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        p.set(PresenceChange {
            status: None,
            custom_status: Some("brb".into()),
            current: UserStatus::Invisible,
        });
        assert_eq!(
            send(&mut p, 1, t0),
            Some(frame(UserStatus::Invisible, Some("brb")))
        );
    }

    #[test]
    fn a_write_the_writer_refused_waits_a_second_not_a_window() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        p.set(change(Some(UserStatus::Dnd), None));
        let (c, _) = p.take_due(t0).unwrap();
        p.unsent(c, t0);
        assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_RETRY), "no spin");
        assert!(p.take_due(t0).is_none());
        assert_eq!(
            send(&mut p, 1, t0 + PRESENCE_RETRY),
            Some(frame(UserStatus::Dnd, None))
        );
    }

    #[test]
    fn a_rate_limited_frame_waits_again_behind_a_newer_change() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        p.set(change(Some(UserStatus::Dnd), Some("focus")));
        send(&mut p, 1, t0);
        assert!(
            !p.refused(id(2), Some(WsErrorCode::RateLimited), t0),
            "not ours"
        );
        let later = t0 + Duration::from_secs(1);
        assert!(p.refused(id(1), Some(WsErrorCode::RateLimited), later));
        assert_eq!(p.due_at(later), Some(later + PRESENCE_GAP));
        // A newer status waiting wins; the refused frame lends its custom
        // status.
        p.set(change(Some(UserStatus::Online), None));
        assert_eq!(
            send(&mut p, 3, later + PRESENCE_GAP),
            Some(frame(UserStatus::Online, Some("focus")))
        );
        // Any other refusal is final.
        assert!(p.refused(id(3), Some(WsErrorCode::BadRequest), later));
        assert_eq!(p.due_at(later), None);
    }

    /// Edge case 1 of F7: only an Online goes idle, and coming back undoes
    /// only the auto-idle's own Idle; a manual choice in between wins.
    #[test]
    fn auto_idle_moves_only_its_own_status() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        assert!(p.away(true, UserStatus::Online, t0));
        assert!(!p.away(true, UserStatus::Online, t0), "repeat is a no-op");
        assert_eq!(send(&mut p, 1, t0), Some(frame(UserStatus::Idle, None)));
        assert!(p.away(false, UserStatus::Idle, t0));
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(UserStatus::Online, None))
        );
        // Do Not Disturb is never made idle.
        p.set(change(Some(UserStatus::Dnd), None));
        assert!(!p.away(true, UserStatus::Dnd, t0));
        // A manual pick while auto-idle ends the claim: coming back leaves it.
        let mut p = PresenceOut::default();
        assert!(p.away(true, UserStatus::Online, t0));
        p.set(change(Some(UserStatus::Idle), None));
        assert!(!p.away(false, UserStatus::Idle, t0));
    }

    /// Edge case 2 of F7: another device set Do Not Disturb while this one
    /// was auto-idle; coming back does not undo it, and the next away does
    /// not touch it either.
    #[test]
    fn coming_back_leaves_a_status_another_device_chose() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        assert!(p.away(true, UserStatus::Online, t0));
        send(&mut p, 1, t0);
        assert!(!p.away(false, UserStatus::Dnd, t0));
        assert!(!p.away(true, UserStatus::Dnd, t0));
        assert_eq!(p.due_at(t0 + PRESENCE_GAP), None);
        // The Idle still waits for the budget behind a custom status when
        // the other device's choice arrives: it never goes out, the custom
        // status does.
        let mut p = PresenceOut::default();
        p.set(change(None, Some("lunch")));
        send(&mut p, 1, t0);
        assert!(p.away(true, UserStatus::Online, t0));
        p.set(change(None, Some("back soon")));
        assert!(!p.away(false, UserStatus::Dnd, t0));
        let sent = send(&mut p, 2, t0 + PRESENCE_GAP).unwrap();
        assert_ne!(sent.status, UserStatus::Idle);
        assert_eq!(sent.custom_status.as_deref(), Some("back soon"));
    }

    /// Once our Idle was echoed, a status set elsewhere is the truth: an
    /// Online picked on another device goes idle here again later.
    #[test]
    fn an_online_set_elsewhere_after_our_idle_goes_idle_again() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        assert!(p.away(true, UserStatus::Online, t0));
        send(&mut p, 1, t0);
        // Not echoed yet: coming back still undoes our Idle.
        let mut q = PresenceOut::default();
        assert!(q.away(true, UserStatus::Online, t0));
        send(&mut q, 1, t0);
        assert!(q.away(false, UserStatus::Online, t0));
        // Echoed, then Do Not Disturb and later Online on another device.
        assert!(!p.away(true, UserStatus::Idle, t0));
        assert!(!p.away(false, UserStatus::Dnd, t0));
        assert!(p.away(true, UserStatus::Online, t0));
    }

    #[test]
    fn a_frame_unanswered_when_the_connection_drops_goes_again() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        p.set(change(Some(UserStatus::Dnd), None));
        send(&mut p, 1, t0);
        p.set(change(None, Some("away")));
        p.connection_lost();
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(UserStatus::Dnd, Some("away")))
        );
        // Lost again with nothing newer: the same frame once more.
        p.connection_lost();
        assert_eq!(
            send(&mut p, 3, t0 + PRESENCE_GAP * 2),
            Some(frame(UserStatus::Dnd, Some("away")))
        );
    }
}
