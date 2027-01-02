//! Account > Security > Add a phone (UI-171): the steps, how each can end,
//! and what the server is told.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::time::Duration;

use common::bounds;
use common::fake_phones::FakePhones;
use common::phone_page::PhonePage;
use gpui::TestAppContext;
use owncord_client::device_codes::add_phone::AddPhoneError;
use owncord_ui::streamer;
use owncord_viewmodel::SettingsTab;

struct Page(PhonePage);

impl std::ops::Deref for Page {
    type Target = PhonePage;

    fn deref(&self) -> &PhonePage {
        &self.0
    }
}

impl std::ops::DerefMut for Page {
    fn deref_mut(&mut self) -> &mut PhonePage {
        &mut self.0
    }
}

impl Page {
    fn open(cx: &mut TestAppContext, phones: FakePhones) -> Self {
        Self(PhonePage::open(cx, phones))
    }

    /// The code shows, scanned by nobody yet.
    fn show_code(&mut self) {
        self.enter("hunter22");
        assert!(self.drawn("qr-card"));
    }

    /// A phone scanned the code and shows a number.
    fn show_number(&mut self) {
        self.show_code();
        self.phones.scanned();
        assert!(self.drawn("add-phone-number"));
    }
}

fn row(cx: &mut TestAppContext) -> Page {
    let mut p = Page::open(cx, FakePhones::default());
    p.click("account-phone");
    p
}

#[gpui::test]
fn a_phone_is_added_with_the_keyboard_alone(cx: &mut TestAppContext) {
    let mut p = row(cx);
    p.vcx.simulate_keystrokes("enter");
    assert!(p.drawn("add-phone-problem"), "no password");
    p.phones.refuse(AddPhoneError::WrongPassword);
    p.enter("hunter2");
    assert!(p.drawn("add-phone-problem") && p.drawn("add-phone-password"));
    p.show_number();
    assert!(!p.drawn("qr-card"));

    p.enter("7");
    assert!(p.drawn("add-phone-problem"), "one digit");
    // No answer: the request is still open and the number is asked again.
    p.phones.refuse(AddPhoneError::Failed);
    p.enter("4");
    assert!(p.drawn("add-phone-problem") && p.drawn("add-phone-number"));
    p.vcx.simulate_keystrokes("enter");
    assert!(p.drawn("add-phone-finishing"));

    p.signs_in("add-phone");
    assert_eq!(
        p.phones.calls(),
        [
            "open hunter2",
            "open hunter22",
            "approve r1 74",
            "approve r1 74"
        ]
    );
}

/// Edge: the form closes while a request is open, in each step. The server
/// hears that nobody needs it, but an approved phone keeps its sign-in.
#[gpui::test]
fn closing_the_form_ends_an_open_request(cx: &mut TestAppContext) {
    let mut p = row(cx);
    p.show_code();
    p.click("account-phone");
    assert_eq!(p.phones.calls(), ["open hunter22", "cancel r1"]);

    // The number is up and another row opens in its place.
    p.click("account-phone");
    p.show_number();
    p.click("account-password");
    assert_eq!(p.phones.calls().last().unwrap(), "cancel r2");

    // The code comes after the form went.
    p.click("account-phone");
    p.phones.hold(true);
    p.enter("hunter22");
    p.leaves_before_the_answer();
    assert_eq!(p.phones.calls().last().unwrap(), "cancel r3");

    p.show(SettingsTab::Account);
    p.click("account-phone");
    p.show_number();
    p.enter("74");
    assert!(p.drawn("add-phone-finishing"));
    p.click("account-phone");
    assert_eq!(p.phones.calls().last().unwrap(), "approve r4 74");
}

/// Every end but success asks for the password again and says why.
#[gpui::test]
fn a_request_that_ends_starts_over(cx: &mut TestAppContext) {
    let mut p = row(cx);
    p.show_code();
    p.phones.say(Err(AddPhoneError::Over));
    assert!(p.drawn("add-phone-password") && p.drawn("add-phone-problem"));

    p.show_number();
    p.phones.refuse(AddPhoneError::Refused);
    p.enter("11");
    assert!(p.drawn("add-phone-password") && p.drawn("add-phone-problem"));
    let calls = p.phones.calls().len();
    p.show_number();
    p.click("add-phone-refuse");
    assert!(p.drawn("add-phone-password"));
    assert_eq!(p.phones.calls()[calls..], ["open hunter22", "cancel r3"]);

    // The server gave up on the request before it answered the number.
    p.show_number();
    p.phones.hold(true);
    p.enter("74");
    p.phones.say(Err(AddPhoneError::Refused));
    assert!(p.drawn("add-phone-password"));
    p.phones.hold(false);
    assert!(p.drawn("add-phone-password"));

    // Approved, but the end of it was missed: the phone may be in the list.
    p.show_number();
    p.enter("74");
    let listings = p.fake.account.listings();
    p.phones.say(Err(AddPhoneError::Over));
    assert!(p.drawn("add-phone-password") && p.drawn("add-phone-problem"));
    assert_eq!(p.fake.account.listings(), listings + 1);
    p.show_code();
}

#[gpui::test]
fn the_code_is_covered_when_others_may_see_it(cx: &mut TestAppContext) {
    let mut p = row(cx);
    p.show_code();
    p.vcx.update(|_, cx| streamer::set(true, cx));
    assert!(p.drawn("qr-covered") && !p.drawn("qr-card"));
    p.vcx.update(|_, cx| streamer::set(false, cx));
    assert!(p.drawn("qr-card"));
    p.vcx.deactivate_window();
    assert!(p.drawn("qr-covered") && !p.drawn("qr-card"));
    p.vcx.executor().advance_clock(Duration::from_secs(2));
    assert!(p.drawn("add-phone"));
}

#[gpui::test]
fn the_row_shows_only_where_it_can_work(cx: &mut TestAppContext) {
    let mut old = Page::open(cx, FakePhones::too_old());
    bounds(&mut old.vcx, "account-devices");
    assert!(!old.drawn("account-phone"));
}

/// A server on this PC itself: the form says so and asks no password.
#[gpui::test]
fn a_server_no_phone_can_reach_is_said_so(cx: &mut TestAppContext) {
    let mut p = Page::open(cx, FakePhones::only_here("localhost:8443"));
    p.click("account-phone");
    assert!(p.drawn("add-phone-only-here") && !p.drawn("add-phone-password"));
}
