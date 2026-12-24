//! Reporting a message, a file in it or a person.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use common::standing::{FakeStanding, One, SLOW};
use feat_moderation::{ReportDialog, StandingActions};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::moderation::ModerationError;
use owncord_client::types::{MessageId, SessionId, UserId};
use owncord_ui::OverlayHost;
use owncord_viewmodel::fixtures;

struct Screen {
    api: Arc<FakeStanding>,
    actions: Rc<dyn StandingActions>,
    overlay: Entity<OverlayHost>,
    vcx: VisualTestContext,
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn screen(cx: &mut TestAppContext) -> Screen {
    owncord_ui::testing::init(cx);
    fixtures::shows(session());
    let api = Arc::new(FakeStanding::default());
    let actions = Rc::new(One(RefCell::new(Some(Arc::clone(&api)))));
    let (overlay, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(800.)), |_, cx| {
            cx.new(OverlayHost::new)
        });
    Screen {
        api,
        actions,
        overlay,
        vcx,
    }
}

impl Screen {
    fn message(&mut self, files: &[(&str, &str)]) {
        let files = files
            .iter()
            .map(|(id, name)| ((*id).into(), (*name).into()));
        let (host, actions, files) = (
            self.overlay.clone(),
            Rc::clone(&self.actions),
            files.collect(),
        );
        let (session, message) = (session(), MessageId::new(40).unwrap());
        self.vcx.update(|w, cx| {
            ReportDialog::message(&host, actions, session, message, files, w, cx);
        });
        self.vcx.run_until_parked();
    }

    fn shows(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        self.vcx.run_until_parked();
        let b = (self.vcx.debug_bounds(name)).unwrap_or_else(|| panic!("{name} was not drawn"));
        self.vcx.simulate_click(b.center(), gpui::Modifiers::none());
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_report_needs_a_reason_and_names_what_was_picked(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.message(&[("f-1", "photo.png")]);
    s.click("report-confirm");
    assert!(s.shows("report-error"));
    assert!(s.api.calls().is_empty(), "sent without a reason");

    s.click("report-subject-1");
    s.click("report-reason-1");
    assert!(!s.shows("report-error"));
    s.click("report-detail");
    s.vcx.simulate_input("look at this");
    s.click("report-confirm");
    assert_eq!(
        s.api.calls(),
        [r#"report File("f-1") Harassment look at this"#]
    );
    assert!(!s.shows("report"), "it closes once it is sent");
}

/// The name of a file reads as on its card, on one line.
#[gpui::test]
fn a_files_name_takes_one_line(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.message(&[
        ("f-1", "photo.png"),
        ("f-2", "SPOILER_ph\n\no\nto\u{202e}.png"),
    ]);
    let mut size = |name| s.vcx.debug_bounds(name).expect("it is drawn").size;
    assert_eq!(size("report-subject-1"), size("report-subject-2"));
}

/// Edge case: the server takes no second report, or the connection drops.
#[gpui::test]
fn a_refused_report_keeps_what_was_filled_in(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.message(&[]);
    assert!(!s.shows("report-subject-0"), "nothing to choose between");
    s.click("report-reason-0");
    s.api.refuse(Some(ModerationError::Changed));
    s.click("report-confirm");
    assert!(s.shows("report") && s.shows("report-error"));
    s.api.refuse(None);
    s.click("report-confirm");
    assert!(!s.shows("report"));
    let one = format!(
        "report {:?} Spam ",
        owncord_client::standing::Reported::Message(MessageId::new(40).unwrap())
    );
    assert_eq!(s.api.calls(), [one.clone(), one]);
}

/// The server signed out while the window was open.
#[gpui::test]
fn without_a_session_the_report_stays(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    let user = UserId::new(9).unwrap();
    let (host, actions) = (s.overlay.clone(), Rc::new(One(RefCell::new(None))));
    s.vcx.update(|w, cx| {
        ReportDialog::person(&host, actions, session(), (user, "alex"), w, cx);
    });
    s.click("report-reason-0");
    s.click("report-confirm");
    assert!(s.shows("report") && s.shows("report-error"));
}

/// The window is closed while the report is on its way: a toast says how it
/// ended.
#[gpui::test]
fn a_report_that_ends_after_its_window_closed_is_told(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.api.slow(cx);
    s.api.refuse(Some(ModerationError::Unconfirmed));
    s.message(&[]);
    s.click("report-reason-0");
    s.click("report-confirm");
    s.vcx.simulate_keystrokes("escape");
    assert!(!s.shows("report"));
    cx.executor().advance_clock(SLOW);
    cx.run_until_parked();
    let toasts = cx.update(|cx| owncord_ui::toast::shown(cx));
    assert_eq!(toasts.len(), 1);
}
