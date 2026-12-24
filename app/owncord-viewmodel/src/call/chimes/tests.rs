//! Tests of `voice_sounds`.

use super::*;

fn place(channel: i64) -> Option<Place> {
    Some((SessionId::new(1).unwrap(), ChannelId::new(channel).unwrap()))
}

fn joining(channel: i64) -> CallHeard {
    CallHeard {
        place: place(channel),
        ..CallHeard::default()
    }
}

fn within(channel: i64, others: &[i64]) -> CallHeard {
    CallHeard {
        connected: true,
        others: Arc::new(others.iter().map(|u| UserId::new(*u).unwrap()).collect()),
        ..joining(channel)
    }
}

/// Drives the rules and writes down what is heard.
struct Call {
    rules: VoiceSounds,
    now: Instant,
    heard: Vec<AppSound>,
    /// Everything is switched off.
    off: bool,
    signed_in: bool,
}

impl Call {
    fn new(view: CallHeard) -> Self {
        Self {
            rules: VoiceSounds::new(view),
            now: Instant::now(),
            heard: Vec::new(),
            off: false,
            signed_in: true,
        }
    }

    fn to(&mut self, view: CallHeard) -> Vec<AppSound> {
        let (heard, off) = (&mut self.heard, self.off);
        self.rules.update(view, self.now, &mut |s| {
            if !off {
                heard.push(s);
            }
            !off
        });
        std::mem::take(&mut self.heard)
    }

    fn wait(&mut self, time: Duration) -> Vec<AppSound> {
        self.now += time;
        let (heard, off, signed_in) = (&mut self.heard, self.off, self.signed_in);
        self.rules.poll(self.now, |_| signed_in, &mut |s| {
            if !off {
                heard.push(s);
            }
            !off
        });
        std::mem::take(&mut self.heard)
    }
}

#[test]
fn your_join_sounds_when_it_connects_and_your_leave_after_it() {
    let mut c = Call::new(CallHeard::default());
    assert!(c.to(joining(7)).is_empty(), "not on the click");
    assert_eq!(c.to(within(7, &[2])), [AppSound::Join]);
    // A switch: only the join of the new channel.
    assert!(c.to(joining(8)).is_empty());
    assert_eq!(c.to(within(8, &[])), [AppSound::Join]);
    assert!(c.to(CallHeard::default()).is_empty());
    assert_eq!(c.wait(LEAVE_GRACE), [AppSound::Leave]);
    assert_eq!(c.rules.due(), None);
    // A join that never connects makes no sound, nor does its end.
    assert!(c.to(joining(7)).is_empty());
    assert!(c.to(CallHeard::default()).is_empty());
    assert_eq!(c.rules.due(), None);
}

#[test]
fn push_to_talk_ticks_for_the_users_own_presses_only() {
    let with = |talk, can_talk| CallHeard {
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
    assert!(c.to(CallHeard::default()).is_empty());
    let moved = CallHeard {
        moved: true,
        ..joining(8)
    };
    assert!(c.to(moved).is_empty());
    assert!(c.wait(LEAVE_GRACE).is_empty());
    assert_eq!(c.to(within(8, &[])), [AppSound::Moved]);
    c.signed_in = false;
    assert!(c.to(CallHeard::default()).is_empty());
    assert!(c.wait(LEAVE_GRACE).is_empty());
}

/// Edge case: only the newest status reaches the UI, so the join of a
/// move may never show. And a move given up for another channel is over.
#[test]
fn a_move_is_heard_without_its_join_and_only_there() {
    let moved = |view: CallHeard| CallHeard {
        moved: true,
        ..view
    };
    let mut c = Call::new(within(7, &[]));
    assert!(c.to(CallHeard::default()).is_empty());
    assert!(c.to(moved(joining(8))).is_empty());
    assert_eq!(c.to(moved(within(8, &[]))), [AppSound::Moved]);
    assert_eq!(c.rules.due(), None);
    assert_eq!(c.to(moved(within(8, &[2]))), [AppSound::Join], "them");

    assert!(c.to(CallHeard::default()).is_empty());
    assert_eq!(c.to(within(7, &[])), [AppSound::Join]);
    assert!(c.wait(LEAVE_GRACE).is_empty(), "one sound per switch");

    assert!(c.to(moved(joining(8))).is_empty());
    assert!(c.to(joining(9)).is_empty());
    assert_eq!(c.to(within(8, &[])), [AppSound::Join]);
}

#[test]
fn others_are_heard_but_not_a_roster_sent_again() {
    let mut c = Call::new(within(7, &[2]));
    assert_eq!(c.to(within(7, &[2, 3])), [AppSound::Join]);
    assert_eq!(c.to(within(7, &[3])), [AppSound::Leave]);
    let again = CallHeard {
        resyncs: 1,
        ..within(7, &[2, 3, 4])
    };
    assert!(c.to(again.clone()).is_empty());
    assert!(c.to(again).is_empty());
    // Nobody else is heard without a call.
    let mut c = Call::new(CallHeard::default());
    assert!(c.to(CallHeard::default()).is_empty());
}

fn ids(ids: &[i64]) -> BTreeSet<UserId> {
    ids.iter().map(|u| UserId::new(*u).unwrap()).collect()
}

/// The user is 1.
fn sharing(others: &[i64], who: &[i64], viewers: Option<&[i64]>) -> CallHeard {
    CallHeard {
        sharing: Arc::new(ids(who)),
        viewers: viewers.map(ids),
        ..within(7, others)
    }
}

#[test]
fn a_share_is_heard_when_it_starts_and_ends_and_not_with_its_owner() {
    let mut c = Call::new(CallHeard::default());
    // A share that ran before the join is no news.
    assert_eq!(c.to(sharing(&[2], &[2], None)), [AppSound::Join]);
    assert_eq!(c.to(sharing(&[2], &[], None)), [AppSound::StreamEnd]);
    assert_eq!(c.to(sharing(&[2], &[2], None)), [AppSound::StreamStart]);
    // The one who shares leaves, and another joins with a share.
    assert_eq!(c.to(sharing(&[], &[], None)), [AppSound::Leave]);
    assert_eq!(c.to(sharing(&[3], &[3], None)), [AppSound::Join]);
    // The roster sent again as a whole.
    let again = CallHeard {
        resyncs: 1,
        ..sharing(&[3, 4], &[4], None)
    };
    assert!(c.to(again).is_empty());
    // Seen before the join is done.
    let mut c = Call::new(joining(7));
    let early = CallHeard {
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
    let away = CallHeard {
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
    let set = |muted, deafened, others: &[i64]| CallHeard {
        muted,
        deafened,
        ..within(7, others)
    };
    assert_eq!(c.to(set(true, false, &[])), [AppSound::Mute]);
    assert_eq!(c.to(set(false, false, &[])), [AppSound::Unmute]);
    assert_eq!(c.to(set(true, true, &[])), [AppSound::Deafen]);
    assert!(c.to(set(true, true, &[2])).is_empty());
    assert_eq!(c.to(set(false, false, &[2])), [AppSound::Undeafen]);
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

    // Leaving while it is away: the leave, not the drop.
    c.to(joining(7));
    c.to(CallHeard::default());
    assert_eq!(c.wait(LOST_GRACE), [AppSound::Leave]);
}
