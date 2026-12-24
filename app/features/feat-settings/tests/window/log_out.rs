//! Log out in the settings window: it asks first, and what it asks holds.

use owncord_client::types::SessionId;

use super::*;

#[gpui::test]
fn log_out_asks_first_and_cancel_keeps_the_session(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);

    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");
    click(&mut vcx, "settings-log-out-cancel");
    assert!(vcx.debug_bounds("settings-log-out-confirm").is_none());
    assert!(fake.log_outs.borrow().is_empty());
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));

    click(&mut vcx, "settings-log-out");
    click(&mut vcx, "settings-log-out-confirm");
    assert_eq!(fake.log_outs.borrow().as_slice(), &[session()]);
}

/// Edge case: while the question is open the session is replaced by a new one
/// of the same server, or the user is on another server by then.
#[gpui::test]
fn log_out_is_about_the_server_asked_about(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    let key = vcx.read_entity(&models, |m, cx| {
        let active = m.servers.read(cx).active().unwrap();
        active.key.to_string()
    });
    let ids = [8, 9].map(|id| SessionId::new(id).unwrap());
    for (key, id) in [(key.as_str(), ids[0]), ("other.example", ids[1])] {
        click(&mut vcx, "settings-log-out");
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.signed_in(key, key, id);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        click(&mut vcx, "settings-log-out-confirm");
    }
    assert_eq!(fake.log_outs.borrow().as_slice(), &ids[..1]);
}

/// Leaving for the sign-in screen closes the window and its open dialog;
/// the focus goes back to what had it before the window opened.
#[gpui::test]
fn closing_drops_the_dialog_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    let before = vcx.update(|w, cx| {
        let h = cx.focus_handle();
        w.focus(&h, cx);
        h
    });
    open_tab(&mut vcx, &models, SettingsTab::About);
    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");

    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.show_connect();
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-window").is_none());
    assert!(vcx.update(|w, _| before.is_focused(w)), "focus came back");

    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(
        vcx.debug_bounds("settings-log-out-confirm").is_none(),
        "the old dialog is gone"
    );
}
