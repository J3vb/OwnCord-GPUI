//! The devices of the Voice & video page follow what is plugged in.

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use std::time::Duration;

use common::{device, open, open_tab};
use gpui::{TestAppContext, VisualTestContext};
use owncord_client::settings::registry;
use owncord_client::types::DeviceKind;
use owncord_viewmodel::SettingsTab;

const MIC: DeviceKind = DeviceKind::AudioInput;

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
