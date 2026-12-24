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
