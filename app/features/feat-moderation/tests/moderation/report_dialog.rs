//! Reporting a message, a file in it or a person.

use std::rc::Rc;
use std::time::Duration;

use feat_moderation::ReportDialog;
use gpui::TestAppContext;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{MessageId, UserId};

use super::common::standing::FakeStanding;
use super::common::{DialogWindow, One, TestWindow as _, session};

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

/// Edge case: the window is closed before the answer comes.
#[gpui::test]
fn a_closed_report_still_tells_how_it_ended(cx: &mut TestAppContext) {
    let time = Duration::from_secs(1);
    let mut s = screen(cx);
    s.api.answers_after(time, cx.executor());
    for refused in [None, Some(ModerationError::Unconfirmed)] {
        s.api.refuse(refused);
        s.message(&[]);
        s.click("report-reason-0");
        s.click("report-confirm");
        s.vcx.simulate_keystrokes("escape");
        assert!(!s.shows("report"));
        let before = s.toasts();
        s.wait(time);
        assert_eq!(s.toasts(), before + 1);
    }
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
