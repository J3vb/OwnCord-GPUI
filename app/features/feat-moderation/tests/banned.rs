//! The banned members under the member list.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use common::members::FakeMembers;
use common::user;
use feat_moderation::{BannedList, MemberActions, StandingActions};
use gpui::{App, AppContext as _, Entity, Task, TestAppContext, VisualTestContext, px, size};
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::ModerationError;
use owncord_client::standing::StandingApi;
use owncord_client::types::{
    AttemptId, ConnectionState, DeltaGroup, DeltaKind, MemberRow, Rev, RoleId, RoleRow, SessionId,
};
use owncord_viewmodel::{Right, TimeZone, ViewModels, fixtures};

struct Around(Arc<FakeMembers>);

impl StandingActions for Around {
    fn standing(&self, _: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        None
    }

    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        cx.background_executor().spawn(work)
    }
}

impl MemberActions for Around {
    fn members(&self, _: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        Some(Arc::clone(&self.0) as Arc<dyn MemberApi>)
    }
}

const BANNED: &str = r#"[
    {"id":70,"username":"rowdy","ban_expires":null,"role_ids":[1]},
    {"id":71,"username":"spammer","ban_expires":"2099-01-01 00:00:00","role_ids":[1]},
    {"id":72,"username":"served","ban_expires":"2020-01-01 00:00:00","role_ids":[1]},
    {"id":73,"username":"boss","ban_expires":null,"role_ids":[1,3]}
]"#;

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

struct Screen {
    api: Arc<FakeMembers>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
    rev: u64,
}

fn screen(cx: &mut TestAppContext) -> Screen {
    owncord_ui::testing::init(cx);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m.update(cx, |m, cx| {
            m.servers.update(cx, |s, _| s.set_user(session(), user(2)));
        });
        m
    });
    let api = Arc::new(FakeMembers::default());
    api.banned_are(BANNED);
    let (m, a) = (models.clone(), Rc::new(Around(Arc::clone(&api))));
    let (_, _, vcx) = owncord_ui::testing::open_window(cx, size(px(260.), px(600.)), |_, cx| {
        cx.new(|cx| BannedList::new(m, a, cx))
    });
    Screen {
        api,
        models,
        vcx,
        rev: 10,
    }
}

impl Screen {
    fn tell(&mut self, kinds: Vec<DeltaKind>) {
        self.rev += 1;
        let group = DeltaGroup::new(session(), Rev(self.rev), kinds);
        self.models
            .update(&mut self.vcx, |m, cx| m.apply_group(group, cx));
        self.vcx.run_until_parked();
    }

    /// The user holds role 2 of three, with `right`.
    fn hold(&mut self, right: Right) {
        let role = |n: i64, bits| {
            let mut row = RoleRow::new(RoleId::new(n).unwrap(), "role", n);
            row.permissions = bits;
            Arc::new(row)
        };
        let mut me = MemberRow::new(user(2), "owl");
        me.role_ids = [RoleId::new(2).unwrap()].into();
        self.tell(vec![
            DeltaKind::RolesChanged {
                roles: [role(3, 0), role(2, right.bits()), role(1, 0)].into(),
            },
            DeltaKind::MemberChanged { row: Arc::new(me) },
        ]);
    }

    /// The connection is lost and comes back, with the same members.
    fn reconnect(&mut self) {
        let back = ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        };
        for state in [ConnectionState::Closed, back] {
            self.vcx.update(|_, cx| {
                let servers = self.models.read(cx).servers.clone();
                servers.update(cx, |s, cx| {
                    assert!(s.set_state(session(), &state));
                    cx.notify();
                });
            });
            self.vcx.run_until_parked();
        }
    }

    fn joins(&mut self, id: i64) {
        let row = Arc::new(MemberRow::new(user(id), "somebody"));
        self.tell(vec![DeltaKind::MemberChanged { row }]);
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
fn only_who_may_ban_sees_the_bans_that_hold(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.hold(Right::MODERATE_MEMBERS);
    assert!(s.api.calls().is_empty(), "not even asked");
    assert!(!s.shows("banned-members"));

    s.hold(Right::BAN_MEMBERS);
    assert_eq!(s.api.calls(), ["banned"]);
    assert!(s.shows("banned-70") && s.shows("banned-71") && s.shows("banned-73"));
    assert!(!s.shows("banned-72"), "it ran out");
    assert!(s.shows("unban-70") && !s.shows("unban-73"), "ranked above");

    s.hold(Right::MODERATE_MEMBERS);
    assert!(!s.shows("banned-members"), "the right went");
}

#[gpui::test]
fn a_refused_unban_stays_and_a_change_reads_again(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.hold(Right::BAN_MEMBERS);
    s.api.calls();
    s.api.refuse(Some(ModerationError::Failed));
    s.click("unban-70");
    assert!(s.shows("banned-70"));
    s.api.refuse(None);
    s.click("unban-70");
    assert!(!s.shows("banned-70") && s.shows("banned-71"));
    assert_eq!(s.api.calls(), ["unban 70", "unban 70"]);

    // Somebody else unbanned the other one: they are back in the list.
    s.api.banned_are("[]");
    s.joins(71);
    assert_eq!(s.api.calls(), ["banned"]);
    assert!(!s.shows("banned-members"));
    s.joins(71);
    assert!(s.api.calls().is_empty(), "a change of a member is no ban");
}

/// A list that could not be read is read again once the connection is back;
/// one that was read is not.
#[gpui::test]
fn a_failed_read_is_made_up_after_a_reconnect(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.api.refuse(Some(ModerationError::Failed));
    s.hold(Right::BAN_MEMBERS);
    assert_eq!(s.api.calls(), ["banned"]);
    assert!(!s.shows("banned-members"));

    s.api.refuse(None);
    s.reconnect();
    assert_eq!(s.api.calls(), ["banned"]);
    assert!(s.shows("banned-70"));

    s.reconnect();
    assert!(s.api.calls().is_empty());
}

/// A server that was busy is asked again half a minute later, once.
#[gpui::test]
fn a_failed_read_is_made_up_without_a_reconnect(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.reconnect();
    s.api.refuse(Some(ModerationError::RateLimited));
    s.hold(Right::BAN_MEMBERS);
    assert_eq!(s.api.calls(), ["banned"]);
    s.api.refuse(None);
    let wait = |s: &mut Screen, seconds| {
        s.vcx.executor().advance_clock(Duration::from_secs(seconds));
        s.vcx.run_until_parked();
    };
    wait(&mut s, 29);
    assert!(s.api.calls().is_empty());
    wait(&mut s, 1);
    assert_eq!(s.api.calls(), ["banned"]);
    assert!(s.shows("banned-70"));
    wait(&mut s, 60);
    assert!(s.api.calls().is_empty());
}
