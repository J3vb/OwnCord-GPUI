//! Voice & video: devices that come and go while the window is open, and what
//! a share mode brings along.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::sync::Arc;

use common::{bounds, click, device, open, open_tab, reveal};
use gpui::TestAppContext;
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::DeviceKind;
use owncord_viewmodel::SettingsTab;

/// Edge case: the picked headset is unplugged and comes back while the window
/// stays open. It is called by its name all the time.
#[gpui::test]
fn a_device_that_comes_and_goes_keeps_its_name(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let id = SettingValue::Text(Arc::from("{0.0.1}.{usb}"));
    // Picked in an older version: its name was not kept.
    fake.store.set(registry::INPUT_DEVICE, id).unwrap();
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let label = |vcx: &mut gpui::VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).device_label(DeviceKind::AudioInput, cx))
    };
    assert_eq!(label(&mut vcx), "{0.0.1}.{usb} (not connected)");

    let usb = device("{0.0.1}.{usb}", "USB mic", DeviceKind::AudioInput);
    fake.devices.borrow_mut().push(usb.clone());
    // The user looks at the system's settings and comes back.
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    assert_eq!(label(&mut vcx), "USB mic");

    fake.devices.borrow_mut().pop();
    open_tab(&mut vcx, &models, SettingsTab::About);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    assert_eq!(label(&mut vcx), "USB mic (not connected)");

    // Opening the list reads them again too.
    fake.devices.borrow_mut().push(usb);
    click(&mut vcx, "settings-input-device");
    assert_eq!(label(&mut vcx), "USB mic");
}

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
    let label = |vcx: &mut gpui::VisualTestContext, kind| {
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).device_label(kind, cx))
    };
    assert_eq!(
        label(&mut vcx, DeviceKind::AudioOutput),
        "System default (Headset)"
    );
    assert_eq!(label(&mut vcx, DeviceKind::AudioInput), "System default");
    *fake.devices.borrow_mut().last_mut().unwrap() = headset(false);
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    assert_eq!(label(&mut vcx, DeviceKind::AudioOutput), "System default");
}
