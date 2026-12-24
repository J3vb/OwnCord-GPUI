//! The signed-in user's name on a server's entry (the user bar, Settings,
//! the own call tile) follows their own row in the member list.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, Entity, TestAppContext};
use owncord_client::types::{
    DeltaGroup, DeltaKind, MemberRow, PresenceRow, Rev, SessionId, UserId, UserStatus,
};
use owncord_viewmodel::{TimeZone, ViewModels};

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

/// The own row, with `shown` as its display name.
fn me(shown: Option<&str>) -> Arc<MemberRow> {
    let row = MemberRow::new(UserId::new(7).unwrap(), "owl");
    Arc::new(row.with_display_name(shown))
}

fn snapshot(shown: Option<&str>) -> DeltaKind {
    let presence = Arc::new(PresenceRow::new(UserStatus::Online));
    DeltaKind::MembersSnapshot {
        members: vec![(me(shown), presence)].into(),
    }
}

fn apply(models: &Entity<ViewModels>, to: SessionId, kind: DeltaKind, cx: &mut TestAppContext) {
    let group = DeltaGroup::new(to, Rev(1), vec![kind]);
    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
}

fn name(models: &Entity<ViewModels>, of: SessionId, cx: &mut TestAppContext) -> Option<String> {
    cx.read_entity(models, |m, cx| {
        let entry = m.servers.read(cx).entry(of)?;
        entry.user_name.as_ref().map(ToString::to_string)
    })
}

/// The tab says the login name; the members came before it, and a new display
/// name comes later, also on a server that is not on screen.
#[gpui::test]
fn the_own_name_follows_the_member_row(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let (shown, behind) = (session(1), session(2));
    apply(&models, shown, snapshot(Some("Barn Owl")), cx);
    apply(&models, behind, snapshot(None), cx);
    cx.update(|cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, _| {
            for (id, key) in [(behind, "b:1"), (shown, "a:1")] {
                s.signed_in(key, key, id);
                s.set_user_name(id, "owl");
                s.set_user(id, UserId::new(7).unwrap());
            }
        });
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_server(shown);
            cx.notify();
        });
        models.update(cx, |m, cx| {
            m.signed_in(shown, cx);
            m.signed_in(behind, cx);
        });
    });
    assert_eq!(name(&models, shown, cx).as_deref(), Some("Barn Owl"));
    assert_eq!(name(&models, behind, cx).as_deref(), Some("owl"));

    for (server, new) in [(shown, "Snowy Owl"), (behind, "Tawny Owl")] {
        apply(
            &models,
            server,
            DeltaKind::MemberChanged { row: me(Some(new)) },
            cx,
        );
        assert_eq!(name(&models, server, cx).as_deref(), Some(new));
    }
}
