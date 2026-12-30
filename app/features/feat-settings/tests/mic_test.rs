//! The microphone test and what goes with the strong noise suppression of
//! Voice & video (UI-220).

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::{Fake, click, open, open_tab, reveal, session};
use gpui::{TestAppContext, VisualTestContext};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_viewmodel::{SettingsTab, fixtures};

fn runs(fake: &Fake) -> bool {
    Rc::strong_count(&fake.mic_test) == 2
}

fn soon(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
}

#[gpui::test]
fn the_test_runs_until_its_button_or_another_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, "mic-test");
    assert!(!runs(&fake), "not by itself");
    click(&mut vcx, "mic-test");
    soon(&mut vcx);
    assert!(runs(&fake));
    click(&mut vcx, "mic-test");
    assert!(!runs(&fake));
    click(&mut vcx, "mic-test");
    assert!(runs(&fake));
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(!runs(&fake), "the page is gone");
}

/// Nobody hears themselves in a call, and one that cannot be heard ends.
#[gpui::test]
fn a_call_or_a_missing_device_ends_the_test(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, "mic-test");
    click(&mut vcx, "mic-test");
    fake.mic_test.set(false);
    soon(&mut vcx);
    assert!(!runs(&fake), "no microphone opens");
    fake.mic_test.set(true);
    click(&mut vcx, "mic-test");
    soon(&mut vcx);
    assert!(runs(&fake), "it can be tried again");
    vcx.update(|_, cx| fixtures::call(&models, session(), Duration::ZERO, cx));
    soon(&mut vcx);
    assert!(!runs(&fake), "a call began");
    click(&mut vcx, "mic-test");
    soon(&mut vcx);
    assert!(!runs(&fake), "still in the call");
}

/// It holds back only the strong noise suppression's gate, so without that it
/// takes no input.
#[gpui::test]
fn the_voice_buffer_is_there_for_the_strong_noise_suppression(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let set = |key, on| fake.store.set(key, SettingValue::Bool(on)).unwrap();
    set(registry::NOISE_SUPPRESSION, true);
    set(registry::ENHANCED_SUPPRESSION, false);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let now = || fake.store.int(registry::VOICE_BUFFER_MS);
    assert_eq!(now(), 100);
    reveal(&mut vcx, "voice-buffer");
    click(&mut vcx, "voice-buffer");
    assert_eq!(now(), 100, "it does nothing");
    set(registry::ENHANCED_SUPPRESSION, true);
    open_tab(&mut vcx, &models, SettingsTab::About);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, "voice-buffer");
    click(&mut vcx, "voice-buffer");
    assert!((140..=160).contains(&now()), "the middle, {}", now());
    vcx.simulate_keystrokes("home");
    assert_eq!(now(), 0);
}

/// It moves a bar of the strong noise suppression's gate, so without that it
/// takes no click.
#[gpui::test]
fn soft_speech_is_a_choice_with_the_strong_noise_suppression(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let set = |key, on| fake.store.set(key, SettingValue::Bool(on)).unwrap();
    set(registry::NOISE_SUPPRESSION, true);
    set(registry::ENHANCED_SUPPRESSION, false);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let now = || fake.store.bool(registry::SOFT_SPEECH);
    assert!(now(), "on until it is turned off");
    reveal(&mut vcx, "settings-soft_speech-off");
    click(&mut vcx, "settings-soft_speech-off");
    assert!(now(), "it does nothing");
    set(registry::ENHANCED_SUPPRESSION, true);
    open_tab(&mut vcx, &models, SettingsTab::About);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    reveal(&mut vcx, "settings-soft_speech-off");
    click(&mut vcx, "settings-soft_speech-off");
    assert!(!now());
    click(&mut vcx, "settings-soft_speech-on");
    assert!(now());
}
