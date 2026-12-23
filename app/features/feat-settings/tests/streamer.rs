//! The Streamer mode page, and what the settings cover while it is on.

#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

mod common;

use common::{click, open, open_tab};
use gpui::{TestAppContext, VisualTestContext, px, size};
use owncord_client::settings::registry;
use owncord_ui::streamer;
use owncord_viewmodel::SettingsTab;

fn turn(on: bool, vcx: &mut VisualTestContext) {
    vcx.update(|_, cx| streamer::set(on, cx));
    vcx.run_until_parked();
}

fn drawn(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

#[gpui::test]
fn the_page_says_what_is_on_and_who_turned_it_on(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::StreamerMode);
    assert!(drawn(&mut vcx, "streamer-off"));
    turn(true, &mut vcx);
    assert!(drawn(&mut vcx, "streamer-auto"));

    click(&mut vcx, "settings-streamer_mode-on");
    assert!(fake.store.bool(registry::STREAMER_MODE));
    assert!(drawn(&mut vcx, "streamer-on"));
    for (row, key) in [
        (
            "settings-streamer_on_share-off",
            registry::STREAMER_ON_SHARE,
        ),
        ("settings-streamer_on_obs-off", registry::STREAMER_ON_OBS),
    ] {
        assert!(fake.store.bool(key));
        click(&mut vcx, row);
        assert!(!fake.store.bool(key), "{key}");
    }
}

/// The keys of two-factor and the addresses of devices are under a bar, and
/// can still be copied.
#[gpui::test]
fn the_account_page_covers_its_secrets(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(2400.)));
    fake.account.device(1, "owncord-native/0.1.0", true);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "account-devices");
    assert!(!drawn(&mut vcx, "streamer-cover"));
    turn(true, &mut vcx);
    assert!(drawn(&mut vcx, "streamer-cover"), "the device's address");
    click(&mut vcx, "account-devices");
    assert!(!drawn(&mut vcx, "streamer-cover"));

    click(&mut vcx, "account-two-factor");
    click(&mut vcx, "account-field-password");
    vcx.simulate_input("hunter22");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(drawn(&mut vcx, "account-qr") && drawn(&mut vcx, "streamer-cover"));
    click(&mut vcx, "account-copy-key");
    let copied = vcx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("JBSWY3DPEHPK3PXP"));
}
