//! The shortcuts over a faked operating system's side.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use gpui::{KeyDownEvent, Keystroke, Modifiers, TestAppContext};
use owncord_client::SettingValue;
use owncord_client::types::{ChannelId, SessionId, TalkGate};
use owncord_viewmodel::{Talk, fixtures};

use super::page::{AppVoiceKeys, keep_talk_key};
use super::system::{see, show_status};
use super::window::{key_down, key_up, modifiers_changed};
use super::*;

type Sent = Rc<RefCell<Vec<VoiceControl>>>;
type Gates = Arc<Mutex<Vec<TalkGate>>>;

fn joining() -> CallStatus {
    CallStatus::Joining {
        session: SessionId::new(1).unwrap(),
        channel: ChannelId::new(2).unwrap(),
        moved: false,
        resumes: Default::default(),
    }
}

fn started(cx: &mut TestAppContext) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent) {
    let (models, store, sent, _) = started_gated(cx);
    (models, store, sent)
}

fn started_gated(cx: &mut TestAppContext) -> (Entity<ViewModels>, Arc<SettingsStore>, Sent, Gates) {
    let gates = Gates::default();
    let gated = Arc::clone(&gates);
    let store = Arc::new(SettingsStore::new());
    let sent = Sent::default();
    let (st, out) = (Arc::clone(&store), Rc::clone(&sent));
    let models = cx.update(|cx| {
        let models = fixtures::models(cx);
        let (task, calls) = start_with(
            st,
            &models,
            Box::new(move |c| out.borrow_mut().push(c)),
            Box::new(|_| {}),
            Box::new(move |g| gated.lock().unwrap().push(g)),
            cx,
        );
        task.detach();
        calls.detach();
        models
    });
    (models, store, sent, gates)
}

fn polling() -> KeysStatus {
    KeysStatus {
        backend: Backend::Polling,
        ..KeysStatus::default()
    }
}

/// The key goes down or up, as the operating system's side says it: on
/// its own thread first, then to the UI.
fn key(down: bool, cx: &mut TestAppContext) {
    let talk = cx.update(|cx| Arc::clone(&cx.global::<VoiceKeys>().talk));
    std::thread::spawn(move || talk.key(down)).join().unwrap();
    cx.update(|cx| {
        see(
            Held {
                push_to_talk: down,
                ..Held::default()
            },
            cx,
        );
    });
    cx.run_until_parked();
}

fn push_to_talk(store: &SettingsStore, on: bool) {
    let mode = if on {
        registry::PUSH_TO_TALK
    } else {
        registry::VOICE_ACTIVITY
    };
    store
        .set(registry::INPUT_MODE, SettingValue::Text(mode.into()))
        .unwrap();
}

fn press(key: &'static str, held: bool, cx: &mut TestAppContext) -> bool {
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: held,
        prefer_character_input: false,
    };
    cx.update(|cx| key_down(&event, cx))
}

#[gpui::test]
fn the_picked_keys_and_the_second_keys_toggle_once_per_press(cx: &mut TestAppContext) {
    let (_, store, sent) = started(cx);
    assert!(press("ctrl-shift-m", false, cx));
    assert!(press("ctrl-shift-m", true, cx), "held: taken, not toggled");
    // X11 does not say that it is held.
    assert!(press("ctrl-shift-m", false, cx));
    assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
    cx.update(|cx| key_up(Some("m"), cx));
    assert!(press("ctrl-m", false, cx));
    assert_eq!(sent.borrow().last(), Some(&VoiceControl::Mute(false)));
    sent.borrow_mut().clear();

    store
        .set(registry::DEAFEN_KEY, SettingValue::Int(0x77))
        .unwrap();
    for other in ["ctrl-shift-d", "ctrl-alt-m", "shift-m", "ctrl-k"] {
        assert!(!press(other, false, cx), "{other}");
    }
    assert!(sent.borrow().is_empty());
}

/// Edge case: a saved code that names no key (an edited file) leaves
/// that shortcut without a key and the other one working.
#[gpui::test]
fn an_unusable_saved_key_is_no_key(cx: &mut TestAppContext) {
    let (_, store, _) = started(cx);
    store
        .set(registry::MUTE_KEY, SettingValue::Int(0x1B))
        .unwrap();
    assert!(!press("ctrl-shift-m", false, cx));
    assert!(press("ctrl-shift-d", false, cx));
}

/// Edge case: both shortcuts on one key.
#[gpui::test]
fn one_key_for_both_only_mutes(cx: &mut TestAppContext) {
    let (_, store, sent) = started(cx);
    store
        .set(registry::DEAFEN_KEY, SettingValue::Int(0x4D))
        .unwrap();
    let picked = cx.update(|cx| cx.global::<VoiceKeys>().picked());
    assert_eq!(
        (picked.mute, picked.deafen),
        (KeyCode::shortcut(0x4D), None)
    );
    assert!(press("ctrl-shift-m", false, cx));
    assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
}

/// On the keys page a press outside a call only lights up, and while a
/// key is being picked none does anything; in a call the keys work.
#[gpui::test]
fn the_keys_page_tests_a_key_without_using_it(cx: &mut TestAppContext) {
    let (models, _, sent) = started(cx);
    let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
    let held = |cx: &mut TestAppContext| cx.update(|cx| api.now().read(cx).held);
    cx.update(|cx| api.test(true, cx));
    assert!(press("ctrl-shift-m", false, cx));
    assert!(held(cx).mute);
    cx.update(|cx| key_up(Some("m"), cx));
    assert_eq!(held(cx), Held::default());
    assert!(sent.borrow().is_empty(), "a test");

    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    cx.update(|cx| api.picking(true, cx));
    cx.update(|cx| toggle(Toggle::Mute, cx));
    assert!(sent.borrow().is_empty(), "being picked");
    cx.update(|cx| api.picking(false, cx));
    press("ctrl-shift-m", false, cx);
    assert_eq!(*sent.borrow(), [VoiceControl::Mute(true)]);
}

#[gpui::test]
fn push_to_talk_is_watched_in_its_mode_and_on_the_keys_page(cx: &mut TestAppContext) {
    let (models, store, _) = started(cx);
    store
        .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
        .unwrap();
    cx.run_until_parked();
    let talk =
        |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched.push_to_talk);
    let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
    cx.update(|cx| api.test(true, cx));
    assert_eq!(talk(cx), KeyCode::push_to_talk(5));
    cx.update(|cx| api.test(false, cx));
    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    cx.run_until_parked();
    assert_eq!(talk(cx), None, "voice activity");
    store
        .set(
            registry::INPUT_MODE,
            SettingValue::Text(registry::PUSH_TO_TALK.into()),
        )
        .unwrap();
    cx.run_until_parked();
    assert_eq!(talk(cx), KeyCode::push_to_talk(5));
}

/// The level bar in the settings shows what the key does. The shortcuts
/// stay with our window there.
#[gpui::test]
fn push_to_talk_is_watched_where_the_level_shows(cx: &mut TestAppContext) {
    let (_, store, _) = started(cx);
    store
        .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
        .unwrap();
    cx.run_until_parked();
    let watched = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched);
    let api = cx.update(|cx| AppVoiceKeys::of(cx).unwrap());
    cx.update(|cx| api.show_level(true, cx));
    assert_eq!(watched(cx), Watched::default(), "voice activity");
    push_to_talk(&store, true);
    cx.run_until_parked();
    let talk = Watched {
        push_to_talk: KeyCode::push_to_talk(5),
        ..Watched::default()
    };
    assert_eq!(watched(cx), talk);
    let mute = KeyCode::shortcut(0x4D).unwrap();
    assert!(!cx.update(|cx| cx.global::<VoiceKeys>().watches(mute)));
    // Another place shows it before the first one is gone.
    cx.update(|cx| {
        api.show_level(true, cx);
        api.show_level(false, cx);
    });
    assert_eq!(watched(cx), talk);
    cx.update(|cx| api.show_level(false, cx));
    assert_eq!(watched(cx), Watched::default());
}

/// Edge case: the desktop bound the other keys only.
#[test]
fn a_push_to_talk_key_is_saved_once_the_desktop_holds_it() {
    let store = SettingsStore::new();
    let saved = || store.get(registry::PUSH_TO_TALK_KEY);
    let before = saved();
    let asked = Watched {
        push_to_talk: KeyCode::push_to_talk(0x7C),
        ..Watched::default()
    };
    let mut now = KeysStatus {
        backend: Backend::Portal,
        ..KeysStatus::default()
    };
    keep_talk_key(&store, asked, &now);
    assert_eq!(saved(), before);
    now.triggers.push_to_talk = Some("F13".into());
    keep_talk_key(&store, asked, &now);
    assert_eq!(saved(), Some(SettingValue::Int(0x7C)));
}

#[gpui::test]
fn the_push_to_talk_key_opens_and_closes_the_microphone(cx: &mut TestAppContext) {
    let (models, store, _, gates) = started_gated(cx);
    let took = || std::mem::take(&mut *gates.lock().unwrap());
    let shown = |cx: &mut TestAppContext| models.read_with(cx, |m, cx| m.voice.read(cx).talk());
    store
        .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
        .unwrap();
    store
        .set(registry::PUSH_TO_TALK_RELEASE_MS, SettingValue::Int(200))
        .unwrap();
    cx.update(|cx| show_status(polling(), cx));
    cx.run_until_parked();
    key(true, cx);
    key(false, cx);
    assert!(took().is_empty(), "voice activity: the key does nothing");
    assert_eq!(shown(cx), Talk::Off);

    push_to_talk(&store, true);
    cx.run_until_parked();
    let up = TalkGate::Released { delay_ms: 200 };
    assert_eq!((took(), shown(cx)), (vec![up], Talk::Closed));
    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    cx.run_until_parked();
    assert!(took().is_empty(), "a call starts with the gate it has");
    key(true, cx);
    assert_eq!((took(), shown(cx)), (vec![TalkGate::Held], Talk::Open));
    key(false, cx);
    assert_eq!((took(), shown(cx)), (vec![up], Talk::Open), "its tail");
    cx.executor().advance_clock(Duration::from_millis(210));
    cx.run_until_parked();
    assert_eq!(shown(cx), Talk::Closed);
    // A press within the tail keeps it open.
    key(true, cx);
    key(false, cx);
    key(true, cx);
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(shown(cx), Talk::Open);
    took();
    push_to_talk(&store, false);
    cx.run_until_parked();
    assert_eq!((took(), shown(cx)), (vec![TalkGate::Off], Talk::Off));
}

/// Edge case: the UI is busy during a whole press, and hears of it only
/// after the release; and a second one ends while the first still waits.
#[gpui::test]
fn a_press_the_ui_missed_is_shown_as_long_as_the_microphone_is_open(cx: &mut TestAppContext) {
    let (models, store, ..) = started_gated(cx);
    let shown = |cx: &mut TestAppContext| models.read_with(cx, |m, cx| m.voice.read(cx).talk());
    let tap = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let talk = Arc::clone(&cx.global::<VoiceKeys>().talk);
            talk.key(true);
            talk.key(false);
            see(Held::default(), cx);
        });
    };
    let later = |ms, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
    };
    for (key, to) in [
        (registry::PUSH_TO_TALK_KEY, 0x05),
        (registry::PUSH_TO_TALK_RELEASE_MS, 200),
    ] {
        store.set(key, SettingValue::Int(to)).unwrap();
    }
    push_to_talk(&store, true);
    cx.update(|cx| show_status(polling(), cx));
    cx.run_until_parked();
    assert_eq!(shown(cx), Talk::Closed);
    tap(cx);
    assert_eq!(shown(cx), Talk::Open);
    later(150, cx);
    tap(cx);
    later(150, cx);
    assert_eq!(shown(cx), Talk::Open, "the delay of the second release");
    later(60, cx);
    assert_eq!(shown(cx), Talk::Closed);
}

/// Edge case: the operating system's side goes away while the
/// microphone waits for the key, and comes back.
#[gpui::test]
fn a_key_nobody_can_see_does_not_keep_the_microphone_shut(cx: &mut TestAppContext) {
    let (models, store, _, gates) = started_gated(cx);
    let took = || std::mem::take(&mut *gates.lock().unwrap());
    let failing = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().failing);
    cx.update(|cx| show_status(polling(), cx));
    push_to_talk(&store, true);
    cx.run_until_parked();
    assert!(took().is_empty(), "no key is picked");
    assert!(!failing(cx), "no call");
    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    cx.run_until_parked();
    assert!(failing(cx), "the user is told");
    store
        .set(registry::PUSH_TO_TALK_KEY, SettingValue::Int(0x05))
        .unwrap();
    cx.run_until_parked();
    let up = TalkGate::Released { delay_ms: 20 };
    assert_eq!(took(), [up]);
    assert!(!failing(cx));
    cx.update(|cx| show_status(KeysStatus::default(), cx));
    assert_eq!(took(), [TalkGate::Off]);
    assert!(failing(cx));
    cx.update(|cx| show_status(polling(), cx));
    assert_eq!(took(), [up]);
}

#[gpui::test]
fn the_disconnect_key_leaves_the_call(cx: &mut TestAppContext) {
    let store = Arc::new(SettingsStore::new());
    let left = Rc::new(RefCell::new(Vec::new()));
    let (st, out) = (Arc::clone(&store), Rc::clone(&left));
    let models = cx.update(|cx| {
        let models = fixtures::models(cx);
        let leave = Box::new(move |s| out.borrow_mut().push(s));
        let (task, calls) = start_with(st, &models, Box::new(|_| {}), leave, Box::new(|_| {}), cx);
        task.detach();
        calls.detach();
        models
    });
    assert!(!press("ctrl-shift-l", false, cx), "no key at first");
    store
        .set(registry::DISCONNECT_KEY, SettingValue::Int(0x4C))
        .unwrap();
    assert!(press("ctrl-shift-l", false, cx));
    assert!(left.borrow().is_empty(), "no call");
    cx.update(|cx| key_up(None, cx));
    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    press("ctrl-shift-l", false, cx);
    assert_eq!(*left.borrow(), [SessionId::new(1).unwrap()]);
}

/// The call is in a window of its own: that is where the user looks.
#[gpui::test]
fn the_calls_own_window_says_that_push_to_talk_stopped(cx: &mut TestAppContext) {
    let (models, store, _) = started(cx);
    let call = cx.update(|cx| owncord_ui::toast::Toasts::of_call(gpui::px(0.), cx));
    push_to_talk(&store, true);
    models.update(cx, |m, cx| m.set_call_status(joining(), Instant::now(), cx));
    cx.run_until_parked();
    let text = Text::new(Key::TalkNotWorking).resolve();
    let said: Vec<_> = call.read_with(cx, |t, _| {
        t.shown().iter().map(|t| t.message.to_string()).collect()
    });
    assert_eq!(said, [text.to_string()]);
    assert_eq!(cx.update(|cx| owncord_ui::toast::shown(cx).len()), 0);
}

/// Edge case: the key goes up where our window cannot see it.
#[gpui::test]
fn a_missed_key_up_does_not_block_the_next_press(cx: &mut TestAppContext) {
    let (_, _, sent) = started(cx);
    press("ctrl-m", false, cx);
    cx.update(|cx| modifiers_changed(Modifiers::control(), cx));
    press("ctrl-m", false, cx);
    assert_eq!(sent.borrow().len(), 1, "still down");
    cx.update(|cx| modifiers_changed(Modifiers::none(), cx));
    press("ctrl-m", false, cx);
    assert_eq!(sent.borrow().len(), 2);
}

#[gpui::test]
fn keys_are_watched_during_a_call_only(cx: &mut TestAppContext) {
    let (models, store, _) = started(cx);
    let watched = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<VoiceKeys>().watched);
    let status = |status: CallStatus, cx: &mut TestAppContext| {
        models.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
        cx.run_until_parked();
    };
    assert_eq!(watched(cx), Watched::default());
    status(
        CallStatus::Joining {
            session: SessionId::new(1).unwrap(),
            channel: ChannelId::new(2).unwrap(),
            moved: false,
            resumes: Default::default(),
        },
        cx,
    );
    assert_eq!(watched(cx).mute, KeyCode::shortcut(0x4D));
    store
        .set(registry::MUTE_KEY, SettingValue::Int(0x71))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(watched(cx).mute, KeyCode::shortcut(0x71));
    status(CallStatus::Idle, cx);
    assert_eq!(watched(cx), Watched::default());
}
