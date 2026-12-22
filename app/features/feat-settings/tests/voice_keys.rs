//! The voice keys on the Keybinds page (UI-61).

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use common::{FakeKeys, click, open, open_now, open_tab};
use std::rc::Rc;

use gpui::{Modifiers, TestAppContext, VisualTestContext, px, size};
use owncord_client::platform::global_keys::{
    Backend, BindError, Held, KeyCode, KeysStatus, Triggers,
};
use owncord_client::settings::registry;
use owncord_client::{SettingValue, SettingsStore};
use owncord_viewmodel::SettingsTab;

fn code(store: &SettingsStore, key: &str) -> i64 {
    store.get(key).unwrap().as_int().unwrap()
}

/// The page, tall enough that no part of it is scrolled away.
fn page(
    cx: &mut TestAppContext,
) -> (
    Rc<FakeKeys>,
    std::sync::Arc<SettingsStore>,
    VisualTestContext,
) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1600.), px(1300.)));
    let keys = Rc::clone(fake.keys.get().unwrap());
    assert!(!keys.testing.get(), "not on this page yet");
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    (keys, std::sync::Arc::clone(&fake.store), vcx)
}

fn status(keys: &FakeKeys, status: KeysStatus, vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| {
        keys.now.update(cx, |n, cx| {
            n.status = status;
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

fn portal(triggers: Triggers) -> KeysStatus {
    KeysStatus {
        backend: Backend::Portal,
        triggers,
        can_configure: true,
        ..KeysStatus::default()
    }
}

#[gpui::test]
fn the_light_shows_a_held_key_while_the_page_is_open(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let keys = Rc::clone(fake.keys.get().unwrap());
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    assert!(keys.testing.get());
    assert!(vcx.debug_bounds("voice-key-talk-up").is_some());
    vcx.update(|_, cx| {
        keys.now.update(cx, |n, cx| {
            n.held = Held {
                push_to_talk: true,
                ..Held::default()
            };
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-key-talk-held").is_some());
    assert!(vcx.debug_bounds("voice-key-mute-up").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);
    assert!(
        !keys.testing.get(),
        "closed: nothing is watched for the page"
    );
}

#[gpui::test]
fn change_takes_the_next_key_and_reset_brings_the_first_one_back(cx: &mut TestAppContext) {
    let (keys, store, mut vcx) = page(cx);
    click(&mut vcx, "voice-key-mute-change");
    assert!(keys.picking.get());
    // A key that cannot be one is not taken, and does nothing else.
    vcx.simulate_keystrokes("enter");
    assert!(keys.picking.get());
    vcx.simulate_keystrokes("ctrl-shift-p");
    vcx.run_until_parked();
    assert!(!keys.picking.get());
    assert_eq!(code(&store, registry::MUTE_KEY), i64::from(b'P'));
    click(&mut vcx, "voice-key-mute-clear");
    assert_eq!(code(&store, registry::MUTE_KEY), i64::from(b'M'));

    keys.press.set(KeyCode::push_to_talk(0x05));
    click(&mut vcx, "voice-key-talk-change");
    assert_eq!(code(&store, registry::PUSH_TO_TALK_KEY), 5);
    assert!(!keys.picking.get());
    assert!(
        vcx.debug_bounds("voice-keys-talk-off").is_some(),
        "voice activity is on"
    );
    click(&mut vcx, "voice-key-talk-clear");
    assert_eq!(code(&store, registry::PUSH_TO_TALK_KEY), 0);

    click(&mut vcx, "voice-key-disconnect-change");
    vcx.simulate_keystrokes("l");
    vcx.run_until_parked();
    assert_eq!(code(&store, registry::DISCONNECT_KEY), i64::from(b'L'));
}

/// Edge case: the key is in use, here or by a text field.
#[gpui::test]
fn a_key_that_is_in_use_is_refused(cx: &mut TestAppContext) {
    let (keys, store, mut vcx) = page(cx);
    for used in ["d", "z", "left"] {
        click(&mut vcx, "voice-key-mute-change");
        vcx.simulate_keystrokes(used);
        vcx.run_until_parked();
        assert!(!keys.picking.get(), "{used}");
        assert!(vcx.debug_bounds("voice-keys-problem").is_some(), "{used}");
        assert_eq!(code(&store, registry::MUTE_KEY), i64::from(b'M'), "{used}");
    }
    // Push-to-talk works with any modifiers, so it cannot share a key.
    store
        .set(registry::DEAFEN_KEY, SettingValue::Int(0x78))
        .unwrap();
    keys.press.set(KeyCode::push_to_talk(0x78));
    click(&mut vcx, "voice-key-talk-change");
    assert_eq!(code(&store, registry::PUSH_TO_TALK_KEY), 0);
    assert!(vcx.debug_bounds("voice-keys-problem").is_some());
}

/// Edge case: nobody presses a key, or the page goes away meanwhile.
#[gpui::test]
fn picking_ends_by_itself_by_escape_and_with_the_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let keys = Rc::clone(fake.keys.get().unwrap());
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    click(&mut vcx, "voice-key-talk-change");
    assert!(keys.picking.get());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!keys.picking.get());
    assert!(
        open_now(&mut vcx, &models).is_some(),
        "ended the picking only"
    );

    click(&mut vcx, "voice-key-talk-change");
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(11));
    vcx.run_until_parked();
    assert!(!keys.picking.get());

    click(&mut vcx, "voice-key-mute-change");
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(!keys.picking.get() && !keys.testing.get());
    vcx.simulate_keystrokes("p");
    assert_eq!(code(&fake.store, registry::MUTE_KEY), i64::from(b'M'));
}

#[gpui::test]
fn a_portal_binds_through_the_desktop(cx: &mut TestAppContext) {
    let (keys, _, mut vcx) = page(cx);
    status(&keys, portal(Triggers::default()), &mut vcx);
    *keys.answer.borrow_mut() = Some(Err(BindError::Cancelled));
    click(&mut vcx, "voice-keys-set-up");
    assert_eq!(keys.binds.borrow().len(), 1);
    assert!(vcx.debug_bounds("voice-keys-problem").is_some());

    // Push-to-talk: a function key; the app saves it once the desktop
    // bound it.
    click(&mut vcx, "voice-key-talk-change");
    vcx.simulate_keystrokes("space");
    assert_eq!(keys.binds.borrow().len(), 1, "not a function key");
    let bound = portal(Triggers {
        push_to_talk: Some("F13".into()),
        mute: Some("Ctrl+Shift+M".into()),
        deafen: Some("Ctrl+Shift+D".into()),
    });
    *keys.answer.borrow_mut() = Some(Ok(bound.clone()));
    vcx.simulate_keystrokes("f13");
    status(&keys, bound, &mut vcx);
    let asked = keys.binds.borrow().last().copied().unwrap();
    assert_eq!(asked.push_to_talk, KeyCode::push_to_talk(0x7C));
    assert!(!keys.picking.get());

    // The desktop holds them now: they are changed there.
    assert!(vcx.debug_bounds("voice-keys-set-up").is_none());
    assert!(vcx.debug_bounds("voice-key-mute-change").is_none());
    click(&mut vcx, "voice-keys-system");
    assert_eq!(keys.configured.get(), 1);
}

#[gpui::test]
fn without_global_keys_push_to_talk_cannot_be_set(cx: &mut TestAppContext) {
    let (keys, _, mut vcx) = page(cx);
    status(&keys, KeysStatus::default(), &mut vcx);
    assert!(vcx.debug_bounds("voice-key-talk").is_some());
    assert!(vcx.debug_bounds("voice-key-talk-change").is_none());
    assert!(vcx.debug_bounds("voice-key-mute-change").is_some());
}

/// The links work from the keyboard, and the key that pressed one is not
/// the key it picks.
#[gpui::test]
fn change_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (keys, _, mut vcx) = page(cx);
    let change = vcx.debug_bounds("voice-key-mute-change").unwrap();
    vcx.simulate_click(change.center(), Modifiers::none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!keys.picking.get());
    let enter = gpui::Keystroke::parse("enter").unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke: enter });
    vcx.run_until_parked();
    assert!(keys.picking.get());
}

/// Closing to the tray drops the page without leaving it first.
#[gpui::test]
fn closing_the_window_lets_the_keys_go(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    drop(view);
    let keys = Rc::clone(fake.keys.get().unwrap());
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    click(&mut vcx, "voice-key-mute-change");
    assert!(keys.picking.get() && keys.testing.get());
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    assert!(!keys.picking.get() && !keys.testing.get());
}
