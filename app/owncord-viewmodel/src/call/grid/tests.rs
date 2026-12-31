//! Tests of the call's grid and its layout.

use super::*;
use crate::call::stage::{BOTTOM_STRIP, PeoplePlace, SIDE_STRIP, TileKey};
use crate::call::tile_pack::PackRect;

const ME: i64 = 1;

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn place(channel: i64) -> Option<(SessionId, ChannelId)> {
    Some((SessionId::new(1).unwrap(), ChannelId::new(channel).unwrap()))
}

fn person(n: i64, camera: bool, live: bool) -> CallPerson {
    CallPerson {
        there: Attendance::Here,
        user: uid(n),
        name: format!("p{n}").into(),
        avatar: None,
        game: None,
        me: n == ME,
        speaking: false,
        muted: false,
        deafened: false,
        camera,
        live,
        music: false,
        blocked: false,
    }
}

fn screen(n: i64) -> VideoSource {
    VideoSource {
        user: uid(n),
        kind: VideoKind::Screen,
    }
}

fn camera(n: i64) -> VideoSource {
    VideoSource {
        user: uid(n),
        kind: VideoKind::Camera,
    }
}

/// Me, one with camera and screen, one with a camera, one with neither.
fn grid() -> CallGrid {
    let mut g = CallGrid::new();
    g.set_people(place(10), people());
    g
}

fn people() -> Vec<CallPerson> {
    vec![
        person(ME, true, false),
        person(2, true, true),
        person(3, true, false),
        person(4, false, false),
    ]
}

fn keys(g: &CallGrid, w: f32, h: f32) -> Vec<TileKey> {
    g.layout(w, h).tiles.into_iter().map(|(k, _)| k).collect()
}

#[test]
fn a_screen_waits_for_the_user_and_a_camera_plays() {
    let mut g = grid();
    assert!(!g.plays(screen(2)));
    assert!(g.plays(camera(2)) && g.plays(camera(ME)));
    assert!(g.play(screen(2), true));
    assert!(!g.play(screen(2), true), "twice is once");
    assert_eq!(g.watched(), [uid(2)]);
    // A share that ends is forgotten after a while; a camera's Stop is
    // not.
    g.play(camera(3), false);
    let mut off = people();
    off[1].live = false;
    off[2].camera = false;
    g.set_people(place(10), off);
    assert!(g.let_go(g.endings()).is_some());
    assert!(g.watched().is_empty());
    g.set_people(place(10), people());
    assert!(!g.plays(screen(2)) && !g.plays(camera(3)));
    // Until its owner leaves.
    g.set_people(place(10), people()[..2].to_vec());
    g.set_people(place(10), people());
    assert!(g.plays(camera(3)));
}

#[test]
fn the_users_own_screen_hides_until_the_next_one() {
    let mut g = grid();
    let shares = |live| {
        let mut all = people();
        let me = all.iter_mut().find(|p| p.me).unwrap();
        me.live = live;
        all
    };
    let own = screen(ME);
    g.set_people(place(10), shares(true));
    assert!(g.plays(own) && !g.play(own, true));
    g.set_stage(Some(own));
    assert!(g.play(own, false) && !g.plays(own));
    assert_eq!(g.stage(), None);
    assert!(g.videos().any(|v| v == own), "its tile stays");
    assert!(g.watched().is_empty(), "nobody is told");
    assert!(g.play(own, true) && g.plays(own));
    g.play(own, false);
    g.set_people(place(10), shares(false));
    g.set_people(place(10), shares(true));
    assert!(g.plays(own));
    assert!(!g.play(camera(ME), false), "a camera is turned off instead");
}

fn watching(user: i64, screens: &[i64], music: Option<i64>) -> VoiceWatching {
    VoiceWatching {
        user_id: uid(user),
        user_ids: screens.iter().map(|n| uid(*n)).collect(),
        music_id: music.map(uid),
    }
}

#[test]
fn music_has_a_tile_and_says_who_listens() {
    let names = |who: Vec<&CallPerson>| -> Vec<i64> { who.iter().map(|p| p.user.get()).collect() };
    let mut g = grid();
    let mut playing = people();
    for at in [0, 1, 3] {
        playing[at].music = true;
    }
    g.set_people(place(10), playing.clone());
    let l = keys(&g, 900.0, 600.0);
    assert!(!l.contains(&TileKey::Music(uid(ME))), "not the user's own");
    assert!(l.contains(&TileKey::Music(uid(2))) && l.contains(&TileKey::Music(uid(4))));

    assert!(
        !g.listen(Some(uid(3))) && !g.listen(Some(uid(ME))),
        "no music"
    );
    assert!(g.listen(Some(uid(4))) && !g.listen(Some(uid(4))));
    assert!(g.set_others([watching(3, &[2], Some(4)), watching(9, &[2], None)].into()));
    g.play(screen(2), true);
    assert_eq!(names(g.listeners(uid(4))), [ME, 3]);
    assert_eq!(names(g.viewers(uid(2))), [ME, 3], "9 is not in the call");
    assert!(g.listeners(uid(2)).is_empty());

    // The music stops for a moment: the user still listens.
    g.set_people(place(10), people());
    assert_eq!((g.listening(), g.hears()), (Some(uid(4)), None));
    g.set_people(place(10), playing);
    assert_eq!(g.hears().map(|p| p.user), Some(uid(4)));
    g.set_people(place(10), people()[..3].to_vec());
    assert_eq!(g.listening(), None, "gone");
}

#[test]
fn music_alone_is_a_tile_beside_the_people() {
    let mut g = CallGrid::new();
    let mut two = vec![person(ME, false, false), person(2, false, false)];
    two[1].music = true;
    g.set_people(place(10), two);
    let l = g.layout(900.0, 600.0);
    assert_eq!(l.tiles[0].0, TileKey::Music(uid(2)));
    assert!(matches!(l.people, PeoplePlace::Strip { .. }));
}

#[test]
fn cameras_wait_for_a_click_when_they_do_not_play_by_themselves() {
    let mut g = grid();
    g.set_choices(CallViewChoices {
        auto_play: false,
        ..CallViewChoices::default()
    });
    assert!(!g.plays(camera(2)) && g.plays(camera(ME)));
    g.play(camera(2), true);
    assert!(g.plays(camera(2)) && !g.plays(camera(3)));
    g.play(camera(2), false);
    assert!(!g.plays(camera(2)));
}

/// Whom the user blocked shows no picture by itself; a click still does.
#[test]
fn a_blocked_persons_camera_waits_for_a_click() {
    let mut g = grid();
    assert!(g.plays(camera(2)) && g.plays(camera(3)));
    let mut people = g.people().to_vec();
    for p in &mut people {
        p.blocked = p.user == uid(2);
    }
    g.set_people(place(10), people.clone());
    assert!(!g.plays(camera(2)) && g.plays(camera(3)));
    assert!(g.play(camera(2), true) && g.plays(camera(2)));
    assert!(g.play(camera(2), false) && !g.plays(camera(2)));
    // Unblocked, it plays unless the user stopped it.
    assert!(g.play(camera(2), true));
    people.iter_mut().for_each(|p| p.blocked = false);
    g.set_people(place(10), people);
    assert!(g.plays(camera(2)));
}

#[test]
fn the_stage_gives_the_earlier_arrangement_back() {
    let mut g = grid();
    g.set_size(camera(3), TileSize::Large);
    g.toggle_pin(camera(2));
    assert_eq!(g.size(camera(2)), TileSize::Large);

    g.set_stage(Some(screen(2)));
    assert_eq!(g.stage(), Some(screen(2)));
    assert!(g.pinned(screen(2)) && !g.pinned(camera(2)));
    assert_eq!(g.size(camera(3)), TileSize::Small);
    // A choice made meanwhile is kept, also after.
    g.set_size(camera(ME), TileSize::Large);
    assert_eq!(g.size(camera(ME)), TileSize::Large);
    g.set_stage(None);
    assert!(g.pinned(camera(2)) && !g.pinned(screen(2)));
    assert_eq!(g.size(camera(3)), TileSize::Large);
    assert_eq!(g.size(camera(ME)), TileSize::Large);
    assert_eq!(g.size(screen(2)), TileSize::Large, "as every screen");
}

#[test]
fn a_size_an_unpin_a_stop_or_the_end_of_the_tile_ends_the_stage() {
    let mut g = grid();
    g.set_stage(Some(camera(2)));
    g.set_size(camera(2), TileSize::Small);
    assert_eq!((g.stage(), g.size(camera(2))), (None, TileSize::Small));
    g.set_stage(Some(camera(2)));
    g.toggle_pin(camera(2));
    assert!(g.stage().is_none() && !g.pinned(camera(2)));
    g.set_stage(Some(camera(2)));
    g.play(camera(2), false);
    assert_eq!(g.stage(), None);
    g.set_stage(Some(screen(2)));
    g.set_people(place(10), people()[2..].to_vec());
    assert_eq!(g.stage(), None);
}

#[test]
fn the_stage_button_takes_a_watched_screen_first() {
    let mut g = grid();
    assert_eq!(g.stage_candidate(), Some(camera(2)));
    g.play(screen(2), true);
    assert_eq!(g.stage_candidate(), Some(screen(2)));
    g.set_people(
        place(10),
        vec![person(ME, true, false), person(2, false, true)],
    );
    g.play(screen(2), false);
    assert_eq!(g.stage_candidate(), Some(camera(ME)));
    g.set_people(
        place(10),
        vec![person(ME, false, false), person(2, false, true)],
    );
    assert_eq!(g.stage_candidate(), None);
}

#[test]
fn people_are_cards_a_strip_or_tiles_among_the_others() {
    let mut g = CallGrid::new();
    assert_eq!(g.layout(900.0, 600.0).people, PeoplePlace::Hidden);
    g.set_people(
        place(10),
        vec![person(ME, false, false), person(2, false, false)],
    );
    let l = g.layout(900.0, 600.0);
    assert_eq!(
        (l.people, l.tiles.len(), l.strip_works),
        (PeoplePlace::Cards, 0, false)
    );

    let g0 = grid();
    let below = g0.layout(900.0, 600.0);
    let PeoplePlace::Strip { area, side: false } = below.people else {
        panic!("{below:?}");
    };
    assert_eq!(
        (area.y, area.width, area.height),
        (504.0, 900.0, BOTTOM_STRIP)
    );
    assert_eq!(below.tiles.len(), 4);
    assert!(below.tiles.iter().all(|(_, r)| r.y + r.height <= 504.0));
    let beside = g0.layout(1500.0, 500.0);
    let PeoplePlace::Strip { area, side: true } = beside.people else {
        panic!("{beside:?}");
    };
    assert_eq!(
        (area.x, area.width, area.height),
        (1300.0, SIDE_STRIP, 500.0)
    );

    // No room for a strip.
    let tight = g0.layout(500.0, 270.0);
    assert_eq!(
        (tight.people, tight.strip_works),
        (PeoplePlace::Hidden, false)
    );
    assert_eq!(tight.tiles.last().unwrap().0, TileKey::Person(uid(4)));
}

#[test]
fn the_view_menu_hides_people_and_the_own_camera() {
    let mut g = grid();
    let all = CallViewChoices::default();
    g.set_choices(CallViewChoices {
        strip: false,
        ..all
    });
    let l = g.layout(900.0, 600.0);
    assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, true));
    g.set_choices(CallViewChoices {
        people: false,
        ..all
    });
    let l = g.layout(900.0, 600.0);
    assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, false));
    g.set_choices(CallViewChoices {
        self_camera: false,
        ..all
    });
    assert!(!keys(&g, 900.0, 600.0).contains(&TileKey::Video(camera(ME))));
    // Without a tile I am one of the people without video.
    assert!(g.without_video().any(|p| p.me));

    g.set_choices(all);
    g.set_stage(Some(camera(ME)));
    assert_eq!(g.size(screen(2)), TileSize::Small);
    g.set_choices(CallViewChoices {
        self_camera: false,
        ..all
    });
    assert_eq!(g.stage(), None, "nothing is left on it");
    assert_eq!(g.size(screen(2)), TileSize::Large);
    // Another choice leaves the stage alone.
    g.set_stage(Some(screen(2)));
    g.set_choices(all);
    assert_eq!(g.stage(), Some(screen(2)));
}

#[test]
fn the_stage_is_large_over_a_centred_row() {
    let mut g = grid();
    g.set_choices(CallViewChoices {
        people: false,
        ..CallViewChoices::default()
    });
    g.set_stage(Some(screen(2)));
    let l = g.layout(900.0, 640.0);
    let rect = |k: TileKey| l.tiles.iter().find(|(t, _)| *t == k).unwrap().1;
    let big = rect(TileKey::Video(screen(2)));
    let row: Vec<PackRect> = [ME, 2, 3].map(|n| rect(TileKey::Video(camera(n)))).to_vec();
    assert!(big.width > 800.0 || big.height > 450.0, "{big:?}");
    assert!(
        row.iter()
            .all(|r| r.y == row[0].y && r.y >= big.y + big.height)
    );
    let (left, right) = (row[0].x, 900.0 - row[2].x - row[2].width);
    assert!((left - right).abs() <= 1.0);
    // The people without video stand in that row too, while it has room.
    g.set_choices(CallViewChoices::default());
    let l = g.layout(900.0, 640.0);
    assert_eq!((l.people, l.strip_works), (PeoplePlace::Hidden, true));
    assert_eq!(l.tiles.last().unwrap().0, TileKey::Person(uid(4)));
    let me = TileKey::Video(camera(ME));
    let mine = l.tiles.iter().find(|(t, _)| *t == me).unwrap().1;
    assert_eq!(l.tiles.last().unwrap().1.y, mine.y);
    let narrow = g.layout(380.0, 640.0);
    assert!(matches!(narrow.people, PeoplePlace::Strip { .. }));
    // Too low for a stage: the packer still places every video.
    let low = g.layout(900.0, 250.0);
    assert_eq!(low.tiles.len(), 4);
    assert!(matches!(low.people, PeoplePlace::Strip { side: true, .. }));
}

#[test]
fn a_pin_comes_first_and_a_shape_moves_the_tiles_only_when_it_differs() {
    let mut g = grid();
    g.toggle_pin(camera(3));
    assert_eq!(keys(&g, 900.0, 600.0)[0], TileKey::Video(camera(3)));
    assert!(!g.set_shape(camera(3), 1920, 1080));
    assert!(g.set_shape(camera(3), 640, 480));
    assert!(!g.set_shape(camera(3), 641, 480));
    assert!(!g.set_shape(camera(9), 640, 480), "not in the call");
}

#[test]
fn a_popped_out_video_plays_and_comes_back_when_it_ends() {
    let mut g = grid();
    g.set_stage(Some(screen(2)));
    assert!(g.pop_out(screen(2), true));
    assert_eq!((g.stage(), g.watched()), (None, vec![uid(2)]));
    assert_eq!(g.size(screen(2)), TileSize::Small);
    g.set_stage(Some(screen(2)));
    assert_eq!(g.stage(), None, "it is not here");
    assert_ne!(g.stage_candidate(), Some(screen(2)));
    assert!(!g.pop_out(screen(9), true), "not in the call");
    g.play(screen(2), false);
    assert!(!g.popped(screen(2)));
    g.pop_out(camera(3), true);
    g.set_people(place(10), vec![person(ME, false, false)]);
    assert_eq!(g.pop_outs().count(), 0, "they left");
}

/// Somebody shares again within a moment, with another source or with the
/// sound: who watched goes on watching, where they did.
#[test]
fn a_watched_screen_that_is_shared_again_goes_on() {
    let mut g = grid();
    let mut off = people();
    off[1].live = false;
    g.pop_out(screen(2), true);
    assert!(g.set_people(place(10), off.clone()));
    let first = g.endings();
    assert_eq!(g.ended(screen(2)).map(|p| p.user), Some(uid(2)));
    assert!(g.popped(screen(2)) && g.plays(screen(2)));
    assert_eq!(g.watched(), [uid(2)]);
    g.set_people(place(10), people());
    assert!(g.ended(screen(2)).is_none());
    assert!(g.let_go(first).is_none(), "it came back in time");
    assert!(g.popped(screen(2)) && g.plays(screen(2)));

    // Its owner leaves and does not come back.
    g.set_people(place(10), vec![person(ME, false, false)]);
    let over = g.let_go(g.endings()).unwrap();
    assert_eq!((over.source, over.popped), (screen(2), true));
    assert_eq!(&*over.who.name, "p2");
    assert_eq!((g.videos().count(), g.watched()), (0, vec![]));

    // One that nobody watched goes at once, and so does one the user
    // stops watching meanwhile.
    g.set_people(place(10), people());
    g.set_people(place(10), off.clone());
    assert!(!g.videos().any(|v| v == screen(2)));
    g.set_people(place(10), people());
    g.play(screen(2), true);
    g.set_people(place(10), off);
    assert!(g.play(screen(2), false));
    assert!(!g.videos().any(|v| v == screen(2)));
}

#[test]
fn the_calls_window_goes_along_and_ends_with_the_call() {
    let mut g = grid();
    assert!(g.set_out(true));
    g.set_people(place(11), people());
    assert!(g.out());
    g.set_people(None, Vec::new());
    assert!(!g.out() && !g.set_out(true));
}

#[test]
fn another_call_starts_anew_but_the_choices_stay() {
    let mut g = grid();
    let choices = CallViewChoices {
        chat: false,
        ..CallViewChoices::default()
    };
    g.set_choices(choices);
    g.play(screen(2), true);
    g.toggle_pin(camera(2));
    assert!(g.set_people(place(11), people()));
    assert!(!g.plays(screen(2)) && !g.pinned(camera(2)));
    assert_eq!(g.choices(), choices);
    // A name that is not known for a moment stays.
    let mut nameless = people();
    nameless[1].name = "".into();
    assert!(!g.set_people(place(11), nameless));
    assert_eq!(&*g.person(uid(2)).unwrap().name, "p2");
}

/// Moved to another channel with the own camera over the whole window: it
/// goes on there, and still hides what is under it.
#[test]
fn a_cover_goes_along_to_another_channel() {
    let mut g = grid();
    g.set_covers(true);
    g.set_people(place(11), people());
    assert!(g.covers());
    g.set_people(None, Vec::new());
    assert!(!g.covers());
}
