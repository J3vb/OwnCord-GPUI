//! UI-182: the lock of a voice channel with a password, what the people in
//! it play or listen to, and the button that listens to their music.

use owncord_client::types::{
    DeltaGroup, DeltaKind, GameActivity, ListeningActivity, PresenceRow, Rev, SoundShareState,
    UserId, UserStatus,
};
use owncord_viewmodel::Doing;

use super::*;

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn apply(models: &Entity<ViewModels>, kind: DeltaKind, vcx: &mut VisualTestContext) {
    let group = DeltaGroup::new(session(), Rev(200), vec![kind]);
    vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    vcx.run_until_parked();
}

#[gpui::test]
fn a_room_shows_its_lock_and_what_its_people_do(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("voice-lock-10").is_none());
    let channels = vcx.update(|_, cx| {
        let tree = models.read(cx).shown_tree().read(cx);
        let mut rows: Vec<_> = (tree.groups().iter())
            .flat_map(|g| g.channels.iter().cloned())
            .collect();
        for row in rows.iter_mut().filter(|r| r.id == ch(fixtures::LOUNGE)) {
            Arc::make_mut(row).voice.locked = true;
        }
        rows.into()
    });
    apply(
        &models,
        DeltaKind::ChannelTreeChanged { channels },
        &mut vcx,
    );
    let (row, lock) = (
        bounds(&mut vcx, "channel-10"),
        bounds(&mut vcx, "voice-lock-10"),
    );
    assert!(row.contains(&lock.center()));

    let low = bounds(&mut vcx, "participant-2").size.height;
    let does = |user, game, song: Option<&str>| {
        let mut presence = PresenceRow::new(UserStatus::Online);
        presence.activity = GameActivity::new(game, 0);
        presence.listening = song.and_then(|s| ListeningActivity::new(s, "", "Player", 0, 0));
        DeltaKind::PresenceChanged {
            user: uid(user),
            presence: Arc::new(presence),
        }
    };
    apply(&models, does(2, "Hades II", Some("Night Drive")), &mut vcx);
    assert!(bounds(&mut vcx, "participant-2").size.height > low);
    let line = |vcx: &mut VisualTestContext, user| {
        vcx.update(|_, cx| {
            let tree = models.read(cx).shown_tree().read(cx);
            let mut people = tree.voice_participants(ch(fixtures::LOUNGE)).iter();
            people.find(|p| p.user == uid(user))?.doing.clone()
        })
    };
    let game = Doing::Game("Hades II".into());
    assert_eq!(line(&mut vcx, 2), Some(game), "the game before the song");
    apply(&models, does(2, "", Some("Night Drive")), &mut vcx);
    let song = Doing::Song("Night Drive".into());
    assert_eq!(line(&mut vcx, 2), Some(song));
    apply(&models, does(2, "", None), &mut vcx);
    assert_eq!(bounds(&mut vcx, "participant-2").size.height, low);
}

/// The rows that can be above the button.
const ROWS: [&str; 11] = [
    "category-cat:1",
    "category-cat:2",
    "channel-1",
    "channel-2",
    "channel-3",
    "channel-4",
    "channel-10",
    "voice-room-status-10",
    "participant-1",
    "participant-2",
    "participant-3",
];

/// Edge case: the button goes with the music.
#[gpui::test]
fn the_music_of_somebody_is_started_and_stopped_on_their_row(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let share = |sharers: &[i64], own, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| fixtures::music(&models, own, sharers, &[], cx));
        vcx.run_until_parked();
    };
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), Duration::ZERO, cx);
    });
    share(&[2], SoundShareState::On, &mut vcx);
    assert!(
        vcx.debug_bounds("voice-listen-1").is_none(),
        "the user's own"
    );
    let hears = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| models.read(cx).call_grid.read(cx).listening())
    };
    click(&mut vcx, "voice-listen-2");
    assert_eq!(hears(&mut vcx), Some(uid(2)));
    let wide = bounds(&mut vcx, "voice-listen-2").size.width;
    click(&mut vcx, "voice-listen-2");
    assert_eq!(hears(&mut vcx), None);
    assert!(
        bounds(&mut vcx, "voice-listen-2").size.width < wide,
        "Listen"
    );

    // With the keyboard: the button comes after its row.
    let at = bounds(&mut vcx, "voice-listen-2").center().y;
    let above = (ROWS.iter())
        .filter(|r| vcx.debug_bounds(r).is_some_and(|b| b.top() < at))
        .count();
    super::row_keys::tab_to(&shell, &mut vcx, "channels");
    super::row_keys::press(&mut vcx, "home");
    (0..above).for_each(|_| super::row_keys::press(&mut vcx, "down"));
    super::row_keys::press(&mut vcx, "enter");
    assert_eq!(hears(&mut vcx), Some(uid(2)));
    let open = |vcx: &mut VisualTestContext| vcx.update(|_, cx| models.read(cx).call_open(cx));
    assert!(!open(&mut vcx), "the row's own click opens the call");

    share(&[], SoundShareState::Off, &mut vcx);
    assert!(vcx.debug_bounds("voice-listen-2").is_none());
}
