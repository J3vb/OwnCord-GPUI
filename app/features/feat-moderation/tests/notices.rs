//! The bar with the warnings the user got (UI-119).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::members::FakeMembers;
use common::standing::FakeStanding;
use feat_moderation::{MemberActions, NoticeActions, Notices, StandingActions};
use gpui::{App, AppContext as _, Entity, Task, TestAppContext, VisualTestContext, px, size};
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::ModerationError;
use owncord_client::standing::StandingApi;
use owncord_client::types::{DeltaGroup, DeltaKind, JoinAlarm, ModerationChanges, Rev, SessionId};
use owncord_viewmodel::{SettingsTab, TimeZone, ViewModels, fixtures};

struct Servers {
    standing: HashMap<SessionId, Arc<FakeStanding>>,
    members: Arc<FakeMembers>,
    may_lock: Cell<bool>,
    reviewed: RefCell<Vec<SessionId>>,
}

impl StandingActions for Servers {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        Some(Arc::clone(self.standing.get(&session)?) as Arc<dyn StandingApi>)
    }

    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        cx.background_executor().spawn(work)
    }
}

impl MemberActions for Servers {
    fn members(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.members) as Arc<dyn MemberApi>)
    }
}

impl NoticeActions for Servers {
    fn may_lock_down(&self, session: SessionId, _: &App) -> bool {
        fixtures::here(session);
        self.may_lock.get()
    }

    fn review_members(&self, session: SessionId, _: &mut App) {
        self.reviewed.borrow_mut().push(session);
    }
}

struct Screen {
    actions: Rc<Servers>,
    one: Arc<FakeStanding>,
    two: Arc<FakeStanding>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

fn session(id: u64) -> SessionId {
    SessionId::new(id).unwrap()
}

fn warning(id: i64, more: &str) -> String {
    format!(
        r#"{{"id":{id},"kind":"warning","reason":"Name-calling","created_at":"2026-12-05 10:00:00"{more}}}"#
    )
}

/// A timeout that ends at `ends`, a time as the server writes it.
fn timeout(id: i64, ends: &str, more: &str) -> String {
    format!(
        r#"{{"id":{id},"kind":"timeout","reason":"","created_at":"2026-12-05 10:00:00","expires_at":"{ends}"{more}}}"#
    )
}

/// Two servers signed in, neither connected yet.
fn screen(cx: &mut TestAppContext) -> Screen {
    owncord_ui::testing::init(cx);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(1), 2, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| {
                s.signed_in("two", "Two", session(2));
            });
        });
        m
    });
    let (one, two) = (
        Arc::new(FakeStanding::default()),
        Arc::new(FakeStanding::default()),
    );
    let actions = Rc::new(Servers {
        standing: HashMap::from([
            (session(1), Arc::clone(&one)),
            (session(2), Arc::clone(&two)),
        ]),
        members: Arc::default(),
        may_lock: Cell::new(false),
        reviewed: RefCell::default(),
    });
    let shown = Rc::clone(&actions);
    let m = models.clone();
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(600.)), move |_, cx| {
            Notices::start(m, shown, cx)
        });
    Screen {
        actions,
        one,
        two,
        models,
        vcx,
    }
}

impl Screen {
    /// The server on `of` says the standing changed for the `own`th time.
    fn changed(&mut self, of: u64, own: u64) {
        self.tell(
            of,
            DeltaKind::ModerationChanged {
                changes: ModerationChanges {
                    own,
                    ..ModerationChanges::default()
                },
            },
        );
    }

    fn tell(&mut self, of: u64, kind: DeltaKind) {
        self.models.update(&mut self.vcx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(of), Rev(2), vec![kind]), cx);
        });
        self.vcx.run_until_parked();
    }

    fn calls(&self) -> Vec<String> {
        self.one.calls()
    }

    /// The toasts on screen, the newest last.
    fn toasts(&mut self) -> Vec<String> {
        self.vcx.update(|_, cx| {
            let shown = owncord_ui::toast::shown(cx);
            shown.iter().map(|t| t.message.to_string()).collect()
        })
    }

    fn wait(&mut self, seconds: u64) {
        self.vcx
            .executor()
            .advance_clock(Duration::from_secs(seconds));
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
fn a_warning_stays_until_the_server_knows_it_was_read(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.one.history_is(
        [
            warning(5, ""),
            warning(4, r#","acknowledged_at":"2026-12-05 11:00:00""#),
            r#"{"id":3,"kind":"timeout","reason":"","created_at":"2026-12-05 09:00:00"}"#.into(),
            warning(2, ""),
        ]
        .join(","),
    );
    assert!(s.calls().is_empty(), "read before the first connection");
    s.changed(1, 1);
    assert_eq!(s.calls(), ["read"]);
    assert!(s.shows("notice-1-2") && s.shows("notice-1-5"));
    assert!(!s.shows("notice-1-3") && !s.shows("notice-1-4"));
    let top = |s: &mut Screen, name| s.vcx.debug_bounds(name).unwrap().origin.y;
    assert!(
        top(&mut s, "notice-1-2") < top(&mut s, "notice-1-5"),
        "oldest first"
    );

    s.one.refuse(Some(ModerationError::Failed));
    s.click("notice-ack-1-2");
    assert_eq!(s.calls(), ["acknowledge 2"]);
    assert!(s.shows("notice-1-2") && s.shows("notice-refused-1-2"));

    // Acknowledged on another device meanwhile.
    s.one.refuse(Some(ModerationError::Gone));
    s.one.history_is(warning(5, ""));
    s.click("notice-ack-1-2");
    assert!(!s.shows("notice-1-2") && s.shows("notice-1-5"));
    // Read again, so that the settings page is right too.
    assert_eq!(s.calls(), ["acknowledge 2", "read"]);
}

/// Edge case: the list did not come, or the connection was away.
#[gpui::test]
fn a_failed_read_is_tried_again_and_a_reconnect_reads(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.one.fail_reads(Some(ModerationError::Failed));
    s.one.history_is(warning(2, ""));
    s.changed(1, 1);
    assert_eq!(s.calls(), ["read"]);
    s.wait(31);
    assert_eq!(s.calls(), ["read"]);
    s.wait(31);
    assert!(s.calls().is_empty(), "it waits longer each time");
    s.one.fail_reads(None);
    s.wait(30);
    assert!(s.shows("notice-1-2"));
    s.calls();
    s.wait(600);
    assert!(s.calls().is_empty(), "read well, so no more tries");

    s.one.fail_reads(Some(ModerationError::Failed));
    s.changed(1, 2);
    assert!(s.shows("notice-1-2"), "a failed read takes no warning away");
    s.one.fail_reads(None);
    s.one.history_is("");
    s.changed(1, 3);
    assert!(!s.shows("notice-1-2"));
}

/// Edge case: the warning is from a server that is not on screen.
#[gpui::test]
fn a_warning_of_another_server_opens_its_own_settings(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.two.history_is(warning(7, ""));
    s.changed(2, 1);
    s.click("notice-view-2-7");
    let navigator = s.models.read_with(&s.vcx, |m, _| m.navigator.clone());
    navigator.read_with(&s.vcx, |n, _| {
        assert_eq!(n.session(), Some(session(2)));
        assert_eq!(n.settings(), Some(SettingsTab::PrivacySafety));
    });
    s.tell(2, DeltaKind::SessionEnded);
    assert!(!s.shows("notice-2-7"), "it went with its session");
}

#[gpui::test]
fn an_alarm_offers_a_lockdown_to_who_may_and_stays_until_dismissed(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    fixtures::shows(session(2));
    let alarm = |lockdown, alarms| DeltaKind::ModerationChanged {
        changes: ModerationChanges {
            own: 1,
            alarms,
            alarm: Some(JoinAlarm {
                count: 12,
                minutes: 5,
                lockdown,
            }),
            ..ModerationChanges::default()
        },
    };
    s.tell(2, alarm(false, 1));
    assert!(s.shows("alarm-2") && !s.shows("alarm-lock-2"));
    s.click("alarm-review-2");
    assert_eq!(*s.actions.reviewed.borrow(), [session(2)]);

    s.actions.may_lock.set(true);
    s.tell(2, alarm(false, 2));
    s.actions.members.refuse(Some(ModerationError::Failed));
    s.click("alarm-lock-2");
    assert!(s.shows("alarm-failed-2") && s.shows("alarm-lock-2"));
    s.actions.members.refuse(Some(ModerationError::Unconfirmed));
    s.click("alarm-lock-2");
    assert!(
        s.shows("alarm-unconfirmed-2"),
        "a lost answer is no failure"
    );
    s.actions.members.refuse(None);
    s.click("alarm-lock-2");
    assert!(!s.shows("alarm-unconfirmed-2") && !s.shows("alarm-lock-2"));
    assert_eq!(s.actions.members.calls(), ["lock down"; 3]);

    s.click("alarm-dismiss-2");
    assert!(!s.shows("alarm-2"));
    s.tell(2, alarm(true, 3));
    assert!(s.shows("alarm-2"), "the same numbers alarm again");
    assert!(!s.shows("alarm-lock-2"), "the server locked by itself");
}

/// A timeout is told once when it starts, with its end and the server.
#[gpui::test]
fn a_timeout_is_told_when_it_starts(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.two.history_is("");
    s.changed(2, 1);
    s.two.history_is(timeout(3, "2099-01-02 15:30:00", ""));
    s.changed(2, 2);
    let told = s.toasts();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("You're timed out on Two until "));
    assert!(told[0].contains("15:30"), "{told:?}");
    s.changed(2, 3);
    assert_eq!(s.toasts().len(), 1, "once");

    // With one server signed in its name says nothing.
    s.changed(1, 1);
    s.tell(2, DeltaKind::SessionEnded);
    s.one.history_is(timeout(4, "2099-01-02 15:30:00", ""));
    s.changed(1, 2);
    let last = s.toasts().pop().unwrap();
    assert!(last.starts_with("You're timed out until "), "{last}");
}

/// Edge case: the timeout ran before the app read anything, or it is over by
/// the time the app hears of it.
#[gpui::test]
fn a_timeout_that_is_no_news_is_not_told(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    let before = timeout(3, "2099-01-02 15:30:00", "");
    s.one.history_is(before.clone());
    s.changed(1, 1);
    let lifted = r#","lifted_at":"2026-12-05 11:00:00""#;
    let rows = [
        before,
        timeout(4, "2020-01-02 15:30:00", ""),
        timeout(5, "2099-01-02 15:30:00", lifted),
    ];
    s.one.history_is(rows.join(","));
    s.changed(1, 2);
    assert_eq!(s.toasts(), Vec::<String>::new());
}
