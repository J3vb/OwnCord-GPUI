//! Reporting a message, a file in it or a person.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;

use common::standing::FakeStanding;
use common::{DialogWindow, One, TestWindow as _, session};
use feat_moderation::ReportDialog;
use gpui::TestAppContext;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{MessageId, UserId};

type Screen = DialogWindow<FakeStanding>;

fn screen(cx: &mut TestAppContext) -> Screen {
    Screen::new(cx)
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
        let (session, message) = (session(1), MessageId::new(40).unwrap());
        self.vcx.update(|w, cx| {
            ReportDialog::message(&host, actions, session, message, files, w, cx);
        });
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
    let (host, actions) = (s.overlay.clone(), Rc::new(One::<FakeStanding>(None)));
    s.vcx.update(|w, cx| {
        ReportDialog::person(&host, actions, session(1), (user, "alex"), w, cx);
    });
    s.click("report-reason-0");
    s.click("report-confirm");
    assert!(s.shows("report") && s.shows("report-error"));
}
