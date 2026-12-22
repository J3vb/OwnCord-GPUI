//! The viewer's own status: what this device shows for it, and the
//! `presence_update` sender (UI-14). The server takes one a user every 10 s
//! and drops the rest with `RATE_LIMITED`, so changes wait here: a newer
//! choice merges into a waiting one, and a refused frame comes back to wait
//! again.
//!
//! Rules as the current client's sender
//! (`Client/src/features/presence/presence.ts` in J3vb/OwnCord): one budget
//! per session, a second of slack past the server's window, and a status
//! change keeps a waiting custom status.
//!
//! Whose status counts (as the current client's `statusTimer.ts` and
//! `lib/presence/statusAgreement.ts`): a change made here is shown at once
//! and holds until the server has answered it. After that every status the
//! server reports is the account's, another device's choice included, and
//! nothing here puts an older one back over it.
//!
//! Auto-idle (as `lib/presence/autoIdle.ts`): the app reports when the user
//! is away ([`PresenceOut::away`]); only an Online becomes an automatic
//! Idle, and only that automatic Idle becomes Online again. Do Not Disturb,
//! Invisible and a chosen Idle are never touched, nor a status another
//! device set meanwhile. An Idle the server reports at sign-in that was not
//! chosen here is some device's automatic one, so it ends like ours.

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
    /// The status chosen, `None` to keep the one in force.
    pub status: Option<UserStatus>,
    /// The custom status, `None` to leave it alone.
    pub custom_status: Option<String>,
}

/// A change on its way out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    change: PresenceChange,
    /// The status is the auto-idle's, not a choice: it gives way to a
    /// choice made on another device.
    auto: bool,
}

/// The last frame written.
#[derive(Debug)]
struct Sent {
    id: RequestId,
    waiting: Waiting,
    /// The status in the frame.
    status: UserStatus,
    at: Instant,
    /// The server reported this status since.
    answered: bool,
    /// Another status the server reported meanwhile: an older frame still
    /// on its way, or another device's choice.
    other: Option<UserStatus>,
}

/// The viewer's own status and the changes waiting for the server's budget.
#[derive(Debug, Default)]
pub struct PresenceOut {
    pending: Option<Waiting>,
    sent: Option<Sent>,
    last_sent: Option<Instant>,
    /// No write before this (a write the writer refused).
    retry_at: Option<Instant>,
    /// The status the server last reported for the account.
    server: Option<UserStatus>,
    /// The status set here, while it holds over `server`.
    mine: Option<UserStatus>,
    /// The Idle in force is an automatic one, not a choice.
    auto_idle: bool,
    /// The Idle in force was chosen here. Kept over a restart, because the
    /// server does not tell a chosen Idle from an automatic one.
    idle_chosen: bool,
    /// What the app last said about the user being away.
    away: Option<bool>,
}

fn merge(older: Waiting, newer: Waiting) -> Waiting {
    Waiting {
        auto: if newer.change.status.is_some() {
            newer.auto
        } else {
            older.auto
        },
        change: PresenceChange {
            status: newer.change.status.or(older.change.status),
            custom_status: newer.change.custom_status.or(older.change.custom_status),
        },
    }
}

/// Statuses an automatic change may replace: it only moves between them.
fn is_auto(status: UserStatus) -> bool {
    matches!(status, UserStatus::Online | UserStatus::Idle)
}

impl PresenceOut {
    /// The sender of a session whose last run left `idle_chosen`.
    #[must_use]
    pub fn new(idle_chosen: bool) -> Self {
        Self {
            idle_chosen,
            ..Self::default()
        }
    }

    /// The status this device shows for the viewer, `None` until the
    /// server reported one.
    #[must_use]
    pub fn own(&self) -> Option<UserStatus> {
        self.mine.or(self.server)
    }

    /// Whether the Idle in force was chosen here (kept over a restart).
    #[must_use]
    pub fn idle_chosen(&self) -> bool {
        self.idle_chosen
    }

    /// Queues `next`, merged into anything waiting: the newer status and the
    /// newer custom status win, each on its own.
    pub fn set(&mut self, next: PresenceChange) {
        if let Some(s) = next.status {
            self.auto_idle = false;
            self.idle_chosen = s == UserStatus::Idle;
            self.mine = Some(s);
        }
        self.queue(Waiting {
            change: next,
            auto: false,
        });
    }

    fn queue(&mut self, next: Waiting) {
        self.pending = Some(match self.pending.take() {
            Some(older) => merge(older, next),
            None => next,
        });
    }

    fn requeue(&mut self, older: Waiting) {
        self.pending = Some(match self.pending.take() {
            Some(newer) => merge(older, newer),
            None => older,
        });
    }

    fn queue_auto(&mut self, status: UserStatus) {
        self.mine = Some(status);
        self.queue(Waiting {
            change: PresenceChange {
                status: Some(status),
                custom_status: None,
            },
            auto: true,
        });
    }

    fn pending_status(&self) -> Option<UserStatus> {
        self.pending.as_ref()?.change.status
    }

    /// Takes the status out of the waiting change; a waiting custom status
    /// stays.
    fn drop_pending_status(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            p.change.status = None;
            p.auto = false;
            if p.change.custom_status.is_none() {
                self.pending = None;
            }
        }
    }

    /// The server's `status` is the account's now.
    fn adopt(&mut self, status: UserStatus) {
        self.mine = None;
        if status != UserStatus::Idle {
            self.idle_chosen = false;
        }
        if !is_auto(status) {
            self.auto_idle = false;
        }
    }

    /// An automatic change still waiting or on its way gives way to a
    /// status chosen on another device.
    fn yield_auto(&mut self, status: UserStatus) {
        if is_auto(status) {
            return;
        }
        if self.pending.as_ref().is_some_and(|p| p.auto) {
            self.drop_pending_status();
        }
        if let Some(w) = self.sent.as_mut().map(|s| &mut s.waiting)
            && w.auto
        {
            w.change.status = None;
            w.auto = false;
        }
    }

    /// The server reported `status` for the viewer on a live socket (a
    /// presence frame or `ready`). Offline is what a user is to others
    /// while invisible or gone, never a choice of theirs.
    pub fn heard(&mut self, status: UserStatus, now: Instant) {
        if status == UserStatus::Offline {
            return;
        }
        self.server = Some(status);
        self.yield_auto(status);
        if let Some(s) = self.sent.as_mut().filter(|s| !s.answered) {
            if s.status == status {
                s.answered = true;
                s.other = None;
            } else if s.waiting.change.status.is_some() {
                if now < s.at + PRESENCE_GAP {
                    s.other = Some(status);
                    return;
                }
                self.sent = None;
            }
        }
        if self.pending_status().is_none() {
            self.adopt(status);
        }
    }

    /// Whether the server named the viewer's status on this sign-in.
    pub fn reported(&self) -> bool {
        self.server.is_some()
    }

    /// `auth_ok` reported `status` for the viewer (`None` when it named
    /// none). A change this server has not answered goes out over it; any
    /// other difference is another device's choice and is taken over here.
    pub fn signed_in(&mut self, status: Option<UserStatus>) {
        self.server = status.filter(|s| *s != UserStatus::Offline);
        let Some(status) = self.server else {
            return;
        };
        self.yield_auto(status);
        if self.pending_status() == Some(status) {
            // It arrived before the last socket went.
            self.drop_pending_status();
            self.mine = None;
        }
        if self.pending_status().is_some() {
            return;
        }
        self.adopt(status);
        if status == UserStatus::Idle && !self.idle_chosen {
            self.auto_idle = true;
            if self.away == Some(false) {
                self.away(false);
            }
        }
    }

    /// The user is `away` (no input for the auto-idle delay) or back.
    /// Another device's manual Idle reads as automatic and becomes Online on
    /// return, as in the current client. Going away turns an Online into an
    /// automatic Idle; coming back turns only that Idle into Online. A
    /// repeat is a no-op, so the app may report on every poll. Returns
    /// whether a change was queued.
    pub fn away(&mut self, away: bool) -> bool {
        self.away = Some(away);
        let Some(own) = self.own() else {
            return false;
        };
        if away {
            let online = UserStatus::Online;
            if own != online || self.server != Some(online) {
                return false;
            }
            self.auto_idle = true;
            self.queue_auto(UserStatus::Idle);
            return true;
        }
        // An Online may be another device's: this connection is idle still.
        let undo = std::mem::take(&mut self.auto_idle) && is_auto(own);
        if undo {
            self.queue_auto(UserStatus::Online);
        }
        undo
    }

    /// A frame the server has had its window to answer: another status
    /// reported since is the account's. An Idle gets no answer while
    /// another device is active, so silence means it was taken; any other
    /// status is always answered and stays open.
    fn expire(&mut self, now: Instant) {
        let Some(s) = self
            .sent
            .as_ref()
            .filter(|s| !s.answered && now >= s.at + PRESENCE_GAP)
        else {
            return;
        };
        let other = s.other;
        if other.is_some() || s.status == UserStatus::Idle {
            self.sent = None;
        }
        if let Some(status) = other
            && self.pending_status().is_none()
        {
            self.adopt(status);
        }
    }

    fn send_at(&self, now: Instant) -> Option<Instant> {
        self.pending.as_ref()?;
        self.own()?;
        let window = self.last_sent.map_or(now, |t| t + PRESENCE_GAP);
        Some(self.retry_at.map_or(window, |r| window.max(r)))
    }

    /// When [`Self::take_due`] has something to do, `None` when nothing
    /// waits. A time in the past means now.
    pub fn due_at(&self, now: Instant) -> Option<Instant> {
        let settle = self
            .sent
            .as_ref()
            .filter(|s| !s.answered && s.other.is_some())
            .map(|s| s.at + PRESENCE_GAP);
        self.send_at(now).into_iter().chain(settle).min()
    }

    /// Takes the waiting change when it is due, as the frame to write.
    pub fn take_due(&mut self, now: Instant) -> Option<(Waiting, PresenceUpdate)> {
        self.expire(now);
        if self.send_at(now)? > now {
            return None;
        }
        let own = self.own()?;
        let waiting = self.pending.take()?;
        let frame = PresenceUpdate {
            status: waiting.change.status.unwrap_or(own),
            custom_status: waiting.change.custom_status.clone(),
        };
        Some((waiting, frame))
    }

    /// The frame for `waiting`, with `status`, went to the writer as `id`
    /// at `now`.
    pub fn sent(&mut self, id: RequestId, waiting: Waiting, status: UserStatus, now: Instant) {
        self.last_sent = Some(now);
        self.retry_at = None;
        self.sent = Some(Sent {
            id,
            waiting,
            status,
            at: now,
            answered: false,
            other: None,
        });
    }

    /// The writer could not take the frame: it waits again, behind any
    /// newer change, for [`PRESENCE_RETRY`] without spending the window.
    pub fn unsent(&mut self, waiting: Waiting, now: Instant) {
        self.retry_at = Some(now + PRESENCE_RETRY);
        self.requeue(waiting);
    }

    /// An error answered `id`. A rate-limited frame of ours waits for the
    /// next window; any other refusal is final, and the status the server
    /// holds is shown again. Returns whether `id` was ours.
    pub fn refused(&mut self, id: RequestId, code: Option<WsErrorCode>, now: Instant) -> bool {
        let Some(sent) = self.sent.take_if(|s| s.id == id) else {
            return false;
        };
        let status = sent.waiting.change.status;
        let newest = status.is_some() && self.pending_status().is_none();
        if code == Some(WsErrorCode::RateLimited) {
            self.last_sent = Some(now);
            if newest {
                self.mine = status;
            }
            if status.is_some() || sent.waiting.change.custom_status.is_some() {
                self.requeue(sent.waiting);
            }
        } else if newest {
            self.mine = None;
            self.idle_chosen &= self.server == Some(UserStatus::Idle);
        }
        true
    }

    /// The connection ended: a frame the server has not answered may never
    /// have reached it, so it goes again behind any newer change.
    pub fn connection_lost(&mut self, now: Instant) {
        self.expire(now);
        if let Some(sent) = self.sent.take()
            && !sent.answered
            && (sent.waiting.change.status.is_some() || sent.waiting.change.custom_status.is_some())
        {
            self.requeue(sent.waiting);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use UserStatus::{Dnd, Idle, Invisible, Online};

    fn change(status: Option<UserStatus>, custom: Option<&str>) -> PresenceChange {
        PresenceChange {
            status,
            custom_status: custom.map(str::to_owned),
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

    /// A signed-in sender; the account's status is `status`.
    fn signed_in(status: UserStatus) -> PresenceOut {
        let mut p = PresenceOut::default();
        p.signed_in(Some(status));
        p
    }

    /// Takes the due frame and records it as sent.
    fn send(p: &mut PresenceOut, n: u8, now: Instant) -> Option<PresenceUpdate> {
        let (w, f) = p.take_due(now)?;
        p.sent(id(n), w, f.status, now);
        Some(f)
    }

    #[test]
    fn changes_inside_one_window_merge_and_go_out_once() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        assert_eq!(p.due_at(t0), None);
        p.set(change(Some(Idle), None));
        assert_eq!(p.own(), Some(Idle), "shown at once");
        assert_eq!(send(&mut p, 1, t0), Some(frame(Idle, None)));
        // Do Not Disturb, then a custom status, inside the window: neither
        // undoes the other.
        p.set(change(Some(Dnd), None));
        p.set(change(None, Some("lunch")));
        assert_eq!(send(&mut p, 2, t0 + Duration::from_secs(5)), None);
        assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_GAP));
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(Dnd, Some("lunch")))
        );
        // A custom status alone keeps the status in force.
        let t1 = t0 + PRESENCE_GAP * 2;
        p.set(change(None, Some("")));
        assert_eq!(send(&mut p, 3, t1), Some(frame(Dnd, Some(""))));
    }

    #[test]
    fn a_custom_status_goes_with_the_status_another_device_chose() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        p.set(change(Some(Online), None));
        send(&mut p, 1, t0);
        p.heard(Online, t0);
        p.heard(Invisible, t0);
        p.set(change(None, Some("brb")));
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(Invisible, Some("brb")))
        );
    }

    #[test]
    fn a_write_the_writer_refused_waits_a_second_not_a_window() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        p.set(change(Some(Dnd), None));
        let (w, _) = p.take_due(t0).unwrap();
        p.unsent(w, t0);
        assert_eq!(p.due_at(t0), Some(t0 + PRESENCE_RETRY), "no spin");
        assert!(p.take_due(t0).is_none());
        assert_eq!(send(&mut p, 1, t0 + PRESENCE_RETRY), Some(frame(Dnd, None)));
    }

    #[test]
    fn a_rate_limited_frame_waits_again_behind_a_newer_change() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        p.set(change(Some(Dnd), Some("focus")));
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
        p.set(change(Some(Online), None));
        assert_eq!(
            send(&mut p, 3, later + PRESENCE_GAP),
            Some(frame(Online, Some("focus")))
        );
        // Any other refusal is final: the server's status shows again.
        p.set(change(Some(Invisible), None));
        send(&mut p, 4, later + PRESENCE_GAP * 2);
        assert!(p.refused(id(4), Some(WsErrorCode::BadRequest), later));
        assert_eq!(p.due_at(later), None);
        assert_eq!(p.own(), Some(Online));
    }

    #[test]
    fn auto_idle_moves_only_its_own_status() {
        let t0 = Instant::now();
        let mut p = PresenceOut::default();
        assert!(!p.away(true), "nothing moves before the server's word");
        p.signed_in(Some(Online));
        assert!(p.away(true));
        assert!(!p.away(true), "repeat is a no-op");
        assert_eq!(send(&mut p, 1, t0), Some(frame(Idle, None)));
        // Coming back undoes our Idle, answered or not.
        assert!(p.away(false));
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(Online, None))
        );
        // Do Not Disturb is never made idle.
        p.set(change(Some(Dnd), None));
        assert!(!p.away(true));
        // A manual pick while auto-idle ends the claim: coming back leaves it.
        let mut p = signed_in(Online);
        assert!(p.away(true));
        p.set(change(Some(Idle), None));
        assert!(!p.away(false));
        assert_eq!(p.own(), Some(Idle));
    }

    /// Another device chose Do Not Disturb while this one was auto-idle:
    /// coming back does not undo it, and no automatic frame, waiting or on
    /// its way, goes out over it.
    #[test]
    fn an_automatic_status_gives_way_to_one_chosen_on_another_device() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        assert!(p.away(true));
        send(&mut p, 1, t0);
        p.heard(Dnd, t0);
        assert_eq!(p.own(), Some(Dnd));
        // Its change spent the budget, so ours was refused.
        p.refused(id(1), Some(WsErrorCode::RateLimited), t0);
        assert!(!p.away(false));
        assert!(!p.away(true));
        assert_eq!(p.due_at(t0), None);
        // Still waiting behind a custom status: only the text goes.
        let mut p = signed_in(Online);
        p.set(change(None, Some("lunch")));
        send(&mut p, 1, t0);
        assert!(p.away(true));
        p.set(change(None, Some("back soon")));
        p.heard(Dnd, t0);
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(Dnd, Some("back soon")))
        );
    }

    /// Our Idle was answered; an Online chosen elsewhere goes idle here
    /// again while the user stays away.
    #[test]
    fn an_online_set_elsewhere_after_our_idle_goes_idle_again() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        assert!(p.away(true));
        send(&mut p, 1, t0);
        p.heard(Idle, t0);
        p.heard(Online, t0);
        assert_eq!(p.own(), Some(Online));
        assert!(p.away(true));
    }

    #[test]
    fn only_a_frame_without_an_answer_goes_again_after_a_drop() {
        let t0 = Instant::now();
        let mut p = signed_in(Online);
        p.set(change(Some(Dnd), None));
        send(&mut p, 1, t0);
        p.set(change(None, Some("away")));
        p.connection_lost(t0);
        p.signed_in(Some(Online));
        assert_eq!(p.own(), Some(Dnd), "the server never got it");
        assert_eq!(
            send(&mut p, 2, t0 + PRESENCE_GAP),
            Some(frame(Dnd, Some("away")))
        );
        // Answered: another device's later choice stands after a reconnect.
        p.heard(Dnd, t0 + PRESENCE_GAP);
        p.connection_lost(t0 + PRESENCE_GAP);
        p.signed_in(Some(Invisible));
        assert_eq!(p.own(), Some(Invisible));
        assert_eq!(p.due_at(t0), None);
        // It got there, only the answer was lost: nothing goes again.
        p.set(change(Some(Online), None));
        send(&mut p, 3, t0 + PRESENCE_GAP * 2);
        p.connection_lost(t0 + PRESENCE_GAP * 2);
        p.signed_in(Some(Online));
        assert_eq!(p.due_at(t0), None);
    }

    /// While a change is on its way a frame with the older status does not
    /// flip the bar back; if no answer comes, the server's word counts.
    #[test]
    fn an_older_status_does_not_flip_a_change_on_its_way() {
        let t0 = Instant::now();
        let mut p = signed_in(Dnd);
        p.set(change(Some(Online), None));
        send(&mut p, 1, t0);
        p.heard(Dnd, t0);
        assert_eq!(p.own(), Some(Online));
        p.heard(Online, t0);
        assert_eq!(p.own(), Some(Online));
        // An Idle hidden by another device that is active: the server says
        // Online meanwhile and never answers.
        p.set(change(Some(Idle), None));
        let t1 = t0 + PRESENCE_GAP;
        send(&mut p, 2, t1);
        p.heard(Online, t1);
        assert_eq!(p.own(), Some(Idle));
        assert_eq!(p.due_at(t1), Some(t1 + PRESENCE_GAP));
        assert!(p.take_due(t1 + PRESENCE_GAP).is_none());
        assert_eq!(p.own(), Some(Online));
        assert_eq!(p.due_at(t1 + PRESENCE_GAP), None);
    }

    /// The app closed while automatically idle: the server still says Idle
    /// at the next start. One chosen here stays.
    #[test]
    fn an_idle_left_from_an_earlier_run_ends_unless_it_was_chosen() {
        let t0 = Instant::now();
        let mut p = PresenceOut::new(false);
        p.signed_in(Some(Idle));
        assert_eq!(p.own(), Some(Idle));
        assert!(p.away(false));
        assert_eq!(send(&mut p, 1, t0), Some(frame(Online, None)));

        let mut p = PresenceOut::new(true);
        p.signed_in(Some(Idle));
        assert!(!p.away(false));
        assert!(p.idle_chosen());
        // Known to be here: a reconnect needs no new report.
        let mut p = signed_in(Online);
        p.away(false);
        p.connection_lost(t0);
        p.signed_in(Some(Idle));
        assert_eq!(p.own(), Some(Online));
        // A choice made elsewhere ends the remembered one.
        let mut p = PresenceOut::new(true);
        p.signed_in(Some(Online));
        assert!(!p.idle_chosen());
    }
}
