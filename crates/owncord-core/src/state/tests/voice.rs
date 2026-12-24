//! The voice roster.

use super::common::state;
use super::*;

fn voice_row(user: i64, channel: i64, muted: bool) -> VoiceStateRow {
    VoiceStateRow {
        channel_id: ChannelId::new(channel).unwrap(),
        user_id: UserId::new(user).unwrap(),
        muted,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    }
}

fn roster_of(kind: &DeltaKind) -> Vec<VoiceStateRow> {
    let DeltaKind::VoiceRosterChanged { roster, .. } = kind else {
        panic!("{kind:?}")
    };
    roster.to_vec()
}

/// Only the last roster of a batch is looked at: one who came and left
/// within it still shows in the count of the channel.
#[test]
fn a_join_counts_for_its_channel() {
    let (here, other) = (10, 11);
    let joins = |s: &DomainState| match s.voice_roster_changed() {
        DeltaKind::VoiceRosterChanged { counts, .. } => {
            [here, other].map(|c| counts.joins_in(ChannelId::new(c).unwrap()))
        }
        other => panic!("{other:?}"),
    };
    let mut s = state();
    let me = s.me().unwrap().id.get();
    s.apply_voice_state(&voice_row(me, here, false));
    s.list_voice_state(&voice_row(50, here, false));
    let nobody = joins(&s);
    assert_eq!(nobody, [0, 0], "the user, and who was there");
    let roster = roster_of(&s.voice_roster_changed());
    s.apply_voice_state(&voice_row(99, here, false));
    s.apply_voice_left(ChannelId::new(here).unwrap(), UserId::new(99).unwrap());
    assert_eq!(roster_of(&s.voice_roster_changed()), roster);
    let once = joins(&s);
    assert!(once[0] > 0 && once[1] == 0, "{once:?}");
    // A mute is no join, nor is a join elsewhere one here. Where the
    // user is does not matter; a move here is a join.
    s.apply_voice_state(&voice_row(50, here, true));
    s.apply_voice_state(&voice_row(me, other, false));
    s.apply_voice_state(&voice_row(99, other, false));
    let moved = joins(&s);
    assert!(moved[0] == once[0] && moved[1] > 0, "{moved:?}");
    s.apply_voice_state(&voice_row(99, here, false));
    assert!(joins(&s)[0] > moved[0]);
    // A `ready` counts only who was not there before it.
    let before = joins(&s);
    let mut ready = |rows: &[VoiceStateRow]| {
        s.apply_ready(&[], Capabilities::default(), rows, None);
        joins(&s)
    };
    let all = [50, 99].map(|user| voice_row(user, here, false));
    assert_eq!(ready(&all), before);
    assert_eq!(ready(&all[..1]), before);
    assert!(ready(&all)[0] > before[0]);
}

/// The count of a channel rises with each join however many other
/// channels are joined around it.
#[test]
fn joins_in_many_channels_hide_none() {
    let mut counts = RosterCounts::default();
    let ch = |id| ChannelId::new(id).unwrap();
    for _ in 0..3 {
        let before = counts.joins_in(ch(1));
        counts.joined(ch(1));
        (2..200).for_each(|id| counts.joined(ch(id)));
        assert!(counts.joins_in(ch(1)) > before);
    }
}

/// Nor do joins in other channels, however many, move the count of the
/// channel the user is in, whether anybody came into it before or not.
#[test]
fn joins_elsewhere_do_not_count_in_the_users_channel() {
    let mut counts = RosterCounts::default();
    let ch = |id| ChannelId::new(id).unwrap();
    counts.joined(ch(1));
    for mine in [1, 500, 1] {
        counts.entered(ch(mine));
        let before = counts.joins_in(ch(mine));
        (2..=70).for_each(|id| counts.joined(ch(id)));
        assert_eq!(counts.joins_in(ch(mine)), before, "{mine}");
        counts.joined(ch(mine));
        assert!(counts.joins_in(ch(mine)) > before, "{mine}");
    }
}

/// Every way the roster changes is told once to who follows it, and a frame
/// about something else leaves them be.
#[test]
fn a_changed_roster_is_looked_at_again_and_no_other() {
    let mut s = state();
    let [here, gone] = [10, 11].map(|id| ChannelId::new(id).unwrap());
    let row = |user| voice_row(user, 10, false);
    s.take_voice_edited();
    let ways: [fn(&mut DomainState, &[VoiceStateRow]); 5] = [
        |s, rows| assert!(s.apply_voice_state(&rows[0])),
        |s, rows| assert!(s.list_voice_state(&rows[1])),
        |s, rows| assert!(s.apply_voice_left(rows[0].channel_id, rows[0].user_id)),
        |s, rows| assert!(s.forget_call(rows[1].channel_id)),
        |s, rows| drop(s.apply_ready(&[], Capabilities::default(), rows, None)),
    ];
    for (at, change) in ways.into_iter().enumerate() {
        change(&mut s, &[row(50), row(51)]);
        assert!(s.take_voice_edited(), "{at}");
        s.apply_voice_left(gone, UserId::new(50).unwrap());
        s.apply_typing(here, UserId::new(50).unwrap(), Instant::now());
        assert!(!s.take_voice_edited(), "{at}");
    }
}

/// The roster delta goes out for a change only: a new or changed row,
/// the leave of a user from the channel they are in, a `ready` with
/// another roster; never for the same row again or a leave of another
/// channel.
#[test]
fn the_voice_roster_changes_only_when_a_row_does() {
    let mut s = state();
    let a = voice_row(2, 10, false);
    assert!(s.apply_voice_state(&a), "a join");
    assert_eq!(
        roster_of(&s.voice_roster_changed()),
        std::slice::from_ref(&a)
    );
    assert!(!s.apply_voice_state(&a), "the same row again");
    let muted = voice_row(2, 10, true);
    assert!(s.apply_voice_state(&muted), "a mute");
    assert!(
        !s.apply_voice_left(ChannelId::new(11).unwrap(), UserId::new(2).unwrap()),
        "a leave of another channel"
    );
    assert_eq!(roster_of(&s.voice_roster_changed()), [muted], "row kept");
    assert!(s.apply_voice_left(ChannelId::new(10).unwrap(), UserId::new(2).unwrap()));
    assert!(roster_of(&s.voice_roster_changed()).is_empty());

    let ready = |s: &mut DomainState, voice: &[VoiceStateRow]| {
        s.apply_ready(&[], Capabilities::default(), voice, None)
            .iter()
            .filter(|k| matches!(k, DeltaKind::VoiceRosterChanged { .. }))
            .map(roster_of)
            .collect::<Vec<_>>()
    };
    let b = voice_row(3, 10, false);
    assert_eq!(
        ready(&mut s, std::slice::from_ref(&b)),
        [vec![b.clone()]],
        "another roster"
    );
    assert!(ready(&mut s, &[b]).is_empty(), "the same roster");
}
