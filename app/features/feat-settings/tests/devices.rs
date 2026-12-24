//! Voice & video: devices that come and go while the page shows, and what a
//! share mode brings along.

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use std::time::Duration;

use common::{bounds, click, device, open, open_tab, reveal};
use gpui::{TestAppContext, VisualTestContext};
use owncord_client::settings::registry;
use owncord_client::types::DeviceKind;
use owncord_viewmodel::SettingsTab;

const MIC: DeviceKind = DeviceKind::AudioInput;

/// Edge case: a size and rate picked before the mode follow it, one picked
/// after stays.
#[gpui::test]
fn a_share_mode_brings_its_size_and_rate(cx: &mut TestAppContext) {
    let (_view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let saved = || [registry::SHARE_QUALITY, registry::SHARE_FPS].map(|key| fake.store.text(key));
    reveal(&mut vcx, "settings-share_mode-motion");
    bounds(&mut vcx, "settings-share_mode-motion");
    click(&mut vcx, "settings-share_quality-source");
    click(&mut vcx, "settings-share_mode-motion");
    assert_eq!(saved(), ["source", "60"], "as in the share picker");
    click(&mut vcx, "settings-share_mode-detail");
    click(&mut vcx, "settings-share_quality-low");
    click(&mut vcx, "settings-share_mode-motion");
    assert_eq!(saved(), ["high", "60"]);
    click(&mut vcx, "settings-share_quality-medium");
    assert_eq!(fake.store.text(registry::SHARE_MODE), "motion");
    assert_eq!(saved(), ["medium", "60"]);
    click(&mut vcx, "settings-share_mode-detail");
    assert_eq!(saved(), ["high", "30"]);
}

#[gpui::test]
fn a_headset_plugged_in_while_the_page_shows_is_offered(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let soon = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_secs(2));
        vcx.run_until_parked();
    };
    let offered = |vcx: &mut VisualTestContext| {
        let items = vcx.update(|_, cx| view.update(cx, |v, cx| v.device_items(MIC, cx)));
        let labels = items.iter().map(|i| i.label().to_owned());
        labels.collect::<Vec<_>>()
    };
    let label = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).device_label(MIC).to_string())
    };
    assert_eq!(offered(&mut vcx), ["System default", "Desk mic"]);
    let before = fake.devices.borrow().clone();
    let headset = device("usb-7", "Headset mic", MIC);
    fake.devices.borrow_mut().push(headset);
    soon(&mut vcx);
    let all = ["System default", "Desk mic", "Headset mic"];
    assert_eq!(offered(&mut vcx), all);

    // Once picked it keeps its name when it is unplugged, and the next time.
    vcx.update(|_, cx| view.update(cx, |v, cx| v.pick_device(MIC, "usb-7", cx)));
    fake.devices.replace(before);
    soon(&mut vcx);
    assert_eq!(label(&mut vcx), "Headset mic (not connected)");
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(label(&mut vcx), "Headset mic", "not read");

    // One that was saved without its name gets it when it is there.
    fake.store.pick_device(MIC, "mic-1", "").unwrap();
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert_eq!(fake.store.text(registry::INPUT_DEVICE_NAME), "Desk mic");
}

/// A press on the thumb takes the keyboard to the slider, away from the
/// choice that had it.
#[gpui::test]
fn the_arrows_move_the_slider_that_was_pressed(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    click(&mut vcx, "settings-input_mode-voice");
    let get = |key| fake.store.get(key);
    let mode = get(registry::INPUT_MODE);
    // At 100 of 200 %, so the thumb is in the middle.
    click(&mut vcx, "settings-input_volume-slider");
    let before = get(registry::INPUT_VOLUME)
        .and_then(|v| v.as_int())
        .unwrap();
    vcx.simulate_keystrokes("right");
    let after = get(registry::INPUT_VOLUME)
        .and_then(|v| v.as_int())
        .unwrap();
    assert_eq!(after, before + 1);
    assert_eq!(get(registry::INPUT_MODE), mode);
}

/// The system's own choice says which device that is, and follows it.
#[gpui::test]
fn the_system_default_says_which_device_it_is(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let headset = |is_default| owncord_client::types::DeviceInfo {
        is_default,
        ..device("headset", "Headset", DeviceKind::AudioOutput)
    };
    fake.devices.borrow_mut().push(headset(true));
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let label = |vcx: &mut VisualTestContext, kind| {
        vcx.executor().advance_clock(Duration::from_secs(2));
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).device_label(kind))
    };
    assert_eq!(
        label(&mut vcx, DeviceKind::AudioOutput),
        "System default (Headset)"
    );
    assert_eq!(label(&mut vcx, DeviceKind::AudioInput), "System default");
    *fake.devices.borrow_mut().last_mut().unwrap() = headset(false);
    assert_eq!(label(&mut vcx, DeviceKind::AudioOutput), "System default");
}
