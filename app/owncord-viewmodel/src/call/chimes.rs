//! When the call makes a sound (D-231): your own join, move and leave,
//! someone else's, your mute and deafen, a screen that is shared and who
//! watches yours, and the connection dropping and coming back. Pure: a
//! [`CallHeard`] and the time go in, sounds come out.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/uiSounds.ts` and `connectionSounds.ts`: a join
//! sounds when the call connects, never on the click; a switch to another
//! channel sounds only there; push-to-talk ticks for the user's own presses
//! only, never for a call that starts with the key up; whoever comes into the
//! call is heard, but not who was there when the user joined; a leave out of
//! a roster the server sent again as a whole makes no sound; a deafen owns
//! its moment (the mute it implies is not heard), and while deafened nothing
//! else is.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_client::sounds::{AppSound, SoundSwitch};
use owncord_client::types::{ChannelId, SessionId, UserId};

use crate::call::controls::{Moderation, Talk};

/// How long the user's own leave waits before it sounds: a moderator's move
/// arrives as a leave and, right behind it, the move.
pub const LEAVE_GRACE: Duration = Duration::from_millis(250);

/// How long a dropped call must still be away before the lost sound plays;
/// a resume within it is a hiccup nobody needs to hear about.
pub const LOST_GRACE: Duration = Duration::from_millis(800);
/// How long the server takes at most to say again who watches what, after a
/// join or once the call is back: until then nobody starts or stops watching.
pub const VIEWERS_SETTLE: Duration = Duration::from_secs(2);

type Place = (SessionId, ChannelId);

/// The others in the call's channel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Others {
    /// Who they are now.
    pub users: Arc<BTreeSet<UserId>>,
    /// Rises with each one who came in ([`RosterCounts::joins_in`]).
    ///
    /// [`RosterCounts::joins_in`]: owncord_client::types::RosterCounts::joins_in
    pub joins: u64,
    /// How often the server sent the roster again as a whole.
    pub resyncs: u64,
}

/// The parts of the call an edge is measured on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallHeard {
    /// The call's session and channel; `None` without a call.
    pub place: Option<Place>,
    /// The user is there because a moderator moved them.
    pub moved: bool,
    /// The media connection is up.
    pub connected: bool,
    /// Everyone else in the call's channel.
    pub others: Others,
    /// Everyone in the channel who shares a screen, the user included.
    pub sharing: Arc<BTreeSet<UserId>>,
    /// Who watches the user's own screen; `None` while they share none.
    pub viewers: Option<BTreeSet<UserId>>,
    /// The user's own mute.
    pub muted: bool,
    /// The user's own deafen.
    pub deafened: bool,
    /// A moderator's mute and deafen of the user.
    pub moderation: Moderation,
    /// Push-to-talk.
    pub talk: Talk,
    /// The microphone is the user's to speak with.
    pub can_talk: bool,
}

impl CallHeard {
    /// The user hears nothing.
    fn deaf(&self) -> bool {
        self.deafened || self.moderation.deafened
    }
}

/// Tracks the call and says what each change sounds like. `play` tries one
/// sound, if the switch that comes with it is on (that and Do Not Disturb are
/// its business), and returns whether it was heard.
#[derive(Debug, Default)]
pub struct VoiceSounds {
    last: CallHeard,
    /// The channel whose join was announced: the one the user is in for
    /// real. A failed join never sets it, so its end is no leave.
    announced: Option<Place>,
    /// The channel a moderator is moving the user to.
    moving: Option<Place>,
    /// The user's own leave, waiting for [`LEAVE_GRACE`].
    leave: Option<(SessionId, Instant)>,
    /// The call that dropped, waiting for [`LOST_GRACE`].
    lost: Option<Instant>,
    /// The drop was heard: coming back is too.
    lost_heard: bool,
    /// A press opened the microphone: its release ticks too.
    talking: bool,
    /// Until when viewers that come and go make no sound.
    settling: Option<Instant>,
}

impl VoiceSounds {
    /// Starts from `now_in`, silently.
    #[must_use]
    pub fn new(now_in: CallHeard) -> Self {
        Self {
            announced: now_in.place.filter(|_| now_in.connected),
            last: now_in,
            ..Self::default()
        }
    }

    /// When [`Self::poll`] has something to do, if ever.
    #[must_use]
    pub fn due(&self) -> Option<Instant> {
        self.leave
            .map(|(_, at)| at)
            .into_iter()
            .chain(self.lost)
            .min()
    }

    /// The call changed to `next` at `now`.
    pub fn update(
        &mut self,
        next: CallHeard,
        now: Instant,
        play: &mut dyn FnMut(AppSound, SoundSwitch) -> bool,
    ) {
        let prev = std::mem::replace(&mut self.last, next.clone());
        let own = self.own_edge(&next, now);
        let back = self.link(&prev, &next, now);
        let tick = self.tick(&prev, &next);
        let resynced = next.others.resyncs != prev.others.resyncs;
        if (next.connected && !prev.connected) || resynced {
            self.settling = Some(now + VIEWERS_SETTLE);
        }
        let settled = self.settling.is_none_or(|until| until <= now);
        let mut say = |sound: AppSound| play(sound, sound.switch());
        let live = prev.connected && next.connected && prev.place == next.place;
        let deafens = |v: &CallHeard| (v.deafened, v.moderation.deafened);
        let mutes = |v: &CallHeard| (v.muted, v.moderation.muted);
        if let Some(on) = switched(deafens(&prev), deafens(&next), live) {
            say(if on {
                AppSound::Deafen
            } else {
                AppSound::Undeafen
            });
            return;
        }
        if next.deaf() {
            return;
        }
        if back {
            // It belongs to the drop that was heard, not to the joins.
            play(AppSound::Join, SoundSwitch::Connection);
            return;
        }
        let edge = if own.is_some() || next.place != prev.place {
            own
        } else {
            let viewers = || viewers_edge(&prev, &next).filter(|_| settled);
            let share = || {
                let here = next.place.is_some() && self.announced == next.place;
                share_edge(&prev, &next).filter(|_| here)
            };
            (others_edge(&prev, &next).or_else(share).or_else(viewers))
                .or(tick)
                .or_else(|| {
                    let muted = switched(mutes(&prev), mutes(&next), live)?;
                    Some(if muted {
                        AppSound::Mute
                    } else {
                        AppSound::Unmute
                    })
                })
        };
        if let Some(sound) = edge {
            say(sound);
        }
    }

    /// Plays what came due at `now`. A leave because its session ended (a
    /// sign-out) is not heard: `signed_in` says whether one still runs.
    pub fn poll(
        &mut self,
        now: Instant,
        signed_in: impl Fn(SessionId) -> bool,
        play: &mut dyn FnMut(AppSound, SoundSwitch) -> bool,
    ) {
        let mut say = |sound: AppSound| play(sound, sound.switch());
        if let Some((session, at)) = self.leave
            && at <= now
        {
            self.leave = None;
            if signed_in(session) && !self.last.deaf() {
                say(AppSound::Leave);
            }
        }
        if self.lost.is_some_and(|at| at <= now) {
            self.lost = None;
            self.lost_heard = !self.last.deaf() && say(AppSound::ConnectionLost);
        }
    }

    /// The user's own join or move, if `next` is one. A leave is only
    /// scheduled.
    fn own_edge(&mut self, next: &CallHeard, now: Instant) -> Option<AppSound> {
        let Some(place) = next.place else {
            self.moving = None;
            if let Some((session, _)) = self.announced.take() {
                self.leave = Some((session, now + LEAVE_GRACE));
            }
            return None;
        };
        if self.announced == Some(place) {
            return None;
        }
        if next.moved {
            self.moving = Some(place);
            self.leave = None;
        } else if self.moving != Some(place) {
            self.moving = None;
        }
        if !next.connected {
            return None;
        }
        self.announced = Some(place);
        // The new channel is the sound, not the one left behind.
        self.leave = None;
        Some(if self.moving.take() == Some(place) {
            AppSound::Moved
        } else {
            AppSound::Join
        })
    }

    /// Push-to-talk opened or closed the microphone in the call. A press
    /// that opens nothing (muted, the AFK channel) has no tick, nor has the
    /// microphone closing as the call or push-to-talk starts.
    fn tick(&mut self, prev: &CallHeard, next: &CallHeard) -> Option<AppSound> {
        let live = prev.connected && next.connected && prev.place == next.place;
        if !live || !next.can_talk || next.talk == Talk::Off {
            self.talking = false;
            return None;
        }
        match (prev.talk, next.talk) {
            (Talk::Closed, Talk::Open) => {
                self.talking = true;
                Some(AppSound::TalkOn)
            }
            (Talk::Open, Talk::Closed) if std::mem::take(&mut self.talking) => {
                Some(AppSound::TalkOff)
            }
            _ => None,
        }
    }

    /// Follows the connection of the call the user is in. Returns whether
    /// it is back after a drop that was heard.
    fn link(&mut self, prev: &CallHeard, next: &CallHeard, now: Instant) -> bool {
        if next.place.is_none() || next.place != prev.place {
            self.lost = None;
            self.lost_heard = false;
            return false;
        }
        if prev.connected && !next.connected {
            self.lost = Some(now + LOST_GRACE);
        }
        if !next.connected {
            return false;
        }
        self.lost = None;
        std::mem::take(&mut self.lost_heard)
    }
}

/// Whether a mute or a deafen is on now, if that changed: the user's own at
/// any time, a moderator's while the call goes on. The end of a call, a drop
/// and a move take that one along, which does not lift it.
fn switched(before: (bool, bool), now: (bool, bool), live: bool) -> Option<bool> {
    let on = |(own, moderators): (bool, bool)| own || live && moderators;
    (on(before) != on(now)).then_some(on(now))
}

/// Someone else joined or left the channel the user stayed in. One who came
/// and left between two looks is heard as a join. One nobody counted was
/// there before the user.
fn others_edge(prev: &CallHeard, next: &CallHeard) -> Option<AppSound> {
    let (was, now) = (&prev.others, &next.others);
    next.place?;
    if now.joins != was.joins {
        Some(AppSound::Join)
    } else if now.resyncs == was.resyncs && was.users.difference(&now.users).next().is_some() {
        Some(AppSound::Leave)
    } else {
        None
    }
}

/// A screen is shared, or no longer, in the channel the user stayed in.
/// Somebody who joins or leaves while they share is only that.
fn share_edge(prev: &CallHeard, next: &CallHeard) -> Option<AppSound> {
    if next.others.resyncs != prev.others.resyncs {
        None
    } else if next.sharing.difference(&prev.sharing).next().is_some() {
        Some(AppSound::StreamStart)
    } else if prev.sharing.difference(&next.sharing).next().is_some() {
        Some(AppSound::StreamEnd)
    } else {
        None
    }
}

/// Someone in the call starts or stops watching the screen that the user
/// went on sharing.
fn viewers_edge(prev: &CallHeard, next: &CallHeard) -> Option<AppSound> {
    if !(prev.connected && next.connected) {
        return None;
    }
    let (before, now) = (prev.viewers.as_ref()?, next.viewers.as_ref()?);
    if now.difference(before).next().is_some() {
        Some(AppSound::ViewerJoin)
    } else if before
        .difference(now)
        .any(|u| next.others.users.contains(u))
    {
        Some(AppSound::ViewerLeave)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
