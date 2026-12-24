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
//!
//! A status for a while ([`StatusTimer`], as `statusTimer.ts`): the server
//! knows nothing of it. The device that set it goes back to Online when the
//! time is up, also after a restart, unless another status came meanwhile,
//! from here or from another device. The end of a custom status is the
//! server's; this device only remembers it to show it.

pub use crate::rows::StatusTimer;
use owncord_proto::payloads::{PresenceUpdate, UserStatus};
use owncord_proto::{RequestId, WsErrorCode};
use std::time::Duration;
use tokio::time::Instant;

mod timer;

/// The server's window plus a second of slack (it measures from receipt).
pub const PRESENCE_GAP: Duration = Duration::from_secs(11);

/// How long a frame the writer could not take waits before the next try.
pub const PRESENCE_RETRY: Duration = Duration::from_secs(1);

/// How soon a running timer is looked at again: the clock of the wait stands
/// still while the PC sleeps.
const TIMER_LOOK: Duration = Duration::from_secs(60);

/// What the server takes as `custom_status_expires_in`, in seconds.
const CLEAR_IN: std::ops::RangeInclusive<i64> = 60..=604_800;

/// One change the user made: a new status, a new custom status line
/// (`""` clears it), or both. Times are Unix ms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceChange {
    /// The status chosen, `None` to keep the one in force.
    pub status: Option<UserStatus>,
    /// When that status ends and Online comes back; `None` for no end. An
    /// Online has none.
    pub until_ms: Option<i64>,
    /// The custom status, `None` to leave it alone.
    pub custom_status: Option<String>,
    /// When the server clears that custom status; `None` for never.
    pub clear_at_ms: Option<i64>,
}

/// A custom status and when the server clears it, Unix ms.
type Clears = Option<(String, i64)>;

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
    /// [`PresenceOut::clears`] before this frame.
    cleared: Clears,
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
    /// The end of the status in force.
    timer: Option<StatusTimer>,
    /// The timer of the status the server had before the one set here,
    /// until the server has answered.
    timer_before: Option<StatusTimer>,
    /// The end of the custom status, as far as this device knows.
    clears: Clears,
}

fn merge(older: Waiting, newer: Waiting) -> Waiting {
    Waiting {
        auto: if newer.change.status.is_some() {
            newer.auto
        } else {
            older.auto
        },
        change: PresenceChange {
            clear_at_ms: if newer.change.custom_status.is_some() {
                newer.change.clear_at_ms
            } else {
                older.change.clear_at_ms
            },
            custom_status: newer.change.custom_status.or(older.change.custom_status),
            // Kept in `timer`, not in what is sent.
            until_ms: None,
            status: newer.change.status.or(older.change.status),
        },
    }
}

/// Statuses an automatic change may replace: it only moves between them.
fn is_auto(status: UserStatus) -> bool {
    matches!(status, UserStatus::Online | UserStatus::Idle)
}

impl PresenceOut {
    /// The sender of a session whose last run left `idle_chosen` and a
    /// status that ends with `timer`.
    #[must_use]
    pub fn new(idle_chosen: bool, timer: Option<StatusTimer>) -> Self {
        Self {
            idle_chosen,
            timer,
            ..Self::default()
        }
    }

    /// The end of the status in force (kept over a restart).
    #[must_use]
    pub fn timer(&self) -> Option<StatusTimer> {
        self.timer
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
            if self.mine.is_none() {
                self.timer_before = self.timer;
            }
            self.timer = next.until_ms.and_then(|at| StatusTimer::new(s, at));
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
                ..PresenceChange::default()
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
        self.timer_before = None;
        self.timer = self.timer.filter(|t| t.status == status);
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
    pub fn take_due(&mut self, now: Instant, now_ms: i64) -> Option<(Waiting, PresenceUpdate)> {
        self.expire(now);
        if self.send_at(now)? > now {
            return None;
        }
        let own = self.own()?;
        let waiting = self.pending.take()?;
        let change = &waiting.change;
        let text = change.custom_status.as_deref().unwrap_or_default();
        let clear_in = change.clear_at_ms.filter(|_| !text.is_empty()).map(|at| {
            let seconds = at.saturating_sub(now_ms).saturating_add(999) / 1000;
            seconds.clamp(*CLEAR_IN.start(), *CLEAR_IN.end())
        });
        let frame = PresenceUpdate {
            status: change.status.unwrap_or(own),
            custom_status: change.custom_status.clone(),
            custom_status_expires_in: clear_in,
        };
        Some((waiting, frame))
    }

    /// The frame for `waiting`, with `status`, went to the writer as `id`
    /// at `now`.
    pub fn sent(&mut self, id: RequestId, waiting: Waiting, status: UserStatus, now: Instant) {
        self.last_sent = Some(now);
        self.retry_at = None;
        let cleared = self.clears.clone();
        if let Some(text) = &waiting.change.custom_status {
            self.clears(Some(text.clone()), waiting.change.clear_at_ms);
        }
        self.sent = Some(Sent {
            id,
            waiting,
            status,
            at: now,
            answered: false,
            other: None,
            cleared,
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
    /// holds is shown again. `None` when `id` was not ours, else whether a
    /// custom status the viewer typed is lost with it.
    pub fn refused(
        &mut self,
        id: RequestId,
        code: Option<WsErrorCode>,
        now: Instant,
    ) -> Option<bool> {
        let sent = self.sent.take_if(|s| s.id == id)?;
        self.clears = sent.cleared;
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
            return Some(false);
        }
        if newest {
            self.mine = None;
            self.idle_chosen &= self.server == Some(UserStatus::Idle);
            self.timer = (self.timer_before.take()).filter(|t| self.server == Some(t.status));
        }
        Some(sent.waiting.change.custom_status.is_some())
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
mod tests;
