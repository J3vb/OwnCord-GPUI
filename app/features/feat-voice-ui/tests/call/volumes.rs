//! The volumes in the menu of a tile and of a person.

use std::collections::HashMap;

use owncord_client::types::SharedSound;

use super::people::right_click;
use super::*;

/// How the people of the call play here.
#[derive(Clone, Default)]
pub(super) struct Voices(Rc<RefCell<HashMap<UserId, PeerSound>>>);

impl Voices {
    pub(super) fn of(&self, user: UserId) -> PeerSound {
        let known = self.0.borrow().get(&user).copied();
        known.unwrap_or(PeerSound::DEFAULT)
    }

    pub(super) fn set(&self, user: UserId, sound: PeerSound) {
        self.0.borrow_mut().insert(user, sound);
    }
}

fn stream(n: i64) -> SoundSource {
    SoundSource {
        user: user(n),
        sound: SharedSound::Stream,
    }
}

impl Call {
    fn voice(&self, n: i64) -> (u16, bool) {
        let sound = self.voices.of(user(n));
        (sound.volume.percent(), sound.muted)
    }
}

/// The sliders of a shared screen's menu move with the mouse and leave the
/// menu open: the voice of who shares, up to twice as loud, and the screen.
#[gpui::test]
fn the_menu_of_a_shared_screen_has_both_volumes(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    right_click(&mut c, "tile-screen-3");
    c.click("menu-volume-heron's voice");
    let (voice, _) = c.voice(3);
    assert!((90..=110).contains(&voice), "{voice}");
    assert_eq!(c.music.volume_of(stream(3)), 100);
    c.click("menu-volume-Stream volume");
    let now = c.music.volume_of(stream(3));
    assert!((40..=60).contains(&now), "{now}");
    assert!(c.shown("menu-volume-Stream volume"), "still open");

    // A camera has no sound of its own, and nobody turns themselves down.
    c.press("escape");
    right_click(&mut c, "tile-camera-2");
    assert!(c.shown("menu-volume-fox's voice") && !c.shown("menu-volume-Stream volume"));
    c.press("escape");
    right_click(&mut c, "tile-camera-1");
    assert!(!c.shown("menu-volume-You's voice"));
}

/// Tab goes to the sliders and stays in the menu; the arrows change them,
/// and up and down go on among the entries.
#[gpui::test]
fn the_volumes_take_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    right_click(&mut c, "tile-screen-3");
    c.press("tab right right");
    assert_eq!(c.voice(3), (110, false));
    c.press("tab left");
    assert_eq!(c.music.volume_of(stream(3)), 95);
    c.press("shift-tab left");
    assert_eq!(c.voice(3), (105, false));
    // Past the last one is the menu again.
    c.press("tab tab right");
    assert_eq!((c.voice(3).0, c.music.volume_of(stream(3))), (105, 95));
    // Under the profile and the message.
    c.press("tab down down down enter");
    assert_eq!(c.voice(3), (105, true));
    assert!(!c.shown("menu-volume-heron's voice"), "closed by an entry");

    // The mute keeps the place of the slider, which ends it.
    right_click(&mut c, "tile-screen-3");
    c.press("tab right");
    assert_eq!(c.voice(3), (110, false));
    c.press("escape");
    right_click(&mut c, "tile-screen-3");
    c.press("down down down down enter");
    assert_eq!(c.music.volume_of(stream(3)), 0);
    right_click(&mut c, "tile-screen-3");
    c.press("down down down down enter");
    assert_eq!(c.music.volume_of(stream(3)), 100);
}

/// Somebody without video has their volume in their menu too.
#[gpui::test]
fn a_person_without_video_has_their_volume(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    right_click(&mut c, "tile-person-5");
    c.press("tab end");
    assert_eq!(c.voice(5), (200, false));
}
