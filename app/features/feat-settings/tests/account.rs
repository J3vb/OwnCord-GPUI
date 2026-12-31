//! Account > Security (UI-41): each form, the secrets that are shown once
//! and what a late answer may still do.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::{Fake, bounds, click, double_click, open_now, open_tab, session};
use feat_settings::account::Hold;
use feat_settings::{KeptSecret, SettingsWindow};
use gpui::{Entity, TestAppContext, VisualTestContext, px};
use owncord_client::account::AccountError;
use owncord_ui::toast::{Shown, Toasts};
use owncord_viewmodel::{SettingsTab, ViewModels, fixtures};

struct Page {
    view: Entity<SettingsWindow>,
    fake: Rc<Fake>,
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
}

impl Page {
    /// The Account tab, on an account `set` has prepared.
    fn open(cx: &mut TestAppContext, set: impl Fn(&Fake)) -> Self {
        let (view, fake, mut vcx, models) = common::open(cx);
        set(&fake);
        open_tab(&mut vcx, &models, SettingsTab::Account);
        Self {
            view,
            fake,
            vcx,
            models,
        }
    }

    /// Clicks `name`, scrolled into sight first as a user would.
    fn click(&mut self, name: &'static str) {
        let view = bounds(&mut self.vcx, "settings-page");
        let at = bounds(&mut self.vcx, name);
        if name.starts_with("account-") && (at.bottom() > view.bottom() || at.top() < view.top()) {
            self.vcx.simulate_event(gpui::ScrollEvent {
                position: view.center(),
                delta: gpui::ScrollDelta::Pixels(gpui::point(
                    px(0.),
                    view.center().y - at.center().y,
                )),
                ..Default::default()
            });
            self.vcx.run_until_parked();
        }
        click(&mut self.vcx, name);
    }

    fn type_in(&mut self, name: &'static str, text: &str) {
        self.click(name);
        self.vcx.simulate_input(text);
        self.vcx.run_until_parked();
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn hold(&mut self) -> Hold {
        let view = &self.view;
        self.vcx
            .update(|_, cx| view.read(cx).account().read(cx).hold())
    }

    fn steps(&mut self) -> Option<usize> {
        let view = &self.view;
        self.vcx
            .update(|_, cx| view.read(cx).account().read(cx).steps())
    }

    fn calls(&self) -> Vec<String> {
        self.fake.account.calls()
    }

    fn tab(&mut self) -> Option<SettingsTab> {
        open_now(&mut self.vcx, &self.models)
    }
}

#[gpui::test]
fn two_factor_turns_on_with_the_first_code(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    assert_eq!(p.steps(), Some(2));
    p.click("account-two-factor");
    // Without a password nothing is sent.
    p.click("account-send");
    assert!(p.drawn("account-problem"));
    p.type_in("account-field-password", "hunter22");
    p.vcx.simulate_keystrokes("enter");
    p.vcx.run_until_parked();
    for part in ["account-qr", "account-key", "account-secret"] {
        bounds(&mut p.vcx, part);
    }
    assert!(!p.drawn("account-link"));
    p.click("account-copy-key");
    let copied = p.vcx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("JBSWY3DPEHPK3PXP"));
    assert!(p.drawn("account-copy-key"), "the button keeps its name");

    p.type_in("account-field-code", "12 34");
    p.click("account-send");
    assert!(p.drawn("account-problem"), "four digits");
    // A wrong code keeps the setup open for the next one.
    p.fake.account.fail(AccountError::WrongCode);
    p.type_in("account-field-code", "56");
    p.click("account-send");
    assert!(p.drawn("account-problem") && p.drawn("account-qr"));
    p.type_in("account-field-code", "654321");
    p.click("account-send");
    assert!(p.drawn("account-done") && !p.drawn("account-qr"));
    assert_eq!(p.steps(), Some(1));
    assert_eq!(
        p.calls(),
        [
            "start hunter22",
            "confirm hunter22 123456",
            "confirm hunter22 654321"
        ]
    );
    p.vcx.executor().advance_clock(Duration::from_secs(4));
    p.vcx.run_until_parked();
    assert!(!p.drawn("account-done"), "the line fades");
}

/// The kit's secret is the only copy: the window waits for it, then asks
/// before it is left behind.
#[gpui::test]
fn a_recovery_secret_holds_the_window(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.hold());
    p.click("account-kit");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    assert_eq!(p.hold(), Hold::Waiting);
    p.vcx.simulate_keystrokes("escape");
    p.click("settings-tab-about");
    assert_eq!(p.tab(), Some(SettingsTab::Account));
    let said = p.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1, "why it stays, once: {said:?}");

    p.fake.account.release();
    p.vcx.run_until_parked();
    bounds(&mut p.vcx, "account-secret");
    p.click("account-password");
    assert!(p.drawn("account-secret"), "other rows are off");
    p.click("settings-close");
    p.click("settings-secret-cancel");
    assert!(p.drawn("account-secret"));
    p.click("settings-tab-about");
    p.click("settings-secret-confirm");
    assert_eq!(p.tab(), Some(SettingsTab::About));
    p.click("settings-tab-account");
    assert!(!p.drawn("account-secret"), "gone for good");
    assert_eq!(p.steps(), Some(1), "the kit exists now");
}

#[gpui::test]
fn new_recovery_codes_show_once(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.two_factor(true));
    p.click("account-two-factor");
    p.click("account-new-codes");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    p.click("account-copy");
    let copied = p.vcx.read_from_clipboard().and_then(|c| c.text());
    assert_eq!(copied.as_deref(), Some("CCCC-3333"));
    p.click("account-secret-done");
    assert_eq!(p.hold(), Hold::Free);
    assert!(!p.drawn("account-secret"));

    p.click("account-two-factor");
    p.click("account-two-factor-off");
    p.click("account-back");
    p.click("account-two-factor-off");
    p.fake.account.fail(AccountError::TotpRequired);
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    assert!(p.drawn("account-problem"));
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    assert_eq!(p.steps(), Some(2));
    assert_eq!(
        p.calls(),
        ["codes hunter22", "disable hunter22", "disable hunter22"]
    );
}

#[gpui::test]
fn a_new_password_is_checked_before_it_is_sent(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.token(4, "backup bot"));
    p.click("account-password");
    p.click("account-send");
    assert!(p.drawn("account-problem"), "no old password");
    p.type_in("account-field-password", "hunter22");
    p.type_in("account-field-new", "short");
    p.type_in("account-field-confirm", "short");
    p.click("account-send");
    assert!(p.drawn("account-problem"), "too short");
    p.type_in("account-field-new", "er-than-this");
    p.click("account-send");
    assert!(p.drawn("account-problem"), "no match");
    assert!(p.calls().is_empty());
    p.type_in("account-field-confirm", "er-than-this");
    // Revoking the API tokens is on until it is turned off.
    p.click("account-revoke-tokens");
    p.fake.account.others_stay();
    p.click("account-send");
    assert_eq!(p.calls(), ["password hunter22 shorter-than-this false"]);
    assert!(!p.drawn("account-field-new"));
    assert!(p.drawn("account-others-stay"), "stays until it is read");
    p.vcx.executor().advance_clock(Duration::from_secs(10));
    p.vcx.run_until_parked();
    assert!(p.drawn("account-others-stay"));
}

/// Edge case: a revoked token does not come back, and the next one stands
/// under the pointer by the second press.
#[gpui::test]
fn a_double_click_revokes_one_token(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| {
        f.account.device(1, "owncord-native/0.1.0", true);
        f.account.token(9, "old");
        f.account.token(10, "bot");
    });
    p.click("account-devices");
    double_click(&mut p.vcx, "account-token-9");
    assert_eq!(p.calls(), ["revoke 9"]);
}

#[gpui::test]
fn a_device_goes_at_once_and_comes_back_when_refused(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| {
        f.account.device(1, "owncord-native/0.1.0", true);
        f.account.device(2, "OwnCord-Client/3.0.0", false);
        f.account.token(9, "bot");
    });
    p.click("account-devices");
    assert!(!p.drawn("account-device-1"), "this device has no button");
    p.fake.account.hold();
    p.fake.account.fail(AccountError::Failed);
    p.click("account-device-2");
    assert!(!p.drawn("account-device-2"));
    p.fake.account.release();
    p.vcx.run_until_parked();
    assert!(p.drawn("account-device-2") && p.drawn("account-problem"));

    // Already gone elsewhere: it stays away.
    p.fake.account.fail(AccountError::NotFound);
    p.click("account-device-2");
    assert!(!p.drawn("account-device-2") && !p.drawn("account-problem"));

    p.click("account-token-9");
    assert!(!p.drawn("account-tokens"), "none are left");
    p.click("account-end-all");
    p.click("account-back");
    assert!(!p.drawn("account-end-all-warning"));
    p.click("account-end-all");
    p.click("account-send");
    assert_eq!(p.calls(), ["end 2", "end 2", "revoke 9", "end all"]);
}

/// A refusal that comes after another form was opened is told in a notice:
/// that form had no problem.
#[gpui::test]
fn a_device_that_stayed_is_told_beside_another_form(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| {
        f.account.device(1, "owncord-native/0.1.0", true);
        f.account.device(2, "OwnCord-Client/3.0.0", false);
    });
    p.click("account-devices");
    p.fake.account.hold();
    p.fake.account.fail(AccountError::Failed);
    p.click("account-device-2");
    p.click("account-password");
    p.fake.account.release();
    p.vcx.run_until_parked();
    assert!(p.drawn("account-field-password") && !p.drawn("account-problem"));
    let said = p.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1, "{said:?}");
}

/// The name changed on the server whatever the window shows by then, so
/// the app takes it over even after the page was left.
#[gpui::test]
fn a_username_change_lands_after_the_page_is_left(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.hold());
    p.click("profile-edit-toggle");
    p.click("account-name");
    p.vcx.simulate_keystrokes("ctrl-a");
    p.vcx.simulate_input("-owl");
    p.click("account-send");
    assert!(p.drawn("account-problem"), "starts with a dash");
    p.vcx.simulate_keystrokes("ctrl-a");
    p.type_in("account-field-name", "");
    p.vcx.simulate_keystrokes("ctrl-a");
    p.vcx.simulate_input("night.owl");
    p.click("account-send");
    assert_eq!(p.calls(), ["name night.owl"]);
    p.click("settings-tab-about");
    p.fake.account.release();
    p.vcx.run_until_parked();
    let models = p.models.clone();
    let name = p.vcx.update(|_, cx| {
        let servers = models.read(cx).servers.read(cx);
        servers.active().and_then(|e| e.user_name.clone())
    });
    assert_eq!(name.as_deref(), Some("night.owl"));
}

/// The user bar shows the display name; the Account page is about the
/// username, and a new one leaves the bar's name alone.
#[gpui::test]
fn a_display_name_is_not_taken_for_the_username(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| ());
    let models = p.models.clone();
    p.vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| s.set_user_name(session(), "Barn Owl"));
    });
    p.click("profile-edit-toggle");
    p.click("account-name");
    p.click("account-send");
    assert_eq!(
        p.calls(),
        [] as [&str; 0],
        "the form starts from the username"
    );
    p.click("account-name");
    p.vcx.simulate_keystrokes("ctrl-a");
    p.vcx.simulate_input("night.owl");
    p.click("account-send");
    assert_eq!(p.calls(), ["name night.owl"]);
    let name = p.vcx.update(|_, cx| {
        let servers = models.read(cx).servers.read(cx);
        servers.active().and_then(|e| e.user_name.clone())
    });
    assert_eq!(name.as_deref(), Some("Barn Owl"));
}

#[gpui::test]
fn deleting_asks_for_the_password_and_says_why_it_cannot(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.fail(AccountError::LastAdmin));
    p.click("account-delete");
    // The form opens at the end of the page and comes into view by itself.
    let (page, send) = (
        bounds(&mut p.vcx, "settings-page"),
        bounds(&mut p.vcx, "account-send"),
    );
    assert!(send.bottom() <= page.bottom(), "{send:?} in {page:?}");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    assert!(p.drawn("account-problem"));
    p.click("account-delete");
    assert!(!p.drawn("account-field-password"), "Close");
    assert_eq!(p.calls(), ["delete hunter22"]);
}

/// A window that draws what outlives the settings window.
fn beside<V: gpui::Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut gpui::App) -> Entity<V> + 'static,
) -> VisualTestContext {
    let size = gpui::size(px(800.), px(600.));
    owncord_ui::testing::open_window(cx, size, move |_, cx| build(cx)).2
}

/// Starts the watch over new sign-ins; it speaks in the app's toasts.
fn sign_in_notice(
    models: Entity<ViewModels>,
    actions: Rc<common::Actions>,
    cx: &mut gpui::App,
) -> Entity<Toasts> {
    feat_settings::SignInNotice::start(models, actions, cx);
    Toasts::global(cx).unwrap()
}

/// Whether the notice about a new sign-in shows.
fn told(vcx: &mut VisualTestContext) -> bool {
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    (shown.iter()).any(|t| t.message == "Unreviewed sign-in to your account")
}

fn kept_text(kept: &mut VisualTestContext) -> Option<String> {
    kept.run_until_parked();
    kept.debug_bounds("kept-secret")?;
    click(kept, "kept-secret-copy");
    kept.read_from_clipboard().and_then(|c| c.text())
}

/// The window closes with a new kit on screen, and once more with one on
/// its way: neither is lost, and each waits until the user saved it.
#[gpui::test]
fn a_secret_outlives_its_window(cx: &mut TestAppContext) {
    for in_flight in [false, true] {
        let mut p = Page::open(cx, |_| {});
        let mut kept = beside(cx, KeptSecret::install);
        if in_flight {
            p.fake.account.hold();
        }
        p.click("account-kit");
        p.type_in("account-field-password", "hunter22");
        p.click("account-send");
        let waits = if in_flight {
            Hold::Waiting
        } else {
            Hold::Secret
        };
        assert_eq!(p.hold(), waits);
        assert!(kept.debug_bounds("kept-secret").is_none());
        // Quit from the tray asks first while it is on the page, too.
        assert!(kept.update(|_, cx| KeptSecret::holds_quit(cx)));
        assert!(!kept.update(|_, cx| KeptSecret::holds_quit(cx)));

        let Page {
            view,
            fake,
            mut vcx,
            models,
        } = p;
        drop(view);
        vcx.update(|window, _| window.remove_window());
        kept.run_until_parked();
        fake.account.release();
        kept.run_until_parked();
        // Others may look on: the text and Done come after Show or Copy.
        assert!(kept.debug_bounds("kept-secret").is_some());
        assert!(kept.debug_bounds("kept-secret-done").is_none());
        click(&mut kept, "kept-secret-show");
        assert!(kept.debug_bounds("kept-secret-text").is_some());
        assert_eq!(kept_text(&mut kept).as_deref(), Some("kit-secret"));
        // Quit shows it first, once.
        assert!(kept.update(|_, cx| KeptSecret::holds_quit(cx)));
        assert!(!kept.update(|_, cx| KeptSecret::holds_quit(cx)));
        click(&mut kept, "kept-secret-done");
        assert!(kept.debug_bounds("kept-secret").is_none());
        assert!(!kept.update(|_, cx| KeptSecret::holds_quit(cx)));
        drop(models);
    }
}

fn other() -> owncord_client::types::SessionId {
    owncord_client::types::SessionId::new(9).unwrap()
}

/// Another server comes to the front, or `session()` again.
fn front(
    vcx: &mut VisualTestContext,
    models: &Entity<ViewModels>,
    session: owncord_client::types::SessionId,
) {
    fixtures::shows(session);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("other.example", "other.example", other());
            let state = owncord_client::types::ConnectionState::Connected {
                attempt: owncord_client::types::AttemptId(1),
                restart_at: None,
            };
            s.set_state(other(), &state);
            s.activate(session);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// A switch to another server takes the page away under new codes, on
/// screen or on their way.
#[gpui::test]
fn a_secret_outlives_a_server_switch(cx: &mut TestAppContext) {
    for in_flight in [false, true] {
        let mut p = Page::open(cx, |f| f.account.two_factor(true));
        let mut kept = beside(cx, KeptSecret::install);
        if in_flight {
            p.fake.account.hold();
        }
        p.click("account-two-factor");
        p.click("account-new-codes");
        p.type_in("account-field-password", "hunter22");
        p.click("account-send");
        front(&mut p.vcx, &p.models, other());
        assert_eq!(p.hold(), Hold::Free, "the other server's page");
        p.fake.account.release();
        assert_eq!(kept_text(&mut kept).as_deref(), Some("CCCC-3333"));
    }
}

/// The page's own listing takes the server's mark away too: the notice
/// still comes, the row says so, and closing the list ends it.
#[gpui::test]
fn the_page_tells_about_a_new_sign_in_it_listed_first(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    let (m, a) = (
        p.models.clone(),
        Rc::new(common::Actions(Rc::clone(&p.fake))),
    );
    let mut notice = beside(cx, move |cx| sign_in_notice(m, a, cx));
    let account = &p.fake.account;
    account.device(1, "owncord-native/0.1.0", true);
    account.device(2, "OwnCord-Client/3.0.0", false);
    account.unseen(2);
    open_tab(&mut p.vcx, &p.models, SettingsTab::About);
    open_tab(&mut p.vcx, &p.models, SettingsTab::Account);
    assert!(told(&mut notice));

    click(&mut notice, "toast-action");
    p.vcx.run_until_parked();
    assert!(
        p.drawn("account-device-new-2"),
        "listed again, without the mark"
    );
    assert!(!told(&mut notice));
    p.click("account-devices");
    p.click("account-devices");
    assert!(p.drawn("account-end-all") && !p.drawn("account-device-new-2"));
}

/// Edge case: a form the user types in is not taken away for the devices
/// list, which comes once the form is closed. An untouched one gives way.
#[gpui::test]
fn the_devices_list_waits_for_a_form_in_use(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| f.account.device(1, "owncord-native/0.1.0", true));
    let review = |p: &mut Page| {
        p.vcx.update(|_, cx| {
            let navigator = p.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.request_devices();
                cx.notify();
            });
        });
        p.vcx.run_until_parked();
    };
    p.click("account-password");
    review(&mut p);
    assert!(p.drawn("account-end-all"), "nothing was typed");

    p.click("account-password");
    p.type_in("account-field-password", "h");
    review(&mut p);
    p.vcx.simulate_keystrokes("backspace");
    p.vcx.run_until_parked();
    assert!(p.drawn("account-field-password"), "also when typed anew");
    p.click("account-password");
    assert!(p.drawn("account-end-all"));
}

/// A listing that answers after a switch waits for its own server.
#[gpui::test]
fn a_notice_waits_for_its_own_server(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |f| {
        f.account.device(1, "owncord-native/0.1.0", true);
        f.account.device(2, "OwnCord-Client/3.0.0", false);
    });
    let (m, a) = (
        p.models.clone(),
        Rc::new(common::Actions(Rc::clone(&p.fake))),
    );
    let mut notice = beside(cx, move |cx| sign_in_notice(m, a, cx));
    p.fake.account.unseen(2);
    p.fake.account.hold();
    open_tab(&mut p.vcx, &p.models, SettingsTab::About);
    open_tab(&mut p.vcx, &p.models, SettingsTab::Account);
    front(&mut p.vcx, &p.models, other());
    p.fake.account.release();
    p.vcx.run_until_parked();
    assert!(!told(&mut notice));
    front(&mut p.vcx, &p.models, common::session());
    assert!(told(&mut notice));
}

/// The notice comes from the listing that still carries the mark, once per
/// return to the window, and its button opens the devices list.
#[gpui::test]
fn an_unreviewed_sign_in_is_told_and_leads_to_the_devices(cx: &mut TestAppContext) {
    use feat_settings::sign_in_notice::{MIN_INTERVAL, SHOWN};

    let (_, fake, mut vcx, models) = common::open(cx);
    let actions = Rc::new(common::Actions(Rc::clone(&fake)));
    let (m, a) = (models.clone(), Rc::clone(&actions));
    let (_, _, mut notice) =
        owncord_ui::testing::open_window(cx, gpui::size(px(800.), px(600.)), move |_, cx| {
            sign_in_notice(m, a, cx)
        });
    let focus = |vcx: &mut VisualTestContext, on: bool| {
        vcx.update(|_, cx| {
            let navigator = models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.set_window_focused(on);
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    fake.account.device(1, "owncord-native/0.1.0", true);
    fake.account.device(2, "OwnCord-Client/3.0.0", false);
    fake.account.unseen(2);
    vcx.run_until_parked();
    assert_eq!(fake.account.listings(), 0, "nobody is looking");

    focus(&mut vcx, true);
    assert_eq!(fake.account.listings(), 1);
    assert!(told(&mut notice));
    // Alt-tab does not ask again, and the notice waits to be read.
    focus(&mut vcx, false);
    vcx.executor().advance_clock(SHOWN);
    vcx.run_until_parked();
    assert!(told(&mut notice));
    focus(&mut vcx, true);
    assert_eq!(fake.account.listings(), 1);
    vcx.executor().advance_clock(SHOWN);
    vcx.run_until_parked();
    assert!(!told(&mut notice));

    // The next one comes from another device. On a stream no address shows,
    // also when that starts while the notice is there.
    fake.account.device(3, "OwnCord-Client/3.0.0", false);
    fake.account.unseen(3);
    focus(&mut vcx, false);
    vcx.executor().advance_clock(MIN_INTERVAL);
    focus(&mut vcx, true);
    assert_eq!(fake.account.listings(), 2);
    let addresses = |vcx: &mut VisualTestContext| {
        let shown = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
        let named = |t: &&Shown| t.detail.as_ref().unwrap().contains("203.0.113.7");
        (shown.len(), shown.iter().filter(named).count())
    };
    assert_eq!(addresses(&mut notice), (1, 1));
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert_eq!(addresses(&mut notice), (1, 0));
    vcx.executor().advance_clock(Duration::from_secs(1));
    common::click(&mut notice, "toast-action");
    assert!(!told(&mut notice));
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    bounds(&mut vcx, "account-end-all");
}

#[gpui::test]
fn a_change_with_no_answer_is_not_called_a_failure(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    p.click("account-two-factor");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    p.fake.account.fail(AccountError::Unconfirmed);
    p.fake.account.two_factor(true);
    p.type_in("account-field-code", "123456");
    p.click("account-send");
    assert!(p.drawn("account-problem"));
    assert!(p.drawn("account-secret"), "the codes stay to be saved");
    assert_eq!(p.hold(), Hold::Secret, "leaving asks first");
}

#[gpui::test]
fn the_backup_codes_stay_while_two_factor_is_turned_on(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    p.click("account-two-factor");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    p.fake.account.hold();
    p.type_in("account-field-code", "123456");
    p.click("account-send");
    assert_eq!(p.hold(), Hold::Waiting);
    p.click("settings-close");
    assert!(p.drawn("account-secret"), "still on the page");
    p.fake.account.release();
    p.vcx.run_until_parked();
    assert_eq!(p.hold(), Hold::Free);
}

/// Edge case: the QR code may be scanned already, so a click beside the window
/// asks first. Its own Cancel does not, and other rows wait.
#[gpui::test]
fn a_started_two_factor_setup_is_not_dropped_unasked(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    let start = |p: &mut Page| {
        p.click("account-two-factor");
        p.type_in("account-field-password", "hunter22");
        p.click("account-send");
        assert!(p.drawn("account-qr"));
    };
    start(&mut p);
    p.click("account-password");
    p.vcx.simulate_keystrokes("escape");
    p.vcx.run_until_parked();
    p.click("settings-secret-cancel");
    assert!(p.drawn("account-qr"), "still the same setup");
    p.click("account-two-factor");
    assert!(!p.drawn("account-qr") && !p.drawn("settings-secret-cancel"));
    assert_eq!(p.hold(), Hold::Free);
    start(&mut p);
    p.click("settings-tab-about");
    p.click("settings-secret-confirm");
    assert_eq!(p.tab(), Some(SettingsTab::About));
}

/// The box takes the keyboard while it is up, and Tab stays on its buttons.
#[gpui::test]
fn the_kept_secret_holds_the_keyboard(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, |_| {});
    let mut kept = beside(cx, KeptSecret::install);
    p.click("account-kit");
    p.type_in("account-field-password", "hunter22");
    p.click("account-send");
    let Page { view, mut vcx, .. } = p;
    drop(view);
    vcx.update(|window, _| window.remove_window());
    kept.run_until_parked();
    assert!(kept.debug_bounds("kept-secret").is_some());
    let focused = |kept: &mut VisualTestContext| kept.update(|window, cx| window.focused(cx));
    let held = focused(&mut kept).expect("the box has the focus");
    kept.update(|window, cx| window.focus_next(cx));
    kept.run_until_parked();
    assert!(
        kept.update(|window, cx| held.contains_focused(window, cx)),
        "still in the box"
    );
}
