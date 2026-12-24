//! The Moderation Center on the screen (UI-116, UI-118).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use common::{Fake, FakeModeration, ME, appeal, report, user};
use feat_moderation::{ActRights, CenterPage, ModerationCenter, Tab};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use owncord_client::moderation::ModerationError;
use owncord_client::types::{
    DeltaGroup, DeltaKind, MemberRow, ModerationChanges, Rev, RoleId, RoleRow, SessionId,
};
use owncord_ui::OverlayHost;
use owncord_viewmodel::{Right, TimeZone, ViewModels, fixtures};

const ALL: ActRights = ActRights {
    remove: true,
    kick: true,
    ban: true,
};

struct Host {
    page: Entity<CenterPage>,
    overlay: Entity<OverlayHost>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.page.clone())
            .child(self.overlay.clone())
    }
}

struct Screen {
    api: Arc<FakeModeration>,
    actions: Rc<Fake>,
    models: Entity<ViewModels>,
    page: Entity<CenterPage>,
    center: Entity<ModerationCenter>,
    vcx: VisualTestContext,
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn screen(cx: &mut TestAppContext) -> Screen {
    owncord_ui::testing::init(cx);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| s.set_user(session(), user(ME)));
            m.navigator.update(cx, |n, _| n.toggle_moderation());
        });
        m
    });
    let api = Arc::new(FakeModeration::default());
    api.put(report("a", "{}"));
    api.put(report(
        "b",
        r#"{"state":"assigned","assignee_id":2,"channel_id":1,
            "evidence":[{"seq":-1,"message_id":4,"author_id":4,"content":"hey","captured_at":"2026-12-05 10:00:00"},
                        {"seq":0,"message_id":5,"author_id":9,"content":"rude","captured_at":"2026-12-05 10:00:00"}]}"#,
    ));
    api.put_appeal(appeal(
        "x",
        r#"{"state":"assigned","assignee_id":2,"report_id":"b"}"#,
    ));
    let actions = Rc::new(Fake(Arc::clone(&api), Cell::new(ALL)));
    let (m, a) = (models.clone(), Rc::clone(&actions));
    let (host, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1100.), px(1600.)), move |w, cx| {
            let overlay = cx.new(OverlayHost::new);
            let page = cx.new(|cx| CenterPage::new(m, a, overlay.clone(), w, cx));
            cx.new(|_| Host { page, overlay })
        });
    vcx.run_until_parked();
    let page = host.read_with(&vcx, |h, _| h.page.clone());
    let center = page.read_with(&vcx, |p, _| p.center().cloned().unwrap());
    api.calls();
    Screen {
        api,
        actions,
        models,
        page,
        center,
        vcx,
    }
}

impl Screen {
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

    fn open(&mut self, name: &'static str) {
        self.click(name);
        self.api.calls();
    }

    fn rights(&mut self, rights: ActRights) {
        self.actions.1.set(rights);
        self.center.update(&mut self.vcx, |_, cx| cx.notify());
    }

    /// The user holds these roles now: 1 may invite, 2 may moderate.
    fn holds(&mut self, held: &[i64]) {
        let role = |n, right: Right| {
            let mut r = RoleRow::new(RoleId::new(n).unwrap(), "role", n);
            r.permissions = right.bits();
            Arc::new(r)
        };
        let (invite, moderate) = (Right::MANAGE_INVITES, Right::MODERATE_MEMBERS);
        let mut me = MemberRow::new(user(ME), "fox");
        me.role_ids = held.iter().map(|n| RoleId::new(*n).unwrap()).collect();
        let kinds = vec![
            DeltaKind::RolesChanged {
                roles: Arc::from([role(1, invite), role(2, moderate)]),
            },
            DeltaKind::MemberChanged { row: Arc::new(me) },
        ];
        self.models.update(&mut self.vcx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(70), kinds), cx);
        });
        self.vcx.run_until_parked();
    }

    /// The queues moved on the server.
    fn moved(&mut self, reports: u64, appeals: u64) {
        let kind = DeltaKind::ModerationChanged {
            changes: ModerationChanges {
                reports,
                appeals,
                ..ModerationChanges::default()
            },
        };
        self.models.update(&mut self.vcx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), vec![kind]), cx);
        });
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_report_shows_what_its_holder_may_do(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    assert!(s.shows("mod-row-a") && s.shows("mod-row-b"));
    assert!(!s.shows("mod-title"));

    s.open("mod-row-a");
    assert!(s.shows("mod-take"), "nobody has it yet");
    assert!(!s.shows("mod-act-ban") && !s.shows("mod-note") && !s.shows("mod-close-report"));
    s.click("mod-take");
    assert_eq!(s.api.calls()[0], "take a");

    s.open("mod-row-b");
    assert!(!s.shows("mod-take"));
    for id in ["warn", "timeout", "remove", "kick", "ban"] {
        let name: &'static str = format!("mod-act-{id}").leak();
        assert!(s.shows(name), "{name}");
    }
    assert!(s.shows("mod-note-add") && s.shows("mod-close-report"));

    s.rights(ActRights::default());
    assert!(s.shows("mod-act-warn") && !s.shows("mod-act-ban"));

    // Neither has a role, so the member is no longer below the user.
    s.rights(ALL);
    let models = s.models.clone();
    (s.vcx).update(|_, cx| fixtures::crowd(&models, session(), 12, 0, cx));
    assert!(s.shows("mod-act-remove") && !s.shows("mod-act-warn") && !s.shows("mod-act-ban"));
}

#[gpui::test]
fn a_note_and_the_outcome_are_checked_before_they_are_sent(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"));
    s.click("mod-note");
    s.vcx.simulate_input("seen before");
    assert!(!s.shows("mod-note-error"), "typing takes it away");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b seen before");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"), "the field was emptied");

    s.api.calls();
    s.click("mod-close-report");
    assert!(s.shows("mod-close-error"));
    s.click("mod-outcome-1");
    s.click("mod-close-report");
    assert_eq!(s.api.calls()[0], "close b NoAction");
}

/// What was typed for one report never goes to another, and is there when it
/// is opened again; a refused change keeps it.
#[gpui::test]
fn a_draft_belongs_to_its_report(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-note");
    s.vcx.simulate_input("draft");
    s.api.fail_write(Some(ModerationError::Unconfirmed));
    s.click("mod-note-add");
    assert!(s.shows("mod-said"));
    s.api.fail_write(None);
    s.api.calls();
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b draft");

    s.click("mod-note");
    s.vcx.simulate_input("other");
    let mine = r#"{"state":"assigned","assignee_id":2}"#;
    s.api.put(report("a", mine));
    s.open("mod-row-a");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"));
    assert!(s.api.calls().is_empty());
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b other");
    s.click("mod-note-add");
    assert!(s.shows("mod-note-error"), "it was sent");
}

#[gpui::test]
fn the_act_window_asks_and_sends(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-act-warn");
    s.click("mod-act-confirm");
    assert!(s.shows("mod-act-error"), "a warning needs a reason");
    s.vcx.simulate_input("be kind");
    s.api.fail_write(Some(ModerationError::RateLimited));
    s.click("mod-act-confirm");
    assert!(s.shows("mod-act-error"), "a refusal keeps the window");
    s.api.fail_write(None);
    s.api.calls();
    s.api.hold();
    s.click("mod-act-confirm");
    assert!(s.shows("mod-act"), "it waits for the answer");
    s.api.release();
    assert!(!s.shows("mod-act"));
    assert_eq!(s.api.calls()[0], "act b Warning be kind");

    // Closed before the answer: a refusal is told all the same.
    s.click("mod-act-timeout");
    s.api.fail_write(Some(ModerationError::Unconfirmed));
    s.api.hold();
    s.click("mod-act-confirm");
    s.vcx.simulate_keystrokes("escape");
    assert!(!s.shows("mod-act"));
    s.api.release();
    s.vcx.run_until_parked();
    let told = s.vcx.update(|_, cx| owncord_ui::toast::shown(cx).len());
    assert_eq!(told, 1);
    s.api.fail_write(None);
    s.api.calls();

    s.click("mod-act-timeout");
    s.click("mod-length-6");
    s.vcx.simulate_input("90");
    s.click("mod-act-confirm");
    assert_eq!(s.api.calls()[0], "act b Timeout 5400 ");

    s.click("mod-act-ban");
    s.click("mod-act-cancel");
    assert!(!s.shows("mod-act"));
    assert!(s.api.calls().is_empty());
}

/// The report can change hands, or the right can go, while the window is
/// open.
#[gpui::test]
fn the_act_window_sends_nothing_that_is_no_longer_offered(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-act-ban");
    s.rights(ActRights::default());
    s.click("mod-act-confirm");
    assert!(s.api.calls().is_empty());
    assert!(s.shows("mod-act-error"), "and the window says so");
    s.click("mod-act-cancel");

    s.rights(ALL);
    s.click("mod-act-ban");
    s.api
        .put(report("b", r#"{"state":"assigned","assignee_id":3}"#));
    s.moved(1, 0);
    s.api.calls();
    s.click("mod-act-confirm");
    assert!(!s.api.calls().iter().any(|c| c.starts_with("act")));
    assert!(s.shows("mod-act-error"));
}

#[gpui::test]
fn evidence_of_an_age_restricted_channel_waits_for_a_yes(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.api.put(report(
        "b",
        r#"{"state":"assigned","assignee_id":2,"evidence_withheld":"NSFW_ACKNOWLEDGEMENT_REQUIRED"}"#,
    ));
    s.open("mod-row-b");
    s.click("mod-evidence-agree");
    assert_eq!(s.api.calls()[0], "agree 7");
}

/// A saved message that cannot be read is never passed off as none.
#[gpui::test]
fn unreadable_evidence_is_told(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    assert!(s.shows("mod-evidence-0") && !s.shows("mod-evidence-unread"));
    s.api.put(report("a", r#"{"evidence":[{"seq":"?"}]}"#));
    s.open("mod-row-a");
    assert!(s.shows("mod-evidence-unread"));
}

#[gpui::test]
fn an_appeal_is_decided_and_leads_to_its_report(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.click("mod-tab-appeals");
    assert_eq!(s.api.calls(), ["appeals Active"], "read when first shown");
    s.open("mod-row-x");
    s.click("mod-decide");
    assert!(s.shows("mod-decide-error"));
    s.click("mod-decision-1");
    s.click("mod-decision-note");
    s.vcx.simulate_input("fair point");
    // Their rank or the right to ban, not the right to moderate.
    s.api.fail_write(Some(ModerationError::Forbidden));
    s.click("mod-decide");
    assert!(s.shows("mod-said") && s.shows("mod-decision-note"));
    s.api.fail_write(None);
    s.api.calls();
    s.click("mod-decide");
    assert_eq!(s.api.calls()[0], "decide x Overturn fair point");

    s.click("mod-appeal-report");
    s.center
        .read_with(&s.vcx, |c, _| assert_eq!(c.tab(), Tab::Reports));
    assert!(s.api.calls().contains(&"report b".to_owned()));
}

#[gpui::test]
fn only_the_queue_that_moved_is_read_again(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.moved(0, 1);
    assert!(s.api.calls().is_empty(), "appeals were never shown");
    s.moved(1, 1);
    assert_eq!(s.api.calls(), ["reports Active"]);
    s.open("mod-tab-appeals");
    s.moved(1, 2);
    assert_eq!(s.api.calls(), ["appeals Active"]);
}

#[gpui::test]
fn without_the_right_nothing_stays_on_the_screen(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-tab-appeals");
    s.open("mod-row-x");
    s.api.fail_reads(Some(ModerationError::Forbidden));
    s.moved(0, 1);
    assert!(s.shows("mod-denied"));
    s.click("mod-tab-reports");
    assert!(s.shows("mod-denied") && !s.shows("mod-row-b"));
}

/// The role that lets the user moderate is taken away under an open report.
/// Edge case: a member row whose roles are still to come says nothing yet.
#[gpui::test]
fn the_center_closes_when_the_right_is_taken_away(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.holds(&[1, 2]);
    s.open("mod-row-b");
    assert!(s.shows("mod-title"));
    s.holds(&[9]);
    assert!(s.shows("mod-title"), "a role that is still to come");
    s.holds(&[1]);
    assert!(!s.shows("mod-title") && !s.shows("mod-close"));
    assert!(s.page.read_with(&s.vcx, |p, _| p.center().is_none()));
}

#[gpui::test]
fn closing_the_center_drops_what_it_read(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    let old = s.center.downgrade();
    s.click("mod-close");
    let navigator = s.models.read_with(&s.vcx, |m, _| m.navigator.clone());
    assert!(!navigator.read_with(&s.vcx, |n, _| n.moderation_open()));
    assert!(s.page.read_with(&s.vcx, |p, _| p.center().is_none()));
    assert!(!s.shows("mod-close"));

    s.api.calls();
    navigator.update(&mut s.vcx, |n, cx| {
        n.toggle_moderation();
        cx.notify();
    });
    assert!(s.shows("mod-row-b"));
    assert!(!s.api.calls().is_empty(), "read again");
    let center = s
        .page
        .read_with(&s.vcx, |p, _| p.center().cloned().unwrap());
    assert_ne!(old.entity_id(), center.entity_id());
}

/// Two hundred reports: the rows in view are built, and the wheel and Tab
/// reach the last one.
#[gpui::test]
fn a_long_list_builds_the_rows_in_view(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    let row = |n: usize| -> &'static str { format!("mod-row-n{n:03}").leak() };
    for n in 0..200 {
        s.api.put(report(&format!("n{n:03}"), "{}"));
    }
    s.moved(5, 0);
    let built = (0..200).filter(|n| s.shows(row(*n))).count();
    assert!((10..60).contains(&built), "{built}");

    // The word that the list is an old one stands above the rows.
    s.api.fail_reads(Some(ModerationError::Unconfirmed));
    s.moved(6, 0);
    let retry = s.vcx.debug_bounds("mod-list-retry").unwrap();
    assert!(retry.bottom() < s.vcx.debug_bounds("mod-row-a").unwrap().top());
    s.api.fail_reads(None);
    s.click("mod-list-retry");
    assert!(!s.shows("mod-list-retry"));

    let position = s.vcx.debug_bounds("mod-row-a").unwrap().center();
    for _ in 0..120 {
        s.vcx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-150.))),
            ..Default::default()
        });
        s.vcx.run_until_parked();
    }
    assert!(s.shows(row(199)) && !s.shows(row(0)));
    s.click(row(199));
    assert!(s.shows("mod-title"));
    common::press(&mut s.vcx, "escape");
    for _ in 0..40 {
        common::press(&mut s.vcx, "up");
    }
    assert!(s.shows(row(160)) && !s.shows(row(199)));
}

/// Escape closes the open report, and the center after that.
#[gpui::test]
fn escape_closes_the_report_and_then_the_center(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    assert!(s.shows("mod-title"));
    common::press(&mut s.vcx, "escape");
    assert!(!s.shows("mod-title") && s.shows("mod-row-b"));
    // The keyboard is on the row it was: Enter opens it again.
    common::press(&mut s.vcx, "enter");
    assert!(s.shows("mod-title"));
    assert_eq!(s.api.calls(), ["report b"]);
    common::press(&mut s.vcx, "escape");
    common::press(&mut s.vcx, "up");
    common::press(&mut s.vcx, "enter");
    assert_eq!(s.api.calls(), ["report a"], "the arrows go over the rows");
    common::press(&mut s.vcx, "escape");
    common::press(&mut s.vcx, "escape");
    assert!(s.page.read_with(&s.vcx, |p, _| p.center().is_none()));
}

/// Edge case: Escape closes the item with a half-written note, and the X the
/// center: the note waits for its item.
#[gpui::test]
fn a_half_written_note_outlives_escape(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-note");
    s.vcx.simulate_input("half");
    common::press(&mut s.vcx, "escape");
    assert!(!s.shows("mod-title") && s.shows("mod-row-b"));
    s.open("mod-row-b");
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b half", "it is still there");
}

/// Edge case: another moderator takes the item while a text for it is half
/// written: the text stays, to read and copy.
#[gpui::test]
fn a_half_written_text_outlives_the_right_to_send_it(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open("mod-row-b");
    s.click("mod-note");
    s.vcx.simulate_input("seen before");
    s.api
        .put(report("b", r#"{"state":"assigned","assignee_id":3}"#));
    s.moved(1, 0);
    assert!(s.shows("mod-note") && !s.shows("mod-note-add"));
    s.click("mod-note");
    s.vcx.simulate_input("!");
    s.api
        .put(report("b", r#"{"state":"assigned","assignee_id":2}"#));
    s.moved(2, 0);
    s.api.calls();
    s.click("mod-note-add");
    assert_eq!(s.api.calls()[0], "note b seen before", "as it was");

    s.open("mod-tab-appeals");
    s.open("mod-row-x");
    s.click("mod-decision-note");
    s.vcx.simulate_input("fair point");
    s.api
        .put_appeal(appeal("x", r#"{"state":"assigned","assignee_id":3}"#));
    s.moved(2, 1);
    assert!(s.shows("mod-decision-note") && !s.shows("mod-decide"));
}

/// The answer to a button far down in a report shows where the moderator
/// looks: over the report, which scrolls under it.
#[gpui::test]
fn an_answer_shows_over_a_scrolled_report(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.vcx.simulate_resize(size(px(1100.), px(420.)));
    s.open("mod-row-b");
    let pane = s.vcx.debug_bounds("mod-pane").unwrap();
    s.vcx.simulate_event(gpui::ScrollEvent {
        position: pane.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
        ..Default::default()
    });
    s.api.fail_write(Some(ModerationError::RateLimited));
    s.click("mod-outcome-0");
    s.click("mod-close-report");
    let said = s.vcx.debug_bounds("mod-said").unwrap();
    let pane = s.vcx.debug_bounds("mod-pane").unwrap();
    assert!(said.top() > px(0.) && said.bottom() <= pane.top());
}

#[path = "center/unsent.rs"]
mod unsent;
