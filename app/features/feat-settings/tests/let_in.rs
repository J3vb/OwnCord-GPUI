//! Account > Security on a device with a camera (UI-171): letting a
//! computer in by the code it shows, and every way that can end.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use common::fake_phones::FakePhones;
use common::phone_page::PhonePage;
use gpui::{AppContext as _, SharedString, TestAppContext};
use owncord_client::device_codes::add_phone::{AddPhoneError, ScanError};
use owncord_ui::testing::ScannedCamera;
use owncord_ui::{Key, Text, streamer};
use owncord_viewmodel::SettingsTab;

/// The code a computer shows to be let in.
const SHOWN: &str = "owncord-signin:ok?v=1&h=chat.example&c=0123456789abcdef0123";

struct Page {
    page: PhonePage,
    camera: ScannedCamera,
}

impl std::ops::Deref for Page {
    type Target = PhonePage;

    fn deref(&self) -> &PhonePage {
        &self.page
    }
}

impl std::ops::DerefMut for Page {
    fn deref_mut(&mut self) -> &mut PhonePage {
        &mut self.page
    }
}

impl Page {
    /// The camera is open.
    fn open(cx: &mut TestAppContext) -> Self {
        let page = PhonePage::open(cx, FakePhones::default());
        let (camera, views) = ScannedCamera::new();
        *page.fake.sees.borrow_mut() = Some(views);
        let mut p = Self { page, camera };
        p.vcx.update(|window, _| window.refresh());
        p.click("account-phone");
        assert!(p.scans() && !p.drawn("let-in") && !p.drawn("add-phone"));
        p
    }

    fn sees(&mut self, text: &str) {
        self.camera.sees(text, &mut self.page.vcx);
    }

    fn scans(&mut self) -> bool {
        let page = self.vcx.read_entity(&self.view, |v, _| v.account().clone());
        self.vcx.read_entity(&page, |p, _| p.scanner().is_some())
    }

    /// What the camera's screen says is wrong.
    fn wrong(&mut self) -> Option<SharedString> {
        let page = self.vcx.read_entity(&self.view, |v, _| v.account().clone());
        let scanner = self.vcx.read_entity(&page, |p, _| p.scanner())?;
        self.vcx.read_entity(&scanner, |s, _| s.says().0)
    }

    /// What the form says is wrong.
    fn problem(&mut self) -> Option<SharedString> {
        let page = self.vcx.read_entity(&self.view, |v, _| v.account().clone());
        self.vcx.read_entity(&page, |p, cx| p.let_in_problem(cx))
    }

    /// The camera again, from a form that stopped.
    fn again(&mut self) {
        self.click("let-in-go");
        assert!(self.scans() && !self.drawn("let-in"));
        self.sees(SHOWN);
    }

    fn calls(&self) -> Vec<String> {
        self.phones.calls()
    }
}

fn says(key: Key) -> Option<SharedString> {
    Some(Text::new(key).resolve())
}

#[gpui::test]
fn the_number_of_a_scanned_computer_lets_it_in(cx: &mut TestAppContext) {
    let mut p = Page::open(cx);
    p.sees(SHOWN);
    assert!(!p.scans() && p.drawn("let-in-request") && p.drawn("let-in-number"));
    p.enter("7");
    assert_eq!(p.problem(), says(Key::LetInNumberInvalid));
    // No answer: the request is still open, and the same number can go again.
    p.phones.refuse(AddPhoneError::Failed);
    p.enter("4");
    assert_eq!(p.problem(), says(Key::LetInApproveFailed));
    p.phones.refuse(AddPhoneError::RateLimited);
    p.click("let-in-go");
    assert_eq!(p.problem(), says(Key::AccountSecurityTooMany));
    p.click("let-in-go");
    assert!(p.drawn("let-in-finishing"));

    p.signs_in("let-in");
    let sent = "approve r1 74";
    assert_eq!(p.calls(), ["scan chat.example", sent, sent, sent]);
}

/// Another code keeps the camera open, and the server hears of none.
#[gpui::test]
fn only_a_code_of_a_computer_is_taken(cx: &mut TestAppContext) {
    let mut p = Page::open(cx);
    for (code, why) in [
        (
            "owncord-signin:add?v=1&h=chat.example&c=0123456789abcdef0123",
            Key::LetInWrongCode,
        ),
        (
            "owncord-signin:ok?v=2&h=chat.example&c=0123456789abcdef0123",
            Key::ScanNewer,
        ),
        ("https://example.com", Key::ScanOther),
    ] {
        p.sees(code);
        assert_eq!(p.wrong(), says(why));
    }
    assert!(p.scans() && !p.drawn("let-in") && p.calls().is_empty());
    p.vcx.simulate_keystrokes("escape");
    p.vcx.run_until_parked();
    assert!(!p.scans() && p.drawn("account-phone"));
}

/// Edge: the form closes while a request is open. The server hears that
/// nobody will approve it; an approved computer keeps its sign-in.
#[gpui::test]
fn closing_the_form_ends_an_open_request(cx: &mut TestAppContext) {
    let mut p = Page::open(cx);
    p.sees(SHOWN);
    p.click("let-in-close");
    assert!(!p.drawn("let-in"));
    assert_eq!(p.calls(), ["scan chat.example", "cancel r1"]);

    // The answer to the scan comes after the form went.
    p.click("account-phone");
    p.phones.hold(true);
    p.sees(SHOWN);
    assert!(p.drawn("let-in-checking"));
    p.leaves_before_the_answer();
    assert_eq!(p.calls().last().unwrap(), "cancel r2");

    // The number is on its way: nobody knows yet whether it was right.
    p.show(SettingsTab::Account);
    p.click("account-phone");
    p.sees(SHOWN);
    p.phones.hold(true);
    p.enter("74");
    p.click("let-in-close");
    p.phones.hold(false);
    p.vcx.run_until_parked();
    assert!(p.calls().contains(&"cancel r3".to_owned()));

    p.click("account-phone");
    p.sees(SHOWN);
    p.enter("74");
    assert!(p.drawn("let-in-finishing"));
    p.click("let-in-close");
    assert_eq!(p.calls().last().unwrap(), "approve r4 74");
}

/// Every end but success says why, and the camera opens again from there.
#[gpui::test]
fn a_request_that_ends_offers_the_camera_again(cx: &mut TestAppContext) {
    let mut p = Page::open(cx);
    p.phones.not_taken(ScanError::Over);
    p.sees(SHOWN);
    assert_eq!(p.problem(), says(Key::LetInUsed));
    for (e, why) in [
        (ScanError::Refused, Key::ErrorNotApproved),
        (ScanError::Failed, Key::LetInFailed),
    ] {
        p.phones.not_taken(e);
        p.again();
        assert_eq!(p.problem(), says(why));
    }
    p.phones.not_taken(ScanError::OtherServer {
        theirs: "other.example".into(),
        mine: "chat.example".into(),
    });
    p.again();
    let why = p.problem().unwrap();
    assert!(why.contains("other.example") && why.contains("chat.example"));

    p.again();
    p.phones.say(Err(AddPhoneError::Over));
    p.vcx.run_until_parked();
    assert_eq!(p.problem(), says(Key::ErrorQrNumberExpired));
    p.again();
    p.phones.refuse(AddPhoneError::Refused);
    p.enter("11");
    assert_eq!(p.problem(), says(Key::ErrorNotApproved));

    // The server gave up on the request before it answered the number.
    p.again();
    p.phones.hold(true);
    p.enter("74");
    p.phones.say(Err(AddPhoneError::Refused));
    p.vcx.run_until_parked();
    p.phones.hold(false);
    p.vcx.run_until_parked();
    assert_eq!(p.problem(), says(Key::ErrorNotApproved));

    // The computer could not be followed any more: nobody lets it in.
    p.again();
    p.phones.say(Err(AddPhoneError::Failed));
    p.vcx.run_until_parked();
    assert_eq!(p.problem(), says(Key::LetInApproveFailed));
    assert_eq!(p.calls().last().unwrap(), "cancel r4");

    // Approved, but the end of it was missed: it may be in the list.
    p.again();
    p.enter("74");
    let listings = p.fake.account.listings();
    p.phones.say(Err(AddPhoneError::Over));
    p.vcx.run_until_parked();
    assert!(p.problem().is_some());
    assert_eq!(p.fake.account.listings(), listings + 1);
}

/// While others may see the screen, no address is on it. The code of a
/// computer elsewhere gets the stronger warning, which fits the page too.
#[gpui::test]
fn addresses_are_covered_while_streaming(cx: &mut TestAppContext) {
    let mut p = Page::open(cx);
    p.phones.far();
    p.sees(SHOWN);
    assert!(p.drawn("let-in-warning") && !p.drawn("streamer-cover"));
    p.vcx.update(|_, cx| streamer::set(true, cx));
    assert!(p.drawn("streamer-cover"));
    p.click("let-in-close");
    p.click("account-phone");
    p.phones.not_taken(ScanError::OtherServer {
        theirs: "other.example".into(),
        mine: "chat.example".into(),
    });
    p.sees(SHOWN);
    assert!(!p.problem().unwrap().contains("example"));
}
