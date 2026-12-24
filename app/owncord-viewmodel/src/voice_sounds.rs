//! When the call makes a sound (D-231): your own join, move and leave,
//! someone else's, your mute and deafen, a screen that is shared and who
//! watches yours, and the connection dropping and coming back. Pure: a [`CallView`] and the time go in, sounds come out.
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

use crate::voice::{Moderation, Talk};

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
pub struct CallView {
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

impl CallView {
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
    last: CallView,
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
    pub fn new(now_in: CallView) -> Self {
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
        next: CallView,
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
        let deafens = |v: &CallView| (v.deafened, v.moderation.deafened);
        let mutes = |v: &CallView| (v.muted, v.moderation.muted);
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
    fn own_edge(&mut self, next: &CallView, now: Instant) -> Option<AppSound> {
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
    fn tick(&mut self, prev: &CallView, next: &CallView) -> Option<AppSound> {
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
    fn link(&mut self, prev: &CallView, next: &CallView, now: Instant) -> bool {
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
fn others_edge(prev: &CallView, next: &CallView) -> Option<AppSound> {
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
fn share_edge(prev: &CallView, next: &CallView) -> Option<AppSound> {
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
fn viewers_edge(prev: &CallView, next: &CallView) -> Option<AppSound> {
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
mod tests {
    use super::*;

    fn place(channel: i64) -> Option<Place> {
        Some((SessionId::new(1).unwrap(), ChannelId::new(channel).unwrap()))
    }

    fn joining(channel: i64) -> CallView {
        CallView {
            place: place(channel),
            ..CallView::default()
        }
    }

    fn within(channel: i64, others: &[i64]) -> CallView {
        CallView {
            connected: true,
            others: Others {
                users: Arc::new(others.iter().map(|u| UserId::new(*u).unwrap()).collect()),
                ..Others::default()
            },
            ..joining(channel)
        }
    }

    fn heard_by(
        heard: &mut Vec<AppSound>,
        off: bool,
        without: Option<SoundSwitch>,
    ) -> impl FnMut(AppSound, SoundSwitch) -> bool {
        move |sound, switch| {
            let on = !off && without != Some(switch);
            if on {
                heard.push(sound);
            }
            on
        }
    }

    /// `view` after `joins` joins of others.
    fn after(joins: u64, mut view: CallView) -> CallView {
        view.others.joins = joins;
        view
    }

    /// Drives the rules and writes down what is heard.
    struct Call {
        rules: VoiceSounds,
        now: Instant,
        heard: Vec<AppSound>,
        /// Everything is switched off.
        off: bool,
        /// The one switch that is off.
        without: Option<SoundSwitch>,
        signed_in: bool,
    }

    impl Call {
        fn new(view: CallView) -> Self {
            Self {
                rules: VoiceSounds::new(view),
                now: Instant::now(),
                heard: Vec::new(),
                off: false,
                without: None,
                signed_in: true,
            }
        }

        fn to(&mut self, view: CallView) -> Vec<AppSound> {
            let mut play = heard_by(&mut self.heard, self.off, self.without);
            self.rules.update(view, self.now, &mut play);
            drop(play);
            std::mem::take(&mut self.heard)
        }

        fn wait(&mut self, time: Duration) -> Vec<AppSound> {
            self.now += time;
            let (signed_in, now) = (self.signed_in, self.now);
            let mut play = heard_by(&mut self.heard, self.off, self.without);
            self.rules.poll(now, |_| signed_in, &mut play);
            drop(play);
            std::mem::take(&mut self.heard)
        }
    }

    #[test]
    fn your_join_sounds_when_it_connects_and_your_leave_after_it() {
        let mut c = Call::new(CallView::default());
        assert!(c.to(joining(7)).is_empty(), "not on the click");
        assert_eq!(c.to(within(7, &[2])), [AppSound::Join]);
        // A switch: only the join of the new channel.
        assert!(c.to(joining(8)).is_empty());
        assert_eq!(c.to(within(8, &[])), [AppSound::Join]);
        assert!(c.to(CallView::default()).is_empty());
        assert_eq!(c.wait(LEAVE_GRACE), [AppSound::Leave]);
        assert_eq!(c.rules.due(), None);
        // A join that never connects makes no sound, nor does its end.
        assert!(c.to(joining(7)).is_empty());
        assert!(c.to(CallView::default()).is_empty());
        assert_eq!(c.rules.due(), None);
    }

    #[test]
    fn push_to_talk_ticks_for_the_users_own_presses_only() {
        let with = |talk, can_talk| CallView {
            talk,
            can_talk,
            ..within(7, &[])
        };
        let mut c = Call::new(with(Talk::Off, true));
        assert!(c.to(with(Talk::Closed, true)).is_empty(), "switched on");
        assert_eq!(c.to(with(Talk::Open, true)), [AppSound::TalkOn]);
        assert_eq!(c.to(with(Talk::Closed, true)), [AppSound::TalkOff]);
        // Muted while the key is down: the release opens and closes nothing.
        assert_eq!(c.to(with(Talk::Open, true)), [AppSound::TalkOn]);
        assert!(c.to(with(Talk::Open, false)).is_empty());
        assert!(c.to(with(Talk::Open, true)).is_empty());
        assert!(c.to(with(Talk::Closed, true)).is_empty());
        assert!(c.to(with(Talk::Open, false)).is_empty());
        assert!(c.to(with(Talk::Off, true)).is_empty(), "switched off");
        // A call that connects with the key up.
        let mut c = Call::new(joining(7));
        assert_eq!(c.to(with(Talk::Closed, true)), [AppSound::Join]);
    }

    /// Edge case: a moderator's move is a leave with the move behind it.
    #[test]
    fn a_move_has_its_own_sound_and_a_sign_out_has_none() {
        let mut c = Call::new(within(7, &[]));
        assert!(c.to(CallView::default()).is_empty());
        let moved = CallView {
            moved: true,
            ..joining(8)
        };
        assert!(c.to(moved).is_empty());
        assert!(c.wait(LEAVE_GRACE).is_empty());
        assert_eq!(c.to(within(8, &[])), [AppSound::Moved]);
        c.signed_in = false;
        assert!(c.to(CallView::default()).is_empty());
        assert!(c.wait(LEAVE_GRACE).is_empty());
    }

    /// Edge case: only the newest status reaches the UI, so the join of a
    /// move may never show. And a move given up for another channel is over.
    #[test]
    fn a_move_is_heard_without_its_join_and_only_there() {
        let moved = |view: CallView| CallView {
            moved: true,
            ..view
        };
        let mut c = Call::new(within(7, &[]));
        assert!(c.to(CallView::default()).is_empty());
        assert!(c.to(moved(joining(8))).is_empty());
        assert_eq!(c.to(moved(within(8, &[]))), [AppSound::Moved]);
        assert_eq!(c.rules.due(), None);
        let them = after(1, moved(within(8, &[2])));
        assert_eq!(c.to(them), [AppSound::Join], "them");

        assert!(c.to(CallView::default()).is_empty());
        assert_eq!(c.to(within(7, &[])), [AppSound::Join]);
        assert!(c.wait(LEAVE_GRACE).is_empty(), "one sound per switch");

        assert!(c.to(moved(joining(8))).is_empty());
        assert!(c.to(joining(9)).is_empty());
        assert_eq!(c.to(within(8, &[])), [AppSound::Join]);
    }

    #[test]
    fn others_are_heard_when_they_come_and_go() {
        let mut c = Call::new(within(7, &[2]));
        assert_eq!(c.to(after(1, within(7, &[2, 3]))), [AppSound::Join]);
        assert_eq!(c.to(after(1, within(7, &[3]))), [AppSound::Leave]);
        // One who is gone again before the roster was looked at.
        let passed = after(2, within(7, &[3]));
        assert_eq!(c.to(passed.clone()), [AppSound::Join]);
        assert!(c.to(passed).is_empty());
        // Nobody else is heard without a call.
        let mut c = Call::new(CallView::default());
        let mut elsewhere = CallView::default();
        elsewhere.others.joins = 1;
        assert!(c.to(elsewhere).is_empty());
    }

    /// Edge cases: the list of who was there when the user joined comes
    /// after the join, and a roster sent again as a whole brings somebody.
    #[test]
    fn only_who_was_there_before_the_user_is_not_heard() {
        let mut c = Call::new(CallView::default());
        c.to(joining(7));
        assert_eq!(c.to(within(7, &[])), [AppSound::Join]);
        assert!(c.to(within(7, &[2, 3, 4])).is_empty());

        let again = |joins, others: &[i64]| {
            let mut view = after(joins, within(7, others));
            view.others.resyncs = 1;
            view
        };
        assert!(c.to(again(0, &[2, 3])).is_empty(), "gone, but not now");
        assert_eq!(c.to(again(1, &[2, 3, 9])), [AppSound::Join]);
        let mut c = Call::new(within(7, &[2]));
        assert_eq!(c.to(again(1, &[2])), [AppSound::Join], "gone again");
    }

    fn ids(ids: &[i64]) -> BTreeSet<UserId> {
        ids.iter().map(|u| UserId::new(*u).unwrap()).collect()
    }

    /// The user is 1.
    fn sharing(others: &[i64], who: &[i64], viewers: Option<&[i64]>) -> CallView {
        CallView {
            sharing: Arc::new(ids(who)),
            viewers: viewers.map(ids),
            ..within(7, others)
        }
    }

    #[test]
    fn a_share_is_heard_when_it_starts_and_ends_and_not_with_its_owner() {
        let mut c = Call::new(CallView::default());
        // A share that ran before the join is no news.
        assert_eq!(c.to(sharing(&[2], &[2], None)), [AppSound::Join]);
        assert_eq!(c.to(sharing(&[2], &[], None)), [AppSound::StreamEnd]);
        assert_eq!(c.to(sharing(&[2], &[2], None)), [AppSound::StreamStart]);
        // The one who shares leaves, and another joins with a share.
        assert_eq!(c.to(sharing(&[], &[], None)), [AppSound::Leave]);
        let another = after(1, sharing(&[3], &[3], None));
        assert_eq!(c.to(another), [AppSound::Join]);
        // The roster sent again as a whole.
        let mut again = after(1, sharing(&[3, 4], &[4], None));
        again.others.resyncs = 1;
        assert!(c.to(again).is_empty());
        // Seen before the join is done.
        let mut c = Call::new(joining(7));
        let early = CallView {
            connected: false,
            ..sharing(&[], &[2], None)
        };
        assert!(c.to(early).is_empty());
    }

    /// Edge case: who watches is told again after a join and a drop, and
    /// somebody who left the call did more than stop watching.
    #[test]
    fn viewers_are_heard_while_the_user_shares() {
        let on = |others: &[i64], viewers: &[i64]| sharing(others, &[1], Some(viewers));
        let mut c = Call::new(within(7, &[2, 3]));
        assert_eq!(c.to(on(&[2, 3], &[])), [AppSound::StreamStart]);
        assert_eq!(c.to(on(&[2, 3], &[2])), [AppSound::ViewerJoin]);
        assert_eq!(c.to(on(&[2, 3], &[2, 3])), [AppSound::ViewerJoin]);
        assert_eq!(c.to(on(&[2, 3], &[3])), [AppSound::ViewerLeave]);
        assert_eq!(c.to(on(&[2], &[])), [AppSound::Leave]);
        assert_eq!(c.to(on(&[2], &[2])), [AppSound::ViewerJoin]);
        // Viewers of before the drop, told again one after the other.
        let away = CallView {
            connected: false,
            ..on(&[2], &[])
        };
        assert!(c.to(away).is_empty());
        assert!(c.to(on(&[2], &[])).is_empty());
        assert!(c.to(on(&[2], &[2])).is_empty());
        assert!(c.wait(VIEWERS_SETTLE).is_empty());
        assert_eq!(c.to(on(&[2], &[])), [AppSound::ViewerLeave]);
        // The end of the share, not of its viewers.
        c.to(on(&[2], &[2]));
        assert_eq!(c.to(within(7, &[2])), [AppSound::StreamEnd]);
    }

    #[test]
    fn a_deafen_owns_its_moment_and_silences_the_rest() {
        let mut c = Call::new(within(7, &[]));
        let set = |muted, deafened, others: &[i64]| CallView {
            muted,
            deafened,
            ..within(7, others)
        };
        assert_eq!(c.to(set(true, false, &[])), [AppSound::Mute]);
        assert_eq!(c.to(set(false, false, &[])), [AppSound::Unmute]);
        assert_eq!(c.to(set(true, true, &[])), [AppSound::Deafen]);
        assert!(c.to(after(1, set(true, true, &[2]))).is_empty());
        let back = after(1, set(false, false, &[2]));
        assert_eq!(c.to(back), [AppSound::Undeafen]);
    }

    #[test]
    fn a_moderators_mute_and_deafen_sound_as_the_users_own() {
        let set = |muted, deafened, others: &[i64]| CallView {
            moderation: Moderation { muted, deafened },
            ..within(7, others)
        };
        let mut c = Call::new(within(7, &[]));
        assert_eq!(c.to(set(true, false, &[])), [AppSound::Mute]);
        assert!(c.to(set(true, false, &[])).is_empty(), "once");
        // The user's own mute under it changes nothing to hear.
        let both = CallView {
            muted: true,
            ..set(true, false, &[])
        };
        assert!(c.to(both).is_empty());
        assert!(c.to(set(true, false, &[])).is_empty());
        assert_eq!(c.to(set(false, false, &[])), [AppSound::Unmute]);
        assert_eq!(c.to(set(true, true, &[])), [AppSound::Deafen]);
        assert!(c.to(set(true, true, &[2])).is_empty(), "nothing else");
        assert_eq!(c.to(set(true, false, &[2])), [AppSound::Undeafen]);
    }

    /// Edge case: a drop and the end of the call take a moderator's deafen
    /// along, and a join finds it there.
    #[test]
    fn a_moderators_deafen_is_not_lifted_by_the_end_of_the_call() {
        let deafened = CallView {
            moderation: Moderation {
                muted: true,
                deafened: true,
            },
            ..within(7, &[])
        };
        let mut c = Call::new(deafened.clone());
        assert!(c.to(joining(7)).is_empty(), "a drop");
        assert!(c.to(deafened.clone()).is_empty(), "and back");
        assert!(c.to(CallView::default()).is_empty());
        assert_eq!(c.wait(LEAVE_GRACE), [AppSound::Leave]);
        assert!(c.to(joining(7)).is_empty());
        assert!(c.to(deafened).is_empty(), "a join that is not heard");
    }

    /// Edge case: a short drop, a long one, and one nobody heard.
    #[test]
    fn a_dropped_connection_is_heard_only_when_it_lasts() {
        let mut c = Call::new(within(7, &[]));
        assert!(c.to(joining(7)).is_empty());
        assert!(c.wait(LOST_GRACE / 2).is_empty());
        assert!(c.to(within(7, &[])).is_empty(), "a hiccup");
        assert_eq!(c.rules.due(), None);

        c.to(joining(7));
        assert_eq!(c.wait(LOST_GRACE), [AppSound::ConnectionLost]);
        assert_eq!(c.to(within(7, &[])), [AppSound::Join]);

        c.off = true;
        c.to(joining(7));
        c.wait(LOST_GRACE);
        c.off = false;
        assert!(c.to(within(7, &[])).is_empty(), "the drop was not heard");

        // The return belongs to the drop, and not to the joins.
        c.without = Some(SoundSwitch::JoinLeave);
        c.to(joining(7));
        assert_eq!(c.wait(LOST_GRACE), [AppSound::ConnectionLost]);
        assert_eq!(c.to(within(7, &[])), [AppSound::Join]);
        assert!(c.to(within(7, &[2])).is_empty(), "somebody else");
        c.to(within(7, &[]));
        c.without = None;

        // Leaving while it is away: the leave, not the drop.
        c.to(joining(7));
        c.to(CallView::default());
        assert_eq!(c.wait(LOST_GRACE), [AppSound::Leave]);
    }
}
