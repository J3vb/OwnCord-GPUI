//! Sharing a screen or window: the picker (UI-156) and the card (UI-157).

use std::cell::Cell;
use std::collections::HashSet;

use gpui::RenderImage;
use owncord_client::images::picture_frame;
use owncord_client::types::{
    GivesWay, Picture, Resumes, ShareMode, ShareQuality, ShareTest, SoundShareState,
};
use owncord_ui::{Key, Text, Toast, ToastKind};

use super::*;

/// Longer than a source is picked before its large picture is taken.
const SETTLED: Duration = Duration::from_millis(200);
const SCREEN: ScreenSource = ScreenSource::Screen { monitor: 1 };
const GAME: ScreenSource = ScreenSource::Window {
    window: 7,
    process: 70,
};
const NOTES: ScreenSource = ScreenSource::Window {
    window: 8,
    process: 80,
};

/// The sources of one round of pictures, and the width asked for.
type Taken = (Vec<ScreenSource>, u32);

/// The screens and windows of the PC, and which pictures were asked for.
#[derive(Clone)]
pub(super) struct Screens {
    sources: Rc<RefCell<Result<Vec<ShareableScreen>, ScreenShareProblem>>>,
    /// Those that give no picture, as a minimised window.
    dark: Rc<RefCell<HashSet<ScreenSource>>>,
    taken: Rc<RefCell<Vec<Taken>>>,
    /// The desktop's own dialog picks: the number of its next question.
    asks: Rc<Cell<Option<u32>>>,
    /// It is there, but the user has to want it (Windows).
    may_ask: Rc<Cell<bool>>,
    /// The user sees that they are taken.
    pub(super) show: Rc<Cell<bool>>,
}

impl Default for Screens {
    fn default() -> Self {
        let all = [
            (SCREEN, "", 1),
            (GAME, "Starfall", 0),
            (NOTES, "notes.py", 0),
        ];
        let all = all.map(|(source, title, number)| ShareableScreen {
            source,
            title: title.into(),
            number,
            size: HD,
            refresh: None,
        });
        Self {
            sources: Rc::new(RefCell::new(Ok(all.into()))),
            dark: Rc::default(),
            taken: Rc::default(),
            asks: Rc::default(),
            may_ask: Rc::default(),
            show: Rc::default(),
        }
    }
}

impl Screens {
    pub(super) fn asked_by_the_desktop(&self, wanted: bool) -> Option<ScreenSource> {
        let ask = self.asks.get().filter(|_| wanted || !self.may_ask.get())?;
        self.asks.set(Some(ask + 1));
        Some(ScreenSource::Desktop { ask })
    }

    pub(super) fn list(&self) -> Result<Vec<ShareableScreen>, ScreenShareProblem> {
        self.sources.borrow().clone()
    }

    pub(super) fn previews(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        each: EachPreview,
        cx: &mut App,
    ) -> Task<()> {
        let taken = (sources.clone(), at_least.width);
        self.taken.borrow_mut().push(taken);
        let dark = Rc::clone(&self.dark);
        cx.spawn(async move |cx| {
            for source in sources {
                if dark.borrow().contains(&source) {
                    continue;
                }
                let size = PictureSize {
                    width: 16,
                    height: 9,
                };
                let bgra = vec![0; 16 * 9 * 4];
                let frame = picture_frame(Picture { size, bgra }).unwrap();
                let image = Arc::new(RenderImage::new(vec![frame]));
                cx.update(|cx| each(source, image, cx));
            }
        })
    }
}

fn share(source: ScreenSource, mode: ShareMode, quality: ShareQuality, fps: u32) -> ScreenShare {
    ScreenShare {
        source,
        quality,
        mode,
        fps,
        cursor: true,
        copy: false,
        test: None,
    }
}

impl Call {
    fn off(cx: &mut TestAppContext) -> Self {
        Self::open(cx, CameraState::Off, size(px(1200.), px(800.)))
    }

    /// Binds Alt+L to the screen share.
    pub(super) fn share_key_alt_l(&mut self) {
        let pick = owncord_client::keybinds::KeyCombo {
            key: owncord_client::platform::global_keys::KeyCode::from_key_name("l").unwrap(),
            ctrl: false,
            shift: false,
            alt: true,
        };
        let key = owncord_client::SettingValue::Int(pick.code());
        self.store
            .set(owncord_client::settings::registry::SCREEN_SHARE_KEY, key)
            .unwrap();
        let store = Arc::clone(&self.store);
        self.vcx.update(|w, cx| {
            w.activate_window();
            let keys = owncord_client::keybinds::Keys::load(&store);
            feat_voice_ui::rebind(&keys, cx);
        });
    }

    /// What the engine says of the shared screen.
    pub(super) fn sharing(&mut self, screen: ScreenShareState, sound: SoundShareState) {
        self.vcx.update(|_, cx| {
            let status = self.models.read(cx).voice.read(cx).status().clone();
            let CallStatus::Held {
                owner,
                mut media,
                moved,
            } = status
            else {
                panic!("no call");
            };
            media.screen = screen;
            media.share_sound = sound;
            let status = CallStatus::Held {
                owner,
                media,
                moved,
            };
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    fn keys(&mut self, keys: &str) {
        self.vcx.simulate_keystrokes(keys);
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_window_is_picked_and_goes_live_as_chosen(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    assert!(c.shown("share-picker"));
    assert_eq!(c.asked(), [], "nobody sees anything yet");
    assert!(c.shown("share-source-0") && !c.shown("share-source-1"));

    c.click("share-tab-windows");
    c.click("share-source-1");
    c.click("share-source-0");
    // Smooth motion brings its own rate; the quality is changed after it.
    c.click("share-mode-1");
    c.click("share-quality-3");
    c.click("share-sound");
    c.click("share-go");
    let motion = share(GAME, ShareMode::Motion, ShareQuality::Source, 60);
    assert_eq!(c.asked(), [Asked::Share(Some(motion), false)]);
    assert!(!c.shown("share-picker"));
}

/// Where only the desktop knows the screens, its dialog opens in place of the
/// picker, and the card has no name of what is shared. All of the computer's
/// sound goes along only when the user says so.
#[gpui::test]
fn the_desktops_own_dialog_takes_the_place_of_the_picker(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.screens.asks.set(Some(5));
    let ask = |ask| ScreenSource::Desktop { ask };
    c.click("call-screen");
    assert!(!c.shown("share-picker"));
    let first = share(ask(5), ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(first), false)]);

    // The user can stop it while the desktop still asks.
    c.sharing(ScreenShareState::Starting, SoundShareState::Off);
    c.click("call-screen");
    assert!(c.shown("share-card") && !c.shown("share-card-name"));
    c.click("share-card-mode-1");
    let motion = share(ask(5), ShareMode::Motion, ShareQuality::High, 60);
    assert_eq!(c.asked(), [Asked::Share(Some(motion), false)]);
    c.click("share-card-sound");
    assert_eq!(c.asked(), [Asked::Share(Some(motion), true)]);
    c.click("share-change");
    assert!(!c.shown("share-picker") && !c.shown("share-card"));
    let next = ScreenShare {
        source: ask(6),
        ..motion
    };
    assert_eq!(c.asked(), [Asked::Share(Some(next), true)]);
}

/// With the setting on, the picker only asks how to share; Windows' own then
/// asks what. Another source is asked for at once, and never brings along
/// more sound than before.
#[gpui::test]
fn the_picker_of_windows_comes_after_the_choices(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.screens.asks.set(Some(5));
    c.screens.may_ask.set(true);
    let ask = |ask| ScreenSource::Desktop { ask };

    // Off, the list is there.
    c.click("call-screen");
    assert!(c.shown("share-source-0") && !c.shown("share-windows-asks"));
    c.click("share-go");
    let own = share(SCREEN, ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(own), true)]);
    c.sharing(ScreenShareState::On, SoundShareState::On);
    (c.store)
        .set(registry::SHARE_WINDOWS_PICKER, SettingValue::Bool(true))
        .unwrap();
    c.click("call-screen");
    c.click("share-change");
    assert!(!c.shown("share-picker"));
    let next = share(ask(5), ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(next), false)]);
    c.sharing(ScreenShareState::Off, SoundShareState::Off);

    c.click("call-screen");
    assert!(c.shown("share-windows-asks") && !c.shown("share-source-0"));
    assert_eq!(c.asked(), [], "it waits for the choices");
    c.click("share-mode-1");
    c.click("share-sound");
    c.click("share-go");
    let motion = share(ask(6), ShareMode::Motion, ShareQuality::High, 60);
    assert_eq!(c.asked(), [Asked::Share(Some(motion), true)]);
    assert!(!c.shown("share-picker"));
}

#[gpui::test]
fn the_settings_give_the_first_choices(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    let text = |word: &str| SettingValue::Text(word.into());
    c.store.set(registry::SHARE_MODE, text("motion")).unwrap();
    c.store.set(registry::SHARE_FPS, text("15")).unwrap();
    (c.store
        .set(registry::SHARE_CURSOR, SettingValue::Bool(false)))
    .unwrap();
    c.store
        .set(registry::SHARE_COPY, SettingValue::Bool(true))
        .unwrap();
    c.click("call-screen");
    c.click("share-go");
    let share = ScreenShare {
        cursor: false,
        copy: true,
        ..share(SCREEN, ShareMode::Motion, ShareQuality::High, 15)
    };
    assert_eq!(c.asked(), [Asked::Share(Some(share), true)]);
}

#[gpui::test]
fn the_picker_works_with_keys_alone(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("right down enter");
    let notes = share(NOTES, ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(notes), true)]);
    // Each list remembers its own pick, and the ends meet.
    c.click("call-screen");
    c.keys("left up right up left enter");
    assert_eq!(c.asked(), [Asked::Share(Some(notes), true)]);
    c.click("call-screen");
    c.keys("escape");
    assert!(!c.shown("share-picker"));
    c.click("call-screen");
    c.click("share-cancel");
    assert!(!c.shown("share-picker"));
    assert_eq!(c.asked(), []);
}

/// With the keyboard on a choice, Left and Right do not turn to the other
/// list.
#[gpui::test]
fn the_arrows_on_a_choice_leave_the_list_alone(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    // Close, the two tabs, the screen, then the choices.
    c.keys("tab tab tab tab tab tab right");
    c.click("share-go");
    let share = share(SCREEN, ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(share), true)]);
}

/// The pictures stay fresh while the picker is open, and only then.
#[gpui::test]
fn pictures_are_taken_for_as_long_as_somebody_picks(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.screens.dark.borrow_mut().insert(NOTES);
    c.click("call-screen");
    c.pass(SETTLED);
    let taken = |c: &Call| std::mem::take(&mut *c.screens.taken.borrow_mut());
    let first = taken(&c);
    assert!(
        first.contains(&(vec![SCREEN, GAME, NOTES], 200)),
        "{first:?}"
    );
    assert!(first.contains(&(vec![SCREEN], 760)), "{first:?}");
    c.pass(Duration::from_secs(2));
    assert_eq!(taken(&c).len(), 2, "one round more");
    // Not of one that the user only passes.
    c.click("share-tab-windows");
    c.click("share-source-1");
    c.pass(SETTLED);
    assert_eq!(taken(&c), [(vec![NOTES], 760)]);
    c.keys("escape");
    c.pass(Duration::from_secs(10));
    assert_eq!(taken(&c), []);
}

/// A game that starts while the picker is open comes into the list, and a
/// window that closes leaves it, also where the pictures are taken once.
#[gpui::test]
fn the_list_follows_the_windows(cx: &mut TestAppContext) {
    for show in [false, true] {
        let mut c = Call::off(cx);
        c.screens.show.set(show);
        c.click("call-screen");
        c.click("share-tab-windows");
        c.click("share-source-1");
        c.pass(SETTLED);
        c.screens.taken.borrow_mut().clear();

        let new = ScreenSource::Window {
            window: 9,
            process: 90,
        };
        let all = c.screens.list().unwrap();
        let mut game = all[1].clone();
        (game.source, game.title) = (new, "Moonrise".into());
        // The system has the last used one first.
        *c.screens.sources.borrow_mut() = Ok(vec![game, all[2].clone(), all[0].clone()]);
        c.pass(Duration::from_secs(4));
        assert!(c.shown("share-source-1") && !c.shown("share-source-2"));
        let taken: HashSet<_> = (c.screens.taken.borrow().iter())
            .flat_map(|t| t.0.clone())
            .collect();
        assert!(taken.contains(&new) && !taken.contains(&GAME), "{taken:?}");
        assert_eq!(taken.contains(&NOTES), !show, "{taken:?}");
        // What was picked still is.
        c.keys("enter");
        let notes = share(NOTES, ShareMode::Detail, ShareQuality::High, 30);
        assert_eq!(c.asked(), [Asked::Share(Some(notes), true)]);

        // The picked one closes: no other one goes live in its place.
        c.click("call-screen");
        c.click("share-tab-windows");
        c.click("share-source-0");
        *c.screens.sources.borrow_mut() = Ok(vec![all[0].clone(), all[2].clone()]);
        c.pass(Duration::from_secs(2));
        c.keys("enter");
        c.click("share-go");
        assert_eq!(c.asked(), []);
        c.click("share-source-0");
        c.click("share-go");
        assert_eq!(c.asked(), [Asked::Share(Some(notes), true)]);
    }
}

/// Edge case: the picker is open and nobody can see it.
#[gpui::test]
fn no_pictures_are_taken_behind_the_settings(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.pass(SETTLED);
    let rounds = |c: &mut Call| {
        c.screens.taken.borrow_mut().clear();
        c.pass(Duration::from_secs(20));
        c.screens.taken.borrow().len()
    };
    assert!(rounds(&mut c) > 0);
    for covered in [true, false] {
        c.host.update(&mut c.vcx, |h, cx| {
            h.covered = covered;
            cx.notify();
        });
        // What had begun ends.
        c.pass(Duration::from_secs(4));
        assert_eq!(rounds(&mut c) == 0, covered);
    }
}

/// Before Windows 11 a frame shows around what a picture is taken of.
#[gpui::test]
fn pictures_that_show_are_taken_once(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.screens.show.set(true);
    c.click("call-screen");
    c.pass(Duration::from_secs(20));
    let mut taken = c.screens.taken.borrow().clone();
    taken.sort_by_key(|t| t.1);
    assert_eq!(
        taken,
        [(vec![SCREEN, GAME, NOTES], 200), (vec![SCREEN], 760)]
    );
}

/// The focus is never left on something that is gone: in the call's window
/// the shortcuts would stop.
#[gpui::test]
fn the_focus_goes_back_when_the_card_and_the_picker_close(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("tile-camera-2");
    let focused = |c: &mut Call| c.vcx.update(|w, cx| w.focused(cx));
    let before = focused(&mut c);
    assert!(before.is_some());
    c.click("call-screen");
    c.keys("enter");
    assert_eq!(focused(&mut c), before);
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    c.click("call-screen");
    assert_ne!(focused(&mut c), before);
    c.keys("escape");
    assert_eq!(focused(&mut c), before);
    c.click("call-screen");
    c.click("share-change");
    c.keys("escape");
    assert!(!c.shown("share-picker"));
    assert_eq!(focused(&mut c), before);
}

#[gpui::test]
fn the_calls_own_window_keeps_its_keys_and_takes_its_card_along(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("enter");
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    c.frames(2);
    let press = |out: &mut VisualTestContext| {
        out.run_until_parked();
        let at = out.debug_bounds("call-screen").unwrap().center();
        out.simulate_click(at, Modifiers::none());
        out.run_until_parked();
        out.debug_bounds("share-card").is_some()
    };
    assert!(press(&mut out));
    c.asked();
    out.simulate_keystrokes("escape ctrl-m");
    assert_eq!(c.asked(), [Asked::Key]);
    assert!(press(&mut out));
    // The share ends by itself.
    c.sharing(ScreenShareState::Off, SoundShareState::Off);
    out.run_until_parked();
    out.simulate_keystrokes("ctrl-m");
    assert_eq!(c.asked(), [Asked::Key]);

    c.sharing(ScreenShareState::On, SoundShareState::Off);
    assert!(press(&mut out));
    // The system closes the window, not a button in it.
    out.update(|w, _| w.remove_window());
    assert!(c.out().is_none());
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    c.frames(2);
    assert!(out.debug_bounds("share-card").is_none());
}

/// Edge case: the call was lost with the connection and is joined again.
#[gpui::test]
fn what_is_shared_can_stop_while_a_lost_call_comes_back(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    let mut lost = |camera, screen, music| {
        c.vcx.update(|_, cx| {
            let status = CallStatus::Joining {
                session: session(),
                channel: ChannelId::new(fixtures::LOUNGE).unwrap(),
                moved: false,
                resumes: Resumes {
                    camera,
                    screen,
                    music,
                },
            };
            c.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        c.click("call-camera");
        c.click("call-screen");
        c.click("call-music");
        assert!(!c.shown("share-picker") && !c.shown("music-picker"));
        assert!(!c.shown("share-card"));
        c.asked()
    };
    assert_eq!(
        lost(true, true, true),
        [
            Asked::Camera(false),
            Asked::Share(None, false),
            Asked::Music(None)
        ]
    );
    assert_eq!(lost(false, false, false), []);
}

#[gpui::test]
fn a_system_that_shares_nothing_says_why(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    *c.screens.sources.borrow_mut() = Err(ScreenShareProblem::Unsupported);
    c.click("call-screen");
    assert!(c.shown("share-empty"));
    c.click("share-go");
    c.keys("enter");
    assert_eq!(c.asked(), []);
}

/// Edge case: the call ends, or becomes another one, under the picker.
#[gpui::test]
fn the_picker_goes_with_the_call_it_was_opened_for(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.hold(fixtures::GENERAL, 2);
    assert!(!c.shown("share-picker"));
    c.click("call-screen");
    c.vcx.update(|_, cx| {
        c.models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, std::time::Instant::now(), cx);
        });
    });
    assert!(!c.shown("share-picker"));
    assert_eq!(c.asked(), []);
}

#[gpui::test]
fn the_card_changes_and_stops_what_is_shared(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("right enter");
    let game = share(GAME, ShareMode::Detail, ShareQuality::High, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(game), true)]);
    c.sharing(ScreenShareState::On, SoundShareState::On);
    assert!(!c.shown("share-card"), "only when it is asked for");

    assert!(!c.shown("card-ring"));
    c.click("call-screen");
    assert!(c.shown("share-card") && !c.shown("share-picker"));
    let ringed = c.vcx.debug_bounds("card-ring").unwrap().center();
    assert_eq!(ringed, c.vcx.debug_bounds("call-screen").unwrap().center());
    assert!(c.shown("share-preview"));
    c.click("share-preview-toggle");
    assert!(!c.shown("share-preview"));
    c.click("share-card-mode-1");
    let motion = share(GAME, ShareMode::Motion, ShareQuality::High, 60);
    assert_eq!(c.asked(), [Asked::Share(Some(motion), true)]);

    // Another window goes on in the same way.
    c.click("share-change");
    assert!(c.shown("share-picker") && !c.shown("share-mode-0"));
    assert!(!c.shown("share-card") && !c.shown("card-ring"));
    c.click("share-source-1");
    c.click("share-go");
    let notes = ScreenShare {
        source: NOTES,
        ..motion
    };
    assert_eq!(c.asked(), [Asked::Share(Some(notes), true)]);

    c.click("call-screen");
    c.click("share-stop");
    assert_eq!(c.asked(), [Asked::Share(None, false)]);
    assert!(!c.shown("share-card"));
}

/// LIVE and "Sound on" only once others get it.
#[gpui::test]
fn the_card_says_what_others_get(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("enter");
    c.sharing(ScreenShareState::Starting, SoundShareState::Starting);
    c.click("call-screen");
    let states = [
        "share-card-starting",
        "share-card-live",
        "share-card-sound-starting",
        "share-card-sound-on",
        "share-card-sound-off",
    ];
    let mut shown = |screen, sound| {
        c.sharing(screen, sound);
        states.map(|name| c.shown(name))
    };
    assert_eq!(
        shown(ScreenShareState::Starting, SoundShareState::Starting),
        [true, false, true, false, false]
    );
    assert_eq!(
        shown(ScreenShareState::On, SoundShareState::On),
        [false, true, false, true, false]
    );
    assert_eq!(
        shown(ScreenShareState::On, SoundShareState::Off),
        [false, true, false, false, true]
    );
}

/// The window picked on the card is gone: the card is about the one before
/// again, so a change of its quality goes to that.
#[gpui::test]
fn the_card_goes_back_to_the_share_that_goes_on(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("right enter");
    c.sharing(ScreenShareState::On, SoundShareState::On);
    c.click("call-screen");
    c.click("share-change");
    c.click("share-source-1");
    c.click("share-go");
    let hide = SettingValue::Bool(false);
    c.store.set(registry::SHARE_CURSOR, hide).unwrap();
    c.vcx.run_until_parked();
    c.asked();
    c.vcx.update(|_, cx| {
        c.models.update(cx, |m, cx| {
            let mut status = m.voice.read(cx).status().clone();
            if let CallStatus::Held { media, .. } = &mut status {
                media.share_kept = Some((NOTES, GAME));
            }
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    });
    c.vcx.run_until_parked();
    // The pointer was hidden while the other one was tried.
    let hidden = |mode, fps| ScreenShare {
        cursor: false,
        ..share(GAME, mode, ShareQuality::High, fps)
    };
    let back = hidden(ShareMode::Detail, 30);
    assert_eq!(c.asked(), [Asked::Share(Some(back), true)]);
    c.click("call-screen");
    c.click("share-card-mode-1");
    let motion = hidden(ShareMode::Motion, 60);
    assert_eq!(c.asked(), [Asked::Share(Some(motion), true)]);
}

#[gpui::test]
fn the_card_goes_with_a_click_beside_it_and_with_the_share(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.click("call-screen");
    c.keys("enter");
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    c.click("call-screen");
    // The button closes it too, also when that click counts as one beside it.
    c.click("call-screen");
    assert!(!c.shown("share-card"));
    c.click("call-screen");
    c.keys("escape");
    assert!(!c.shown("share-card"));
    c.click("call-screen");
    c.vcx
        .simulate_click(point(px(1190.), px(10.)), Modifiers::none());
    assert!(!c.shown("share-card"));
    c.pass(Duration::from_millis(450));
    c.click("call-screen");
    assert!(c.shown("share-card"));
    // The window that was shared is closed.
    c.sharing(ScreenShareState::Off, SoundShareState::Off);
    assert!(!c.shown("share-card"));
    c.click("call-screen");
    assert!(c.shown("share-picker"));
}

/// The settings can change while a screen is shared, and count at once.
#[gpui::test]
fn the_pointer_and_the_copy_follow_the_settings(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    let store = Arc::clone(&c.store);
    let set = |c: &mut Call, key, on| {
        store.set(key, SettingValue::Bool(on)).unwrap();
        c.vcx.run_until_parked();
        c.asked()
    };
    assert_eq!(set(&mut c, registry::SHARE_COPY, true), []);
    c.click("call-screen");
    c.keys("enter");
    c.sharing(ScreenShareState::On, SoundShareState::On);
    let first = ScreenShare {
        copy: true,
        ..share(SCREEN, ShareMode::Detail, ShareQuality::High, 30)
    };
    assert_eq!(c.asked(), [Asked::Share(Some(first), true)]);
    let hidden = ScreenShare {
        cursor: false,
        ..first
    };
    let asked = set(&mut c, registry::SHARE_CURSOR, false);
    assert_eq!(asked, [Asked::Share(Some(hidden), true)]);
    // What a share only begins with changes nothing.
    assert_eq!(set(&mut c, registry::MIRROR_CAMERA, false), []);
    c.sharing(ScreenShareState::Off, SoundShareState::Off);
    assert_eq!(set(&mut c, registry::SHARE_CURSOR, true), []);
}

/// A test mode is for the next share: the one that runs goes on as it began.
#[gpui::test]
fn a_test_mode_waits_for_the_next_share(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    let store = Arc::clone(&c.store);
    let pick = |c: &mut Call, word: &str| {
        let word = SettingValue::Text(word.into());
        store.set(registry::SHARE_TEST, word).unwrap();
        c.vcx.run_until_parked();
    };
    pick(&mut c, "motion-balanced");
    c.click("call-screen");
    c.keys("enter");
    c.sharing(ScreenShareState::On, SoundShareState::On);
    let first = ScreenShare {
        test: Some(ShareTest {
            content: ShareMode::Motion,
            gives_way: GivesWay::Both,
        }),
        ..share(SCREEN, ShareMode::Detail, ShareQuality::High, 30)
    };
    assert_eq!(c.asked(), [Asked::Share(Some(first), true)]);

    pick(&mut c, "legacy");
    assert_eq!(c.asked(), []);
    // What does follow the settings brings no other test mode along.
    let hide = SettingValue::Bool(false);
    store.set(registry::SHARE_CURSOR, hide).unwrap();
    c.vcx.run_until_parked();
    let hidden = ScreenShare {
        cursor: false,
        ..first
    };
    assert_eq!(c.asked(), [Asked::Share(Some(hidden), true)]);

    c.sharing(ScreenShareState::Off, SoundShareState::Off);
    c.click("call-screen");
    c.keys("enter");
    let next = ScreenShare {
        test: None,
        ..hidden
    };
    assert_eq!(c.asked(), [Asked::Share(Some(next), true)]);
}

/// The picked screen share key opens the picker and stops what is shared.
/// Under the settings it only stops.
#[gpui::test]
fn the_screen_share_key_picks_and_stops(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    c.share_key_alt_l();
    c.keys("alt-l");
    assert!(c.shown("share-picker"));
    c.click("share-go");
    c.asked();
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    c.keys("alt-l");
    assert_eq!(c.asked(), [Asked::Share(None, false)]);
}

/// The notice of a share that was lost with the connection opens the picker,
/// and goes once a screen is shared or the call is over.
#[gpui::test]
fn a_lost_share_is_picked_again_from_its_notice(cx: &mut TestAppContext) {
    let mut c = Call::off(cx);
    let lost = |c: &mut Call| {
        let text = Text::new(Key::ShareLost);
        let toast = Toast::new(ToastKind::Warning, text).sticky();
        c.vcx.update(|_, cx| toast.show(cx));
    };
    let said = |c: &mut Call| c.vcx.update(|_, cx| owncord_ui::toast::shown(cx).len());
    let again = |c: &mut Call| {
        c.vcx.update(|w, cx| {
            w.activate_window();
            w.dispatch_action(Box::new(feat_voice_ui::ShareAgain), cx);
        });
        c.vcx.run_until_parked();
    };
    lost(&mut c);
    again(&mut c);
    assert!(c.shown("share-picker"));
    assert_eq!(said(&mut c), 1, "until it works");
    c.click("share-go");
    c.asked();
    c.sharing(ScreenShareState::Starting, SoundShareState::Off);
    assert_eq!(said(&mut c), 0);

    // Pressed late, it leaves the new share alone.
    again(&mut c);
    assert!(!c.shown("share-picker"));
    assert_eq!(c.asked(), []);

    c.sharing(ScreenShareState::Off, SoundShareState::Off);
    lost(&mut c);
    c.set_status(CallStatus::Idle);
    c.vcx.run_until_parked();
    assert_eq!(said(&mut c), 0, "the call is over");
}
