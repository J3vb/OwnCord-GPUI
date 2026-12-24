//! What a moderator finds in a member's menu.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;

use common::members::FakeMembers;
use feat_moderation::{MemberActions, StandingActions, member_items, role_items};
use gpui::{App, AppContext as _, Entity, Task, TestAppContext};
use owncord_client::account::BoxFuture;
use owncord_client::member_actions::MemberApi;
use owncord_client::standing::StandingApi;
use owncord_client::types::{
    DeltaGroup, DeltaKind, MemberRow, MemberTimeout, PresenceRow, Rev, RoleId, RoleRow, SessionId,
    UserId, UserStatus,
};
use owncord_ui::OverlayHost;
use owncord_viewmodel::{Right, TimeZone, ViewModels, fixtures};

struct Around(Arc<FakeMembers>);

impl StandingActions for Around {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        fixtures::here(session);
        None
    }
    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        cx.background_executor().spawn(work)
    }
}

impl MemberActions for Around {
    fn members(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0) as Arc<dyn MemberApi>)
    }
}

const ME: i64 = 1;
/// The roles, by position: a member, a moderator's helper, the viewer's own
/// and the owner's.
const ROLES: [(i64, &str, i64); 4] = [
    (5, "Member", 1),
    (2, "Helper", 5),
    (3, "Moderator", 10),
    (1, "Owner", 100),
];

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

/// The viewer holds Moderator with `rights`; user 2 is a member with the
/// helper's role, user 3 another moderator, user 4 the owner and user 5 a
/// member.
fn models(rights: &[Right], timed_out: bool, cx: &mut App) -> Entity<ViewModels> {
    let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
    fixtures::load(&m, session(), 1, cx);
    let roles: Vec<_> = (ROLES.iter())
        .map(|(id, name, position)| {
            let mut r = RoleRow::new(RoleId::new(*id).unwrap(), name, *position);
            if *id == 2 {
                // Something the viewer's own role never holds here.
                r.permissions = Right::VIEW_AUDIT_LOG.bits();
            }
            if *id == 3 {
                r.permissions = rights.iter().fold(0, |all, r| all | r.bits());
            }
            Arc::new(r)
        })
        .collect();
    let members: Vec<_> = [
        (ME, &[3][..]),
        (2, &[2, 5]),
        (3, &[3]),
        (4, &[1]),
        (5, &[5]),
    ]
    .iter()
    .map(|(id, held)| {
        let mut row = MemberRow::new(UserId::new(*id).unwrap(), &format!("user{id}"));
        row.role_ids = held.iter().map(|r| RoleId::new(*r).unwrap()).collect();
        (
            Arc::new(row),
            Arc::new(PresenceRow::new(UserStatus::Online)),
        )
    })
    .collect();
    let timeout = MemberTimeout::new(UserId::new(2).unwrap(), i64::MAX);
    let kinds = vec![
        DeltaKind::RolesChanged {
            roles: roles.into(),
        },
        DeltaKind::MembersSnapshot {
            members: members.into(),
        },
        DeltaKind::TimeoutsChanged {
            timeouts: Arc::from(if timed_out { vec![timeout] } else { Vec::new() }),
        },
    ];
    m.update(cx, |m, cx| {
        m.servers
            .update(cx, |s, _| s.set_user(session(), UserId::new(ME).unwrap()));
        m.apply_group(DeltaGroup::new(session(), Rev(90), kinds), cx);
    });
    m
}

fn labels(rights: &[Right], timed_out: bool, user: i64, cx: &mut TestAppContext) -> Vec<String> {
    owncord_ui::testing::init(cx);
    let actions: Rc<dyn MemberActions> = Rc::new(Around(Arc::default()));
    cx.update(|cx| {
        let overlay = cx.new(OverlayHost::new);
        let m = models(rights, timed_out, cx);
        let who = (session(), UserId::new(user).unwrap());
        let items = member_items(m.read(cx), &actions, &overlay, who, cx);
        items.iter().map(|i| i.label().to_owned()).collect()
    })
}

const ALL: [Right; 4] = [
    Right::MANAGE_NICKNAMES,
    Right::MODERATE_MEMBERS,
    Right::KICK_MEMBERS,
    Right::BAN_MEMBERS,
];

#[gpui::test]
fn each_right_adds_its_own_entries(cx: &mut TestAppContext) {
    let nothing: [&str; 0] = [];
    assert_eq!(labels(&ALL, false, ME, cx), nothing, "not about oneself");
    assert_eq!(labels(&ALL, false, 99, cx), nothing, "nor a stranger");
    assert_eq!(labels(&[], false, 2, cx), ["Report"]);
    assert_eq!(
        labels(&ALL, false, 2, cx),
        [
            "Report",
            "Change nickname",
            "Warn",
            "Time out",
            "Sign out everywhere",
            "Ban"
        ]
    );
    let few = [Right::MODERATE_MEMBERS];
    assert_eq!(
        labels(&few, true, 2, cx),
        ["Report", "Warn", "End the timeout"]
    );
}

/// Edge case: the right alone is not enough against an equal or somebody
/// higher.
#[gpui::test]
fn nothing_is_offered_against_an_equal(cx: &mut TestAppContext) {
    for user in [3, 4] {
        assert_eq!(labels(&ALL, false, user, cx), ["Report"]);
    }
}

#[gpui::test]
fn only_roles_below_the_viewers_own_can_change(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let api = Arc::new(FakeMembers::default());
    let actions: Rc<dyn MemberActions> = Rc::new(Around(Arc::clone(&api)));
    let of = |rights: &[Right], user: i64, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let m = models(rights, false, cx);
            role_items(
                m.read(cx),
                &actions,
                (session(), UserId::new(user).unwrap()),
                cx,
            )
        })
    };
    assert!(of(&ALL, 2, cx).is_empty(), "without the right");
    assert!(of(&[Right::MANAGE_ROLES], 3, cx).is_empty(), "an equal");
    let items = of(&[Right::MANAGE_ROLES], 2, cx);
    let shown: Vec<_> = (items.iter())
        .map(|i| (i.label().to_owned(), i.is_checked()))
        .collect();
    assert_eq!(
        shown,
        [
            ("Helper".to_owned(), Some(true)),
            ("Member".to_owned(), Some(true))
        ]
    );
    let window = cx.add_empty_window();
    window.update(|window, cx| items[0].activate(window, cx));
    window.run_until_parked();
    assert_eq!(api.calls(), ["role 2 2 false"]);
}

/// Nobody hands out a right they do not hold: a role that brings one is
/// there to take away, not to give.
#[gpui::test]
fn a_role_with_more_rights_is_not_offered(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let actions: Rc<dyn MemberActions> = Rc::new(Around(Arc::default()));
    let to_somebody_without = |rights: &[Right]| {
        cx.update(|cx| {
            let m = models(rights, false, cx);
            let who = (session(), UserId::new(5).unwrap());
            let items = role_items(m.read(cx), &actions, who, cx);
            items
                .iter()
                .map(|i| i.label().to_owned())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(to_somebody_without(&[Right::MANAGE_ROLES]), ["Member"]);
    let both = [Right::MANAGE_ROLES, Right::VIEW_AUDIT_LOG];
    assert_eq!(to_somebody_without(&both), ["Helper", "Member"]);
}
