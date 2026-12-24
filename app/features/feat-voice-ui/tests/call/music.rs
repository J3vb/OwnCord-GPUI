//! Sharing music and listening to it: the tile and the bar (UI-160), and the
//! picker (UI-161).

use std::collections::HashMap;

use owncord_client::types::{AppIcon, SharedSound, SoundShareState, VoiceWatching};

use super::*;

/// The apps with sound, and how loud each person's music plays.
#[derive(Clone)]
pub(super) struct Apps {
    apps: Rc<RefCell<Result<Vec<SoundApp>, SoundShareProblem>>>,
    volumes: Rc<RefCell<HashMap<SoundSource, u16>>>,
}

fn id(process: u32) -> SoundAppId {
    SoundAppId {
        process,
        program: "player".into(),
    }
}

fn music(user: UserId) -> SoundSource {
    SoundSource {
        user,
        sound: SharedSound::Music,
    }
}

fn app(process: u32, name: &str, playing: bool) -> SoundApp {
    SoundApp {
        id: id(process),
        name: name.into(),
        icon: playing.then(|| AppIcon {
            width: 2,
            height: 1,
            rgba: [255, 0, 0, 255, 0, 0, 255, 255].into(),
        }),
        playing,
    }
}

impl Default for Apps {
    fn default() -> Self {
        let apps = vec![
            app(1, "Browser", false),
            app(2, "Tunes", true),
            app(3, "Radio", true),
        ];
        Self {
            apps: Rc::new(RefCell::new(Ok(apps))),
            volumes: Rc::default(),
        }
    }
}

impl Apps {
    pub(super) fn list(&self) -> Result<Vec<SoundApp>, SoundShareProblem> {
        self.apps.borrow().clone()
    }

    pub(super) fn volume_of(&self, of: SoundSource) -> u16 {
        self.volumes.borrow().get(&of).copied().unwrap_or(100)
    }

    pub(super) fn set_volume_of(&self, of: SoundSource, percent: u16) {
        self.volumes.borrow_mut().insert(of, percent);
    }

    fn volume(&self, user: UserId) -> u16 {
        self.volume_of(music(user))
    }

    fn set_volume(&self, user: UserId, percent: u16) {
        self.set_volume_of(music(user), percent);
    }
}

impl Call {
    /// Nobody shows video: music has the room.
    fn quiet(cx: &mut TestAppContext) -> Self {
        let mut c = Self::open(cx, CameraState::Off, size(px(1200.), px(800.)));
        c.vcx.update(|_, cx| {
            fixtures::lounge(&c.models, session(), 5, &[], &[], cx);
        });
        c.vcx.run_until_parked();
        c
    }

    fn plays(&mut self, own: SoundShareState, sharers: &[i64], others: &[VoiceWatching]) {
        self.vcx.update(|_, cx| {
            fixtures::music(&self.models, own, sharers, others, cx);
        });
        self.vcx.run_until_parked();
    }

    /// So many apps play sound.
    pub(super) fn many_apps(&mut self, many: u32) {
        let apps = (0..many).map(|n| app(n, &format!("App {n:02}"), true));
        *self.music.apps.borrow_mut() = Ok(apps.collect());
    }

    pub(super) fn press(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn an_app_is_picked_and_its_music_stops_with_the_same_button(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("call-music");
    assert!(c.shown("music-picker"));
    assert_eq!(c.asked(), [], "nothing is shared yet");
    // Those that play come first: Radio, Tunes, Browser.
    c.click("music-app-1");
    c.click("music-go");
    assert_eq!(c.asked(), [Asked::Music(Some(id(2)))]);
    assert!(!c.shown("music-picker"));

    c.plays(SoundShareState::On, &[], &[]);
    assert!(!c.shown("tile-music-1"), "not the user's own");
    c.click("call-music");
    assert_eq!(c.asked(), [Asked::Music(None)]);
    assert!(!c.shown("music-picker"));
}

#[gpui::test]
fn the_app_picker_works_with_keys_and_a_fresh_list(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("call-music");
    c.press("down enter");
    assert_eq!(c.asked(), [Asked::Music(Some(id(2)))]);

    // The picked app stays picked when the list changes around it.
    c.click("call-music");
    c.press("up");
    *c.music.apps.borrow_mut() = Ok(vec![app(1, "Browser", true), app(4, "Aria", true)]);
    c.click("music-refresh");
    c.click("music-go");
    assert_eq!(c.asked(), [Asked::Music(Some(id(1)))]);

    // With the picked one gone, it is the first.
    c.click("call-music");
    *c.music.apps.borrow_mut() = Ok(vec![app(5, "Late", true)]);
    c.click("music-refresh");
    c.click("music-go");
    assert_eq!(c.asked(), [Asked::Music(Some(id(5)))]);
}

#[gpui::test]
fn without_apps_the_picker_says_why_and_shares_nothing(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    for list in [Ok(Vec::new()), Err(SoundShareProblem::Failed)] {
        *c.music.apps.borrow_mut() = list;
        c.click("call-music");
        assert!(c.shown("music-empty") && !c.shown("music-app-0"));
        c.click("music-go");
        c.press("enter");
        assert!(c.shown("music-picker"));
        c.press("escape");
        assert!(!c.shown("music-picker"));
    }
    c.click("call-music");
    c.click("music-close");
    assert!(!c.shown("music-picker"));
    // It goes with the call it was opened for.
    c.click("call-music");
    c.hold(fixtures::GENERAL, 2);
    assert!(!c.shown("music-picker"));
    assert_eq!(c.asked(), []);
}

#[gpui::test]
fn the_tile_and_the_bar_say_whose_music_plays(cx: &mut TestAppContext) {
    let mut c = Call::quiet(cx);
    let hears = VoiceWatching {
        user_id: user(2),
        user_ids: vec![],
        music_id: Some(user(5)),
    };
    c.plays(SoundShareState::Off, &[4, 5], &[hears]);
    assert!(c.shown("tile-music-4") && c.shown("tile-music-5"));
    assert!(c.shown("music-listeners"));
    assert!(!c.shown("music-volume") && !c.shown("listening-bar"));
    assert_eq!(c.asked(), [], "music waits for a press");

    c.click("music-listen-5");
    assert_eq!(c.asked(), [Asked::Listen(Some(user(5)))]);
    assert!(c.shown("music-volume") && c.shown("listening-bar"));
    // One at a time.
    c.click("music-listen-4");
    assert_eq!(c.asked(), [Asked::Listen(Some(user(4)))]);
    c.click("music-listen-4");
    assert_eq!(c.asked(), [Asked::Listen(None)]);
    assert!(!c.shown("listening-bar"));
    c.click("music-listen-4");
    c.click("listening-stop");
    let asked = [Asked::Listen(Some(user(4))), Asked::Listen(None)];
    assert_eq!(c.asked(), asked);
    assert!(!c.shown("music-volume"));
}

/// The tile takes the arrows like the videos (D-510).
#[gpui::test]
fn the_keyboard_listens_to_the_music(cx: &mut TestAppContext) {
    let mut c = Call::quiet(cx);
    c.plays(SoundShareState::Off, &[4, 5], &[]);
    // Tab reaches the first of the two tiles and then its button, the
    // arrow the other tile.
    for _ in 0..12 {
        c.type_keys("tab enter");
        if c.asked().contains(&Asked::Listen(Some(user(4)))) {
            break;
        }
        // A stop before it opened its menu, which the next Tab only closes.
        let menu = |k: &gpui::KeyContext| k.contains("PopupMenu");
        if (c.vcx).update(|window, _| window.context_stack().iter().any(menu)) {
            c.type_keys("tab");
        }
    }
    assert!(c.shown("listening-bar"));
    c.type_keys("shift-tab end tab enter");
    assert_eq!(c.asked(), [Asked::Listen(Some(user(5)))]);
}

#[gpui::test]
fn the_volume_is_kept_for_each_person(cx: &mut TestAppContext) {
    let mut c = Call::quiet(cx);
    c.music.set_volume(user(4), 30);
    c.plays(SoundShareState::Off, &[4, 5], &[]);
    c.click("music-listen-5");
    c.click("music-volume");
    let now = c.music.volume(user(5));
    assert!((30..70).contains(&now), "the middle of the row, {now}");
    assert_eq!(c.music.volume(user(4)), 30);
    c.click("music-listen-4");
    c.vcx.run_until_parked();
    assert_eq!(c.music.volume(user(4)), 30, "opening it changes nothing");
}

/// A short stop, as when the sharer picks another app, is no end; a long one
/// is.
#[gpui::test]
fn listening_outlasts_a_short_stop(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.plays(SoundShareState::Off, &[5], &[]);
    c.click("music-listen-5");
    c.asked();
    c.plays(SoundShareState::Off, &[], &[]);
    assert!(!c.shown("listening-bar"));
    c.pass(Duration::from_secs(14));
    c.plays(SoundShareState::Off, &[5], &[]);
    assert!(c.shown("listening-bar"));
    c.pass(Duration::from_secs(14));
    assert_eq!(c.asked(), []);

    c.plays(SoundShareState::Off, &[], &[]);
    c.pass(Duration::from_secs(16));
    assert_eq!(c.asked(), [Asked::Listen(None)]);
    c.plays(SoundShareState::Off, &[5], &[]);
    assert!(!c.shown("listening-bar"), "a new press starts it");
}

/// The listener's own connection is away: the sharer did not stop.
#[gpui::test]
fn listening_outlasts_a_lost_connection_of_ones_own(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.plays(SoundShareState::Off, &[5], &[]);
    c.click("music-listen-5");
    c.asked();
    c.reconnects();
    c.pass(Duration::from_secs(60));
    assert_eq!(c.asked(), []);
    c.hold(fixtures::LOUNGE, 1);
    c.plays(SoundShareState::Off, &[5], &[]);
    assert!(c.shown("listening-bar"));

    // It stopped just before the connection went, and is not back after it.
    c.plays(SoundShareState::Off, &[], &[]);
    c.pass(Duration::from_secs(10));
    c.reconnects();
    c.pass(Duration::from_secs(60));
    c.hold(fixtures::LOUNGE, 1);
    c.pass(Duration::from_secs(14));
    assert_eq!(c.asked(), []);
    c.pass(Duration::from_secs(2));
    assert_eq!(c.asked(), [Asked::Listen(None)]);
}

/// Beside a shared screen a tile has room for its button only.
#[gpui::test]
fn a_low_tile_still_starts_the_music(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.plays(SoundShareState::Off, &[5], &[]);
    c.click("music-listen-5");
    assert_eq!(c.asked(), [Asked::Listen(Some(user(5)))]);
    assert!(!c.shown("music-volume") && c.shown("listening-bar"));
    let (tile, button) = (c.width("tile-music-5"), c.width("music-listen-5"));
    assert!(button <= tile, "{button} in {tile}");
}

/// A new connection to the same call starts silent in the client.
#[gpui::test]
fn a_rejoined_call_goes_on_with_the_music(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.plays(SoundShareState::Off, &[5], &[]);
    c.click("music-listen-5");
    c.asked();
    c.hold(fixtures::LOUNGE, 9);
    assert_eq!(c.asked(), [Asked::Listen(Some(user(5)))]);
}

/// Their volume menu has a slider for each sound a person shares, and none
/// for one who shares nothing.
#[gpui::test]
fn the_volume_menu_has_what_a_person_shares(cx: &mut TestAppContext) {
    let mut c = Call::quiet(cx);
    let of = |user: i64| UserId::new(user).unwrap();
    c.plays(SoundShareState::Off, &[2], &[]);
    let open = |c: &mut Call, user: i64| {
        c.vcx.update(|window, cx| {
            let view = (c.ui.volumes)(session(), of(user), window, cx);
            c.host.update(cx, |h, cx| {
                h.volumes = Some(view);
                cx.notify();
            });
        });
        c.vcx.run_until_parked();
    };
    open(&mut c, 4);
    assert!(!c.shown("volume-music") && !c.shown("volume-stream"));
    open(&mut c, 2);
    assert!(c.shown("volume-music") && !c.shown("volume-stream"));
    let row = c.vcx.debug_bounds("volume-music").unwrap();
    // On the slider: under the label, between the sign and the percentage.
    let at = point(row.center().x, row.bottom() - px(14.));
    c.vcx.simulate_click(at, Modifiers::none());
    c.vcx.run_until_parked();
    let now = c.music.volume(of(2));
    assert!((30..70).contains(&now), "{now}");

    // They share a screen too, and then no music any more.
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[], &[2], cx);
    });
    let music = c.vcx.debug_bounds("volume-music").map(|b| b.top());
    let stream = c.vcx.debug_bounds("volume-stream").map(|b| b.top());
    assert!(stream.is_some() && stream < music);
    c.plays(SoundShareState::Off, &[], &[]);
    assert!(!c.shown("volume-music") && c.shown("volume-stream"));
}
