//! The lists of the Moderation Center, the open item and one change at a
//! time.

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

use common::{Fake, FakeModeration, appeal, report, user};
use feat_moderation::center::appeals::{AppealWrite, Appeals};
use feat_moderation::center::queue::{Load, Queue, QueueEvent, Said, Source};
use feat_moderation::center::reports::{ReportWrite, Reports};
use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_client::moderation::{
    Act, Decision, ModerationError, Outcome, QueueState, ReportFilter, VoiceHalf,
};

fn queue<S: Source>(cx: &mut TestAppContext) -> (Arc<FakeModeration>, Entity<Queue<S>>) {
    let api = Arc::new(FakeModeration::default());
    api.put(report("a", "{}"));
    api.put(report("b", r#"{"state":"assigned","assignee_id":2}"#));
    api.put_appeal(appeal("x", r#"{"state":"assigned","assignee_id":2}"#));
    let actions = Rc::new(Fake(Arc::clone(&api), Default::default()));
    let q = cx.update(|cx| cx.new(|cx| Queue::new(api.clone(), actions, cx)));
    cx.run_until_parked();
    (api, q)
}

fn ids(q: &Entity<Queue<Reports>>, cx: &TestAppContext) -> Vec<String> {
    q.read_with(cx, |q, _| {
        let rows = q.rows().ready().unwrap();
        rows.iter().map(|r| r.id.clone()).collect()
    })
}

fn open<S: Source>(q: &Entity<Queue<S>>, id: &str, cx: &mut TestAppContext) {
    q.update(cx, |q, cx| q.open(id, cx));
    cx.run_until_parked();
}

fn state(q: &Entity<Queue<Reports>>, cx: &TestAppContext) -> Option<QueueState> {
    q.read_with(cx, |q, _| q.detail()?.ready().map(|d| d.state))
}

#[gpui::test]
fn a_filter_lists_again_and_drops_the_older_answer(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    assert_eq!(ids(&q, cx), ["a", "b"]);
    api.hold();
    q.update(cx, |q, cx| q.set_filter(ReportFilter::Closed, cx));
    q.update(cx, |q, cx| q.set_filter(ReportFilter::Open, cx));
    cx.run_until_parked();
    api.release();
    cx.run_until_parked();
    assert_eq!(ids(&q, cx), ["a"]);
}

#[gpui::test]
fn moves_while_the_list_is_read_ask_once_more(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    api.calls();
    api.hold();
    for _ in 0..5 {
        q.update(cx, Queue::moved);
        cx.run_until_parked();
    }
    api.release();
    cx.run_until_parked();
    assert_eq!(api.calls(), ["reports Active", "reports Active"]);
}

#[gpui::test]
fn a_change_is_sent_once_and_both_are_read_again(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "a", cx);
    api.calls();
    api.hold();
    q.update(cx, |q, cx| {
        assert!(q.write(ReportWrite::Take, cx).is_some());
        assert!(q.write(ReportWrite::Take, cx).is_none(), "one at a time");
        assert!(q.writing());
    });
    cx.run_until_parked();
    assert_eq!(api.calls(), ["take a"]);
    api.put(report("a", r#"{"state":"assigned","assignee_id":2}"#));
    api.release();
    cx.run_until_parked();
    let mut calls = api.calls();
    calls.sort();
    assert_eq!(calls, ["report a", "reports Active"]);
    assert_eq!(state(&q, cx), Some(QueueState::Assigned));
    q.read_with(cx, |q, _| {
        assert!(!q.writing());
        assert!(matches!(
            q.said(),
            Some(Said::Done(ReportWrite::Take, None))
        ));
    });
}

/// Closing a report takes it out of the list it was opened from.
#[gpui::test]
fn the_users_own_change_keeps_the_report_open(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "b", cx);
    api.put(report("b", r#"{"state":"resolved","assignee_id":2}"#));
    q.update(cx, |q, cx| {
        q.write(ReportWrite::Close(Outcome::Actioned), cx)
    });
    cx.run_until_parked();
    assert_eq!(ids(&q, cx), ["a"]);
    assert_eq!(state(&q, cx), Some(QueueState::Resolved));
    assert!(q.read_with(cx, |q, _| q.outside_list()));
}

#[gpui::test]
fn a_report_somebody_else_moved_stays_open(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "a", cx);
    api.put(report("a", r#"{"state":"dismissed","assignee_id":3}"#));
    q.update(cx, Queue::moved);
    cx.run_until_parked();
    assert_eq!(state(&q, cx), Some(QueueState::Dismissed));
    assert!(q.read_with(cx, |q, _| q.outside_list()));
    // So it does under another filter.
    q.update(cx, |q, cx| q.set_filter(ReportFilter::Assigned, cx));
    cx.run_until_parked();
    assert_eq!(ids(&q, cx), ["b"]);
    assert!(q.read_with(cx, |q, _| q.open_id() == Some("a") && q.outside_list()));
}

#[gpui::test]
fn a_refused_change_says_why_and_the_report_stays(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "a", cx);
    // Somebody else took it and closed it first.
    api.fail_write(Some(ModerationError::Changed));
    api.put(report("a", r#"{"state":"resolved","assignee_id":3}"#));
    q.update(cx, |q, cx| q.write(ReportWrite::Take, cx));
    cx.run_until_parked();
    assert_eq!(state(&q, cx), Some(QueueState::Resolved));
    q.read_with(cx, |q, _| {
        assert!(matches!(
            q.said(),
            Some(Said::Refused(ReportWrite::Take, ModerationError::Changed))
        ));
    });
}

/// The answer to a change of a report that is not open any more.
#[gpui::test]
fn a_late_answer_does_not_touch_the_next_report(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "a", cx);
    api.fail_write(Some(ModerationError::Gone));
    api.hold();
    q.update(cx, |q, cx| q.write(ReportWrite::Take, cx));
    cx.run_until_parked();
    q.update(cx, |q, cx| q.open("b", cx));
    api.release();
    cx.run_until_parked();
    q.read_with(cx, |q, _| {
        assert_eq!(q.open_id(), Some("b"));
        assert!(q.said().is_none());
        assert!(!q.writing());
    });
    assert_eq!(state(&q, cx), Some(QueueState::Assigned));
}

/// Losing the right ends the center; being refused one action does not.
#[gpui::test]
fn a_lost_right_empties_the_center(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "b", cx);
    let denied = Rc::new(RefCell::new(0));
    let heard = Rc::clone(&denied);
    let _heard = cx.update(|cx| {
        cx.subscribe(&q, move |_, event: &QueueEvent<Reports>, _| {
            if matches!(event, QueueEvent::Denied) {
                *heard.borrow_mut() += 1;
            }
        })
    });
    api.fail_write(Some(ModerationError::Forbidden));
    let ban = ReportWrite::Act(Act::Ban, "spam".into());
    q.update(cx, |q, cx| q.write(ban, cx));
    cx.run_until_parked();
    assert!(!q.read_with(cx, |q, _| q.denied()));
    assert_eq!(state(&q, cx), Some(QueueState::Assigned));

    q.update(cx, |q, cx| q.write(ReportWrite::Note("n".into()), cx));
    cx.run_until_parked();
    assert_eq!(*denied.borrow(), 1);
    q.read_with(cx, |q, _| {
        assert!(q.denied() && q.open_id().is_none() && q.said().is_none());
        assert!(q.rows().ready().unwrap().is_empty());
    });
    api.calls();
    q.update(cx, Queue::moved);
    q.update(cx, |q, cx| q.open("a", cx));
    cx.run_until_parked();
    assert!(api.calls().is_empty(), "nothing is asked any more");
}

#[gpui::test]
fn a_report_that_is_gone_closes_and_lists_again(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    api.drop_report("a");
    open(&q, "a", cx);
    q.read_with(cx, |q, _| {
        assert_eq!(q.open_id(), None);
        assert!(matches!(q.said(), Some(Said::Gone)));
    });
    assert_eq!(ids(&q, cx), ["b"]);
}

/// A failed read leaves the list, but never an old report as the current one.
#[gpui::test]
fn a_failed_read_can_be_asked_again(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "a", cx);
    api.fail_reads(Some(ModerationError::Failed));
    q.update(cx, Queue::moved);
    cx.run_until_parked();
    assert_eq!(ids(&q, cx), ["a", "b"]);
    q.read_with(cx, |q, _| {
        assert!(q.stale());
        assert!(matches!(q.detail(), Some(Load::Failed)));
    });
    api.fail_reads(None);
    q.update(cx, |q, cx| {
        q.retry_list(cx);
        q.retry_detail(cx);
    });
    cx.run_until_parked();
    assert!(!q.read_with(cx, |q, _| q.stale()));
    assert_eq!(state(&q, cx), Some(QueueState::Open));
}

#[gpui::test]
fn an_action_carries_its_length_and_says_how_the_voice_half_went(cx: &mut TestAppContext) {
    let (api, q) = queue::<Reports>(cx);
    open(&q, "b", cx);
    api.calls();
    let act = ReportWrite::Act(Act::TimeOut(600), "calm down".into());
    q.update(cx, |q, cx| q.write(act, cx));
    cx.run_until_parked();
    assert_eq!(api.calls()[0], "act b Timeout 600 calm down");
    q.read_with(cx, |q, _| {
        assert!(matches!(
            q.said(),
            Some(Said::Done(_, Some(VoiceHalf::NotMuted)))
        ));
    });
    // Ending a timeout that is over does not close the report.
    api.fail_write(Some(ModerationError::Gone));
    q.update(cx, |q, cx| q.write(ReportWrite::LiftTimeout(user(9)), cx));
    cx.run_until_parked();
    assert!(q.read_with(cx, |q, _| q.open_id().is_some()));
}

#[gpui::test]
fn an_appeal_is_decided_and_ones_own_does_not_open(cx: &mut TestAppContext) {
    let (api, q) = queue::<Appeals>(cx);
    open(&q, "x", cx);
    api.calls();
    let decide = AppealWrite::Decide(Decision::Overturn, "Sorry".into());
    q.update(cx, |q, cx| q.write(decide, cx));
    cx.run_until_parked();
    assert_eq!(api.calls()[0], "decide x Overturn Sorry");
    q.update(cx, Queue::close);
    api.fail_reads(Some(ModerationError::OwnCase));
    open(&q, "x", cx);
    q.read_with(cx, |q, _| {
        assert!(q.open_id().is_none() && !q.denied());
        assert!(matches!(q.said(), Some(Said::OwnCase)));
    });
}
