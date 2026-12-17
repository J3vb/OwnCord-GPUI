use std::sync::Arc;

use owncord_client::types::{
    Delta, DeltaKind, MemberRow, PresenceRow, Rev, RoleId, RoleRow, SessionId, UserId, UserStatus,
};

use super::{GroupKind, MemberGroup};
use crate::MemberList;

fn rid(n: i64) -> RoleId {
    RoleId::new(n).unwrap()
}

fn role(id: i64, name: &str, position: i64, hoist: bool, color: Option<&str>) -> Arc<RoleRow> {
    let mut r = RoleRow::new(rid(id), name, position);
    r.hoist = hoist;
    r.color = color.map(Arc::from);
    Arc::new(r)
}

fn member(
    id: i64,
    name: &str,
    roles: &[i64],
    top: &str,
    status: UserStatus,
) -> (Arc<MemberRow>, Arc<PresenceRow>) {
    let mut m = MemberRow::new(UserId::new(id).unwrap(), name);
    m.role_ids = roles.iter().map(|r| rid(*r)).collect();
    m.top_role = Arc::from(top);
    (Arc::new(m), Arc::new(PresenceRow::new(status)))
}

fn list(roles: Vec<Arc<RoleRow>>, members: Vec<(Arc<MemberRow>, Arc<PresenceRow>)>) -> MemberList {
    let s = SessionId::new(1).unwrap();
    let mut l = MemberList::new();
    for kind in [
        DeltaKind::RolesChanged {
            roles: roles.into(),
        },
        DeltaKind::MembersSnapshot {
            members: members.into(),
        },
    ] {
        l.apply(&Delta {
            session_id: s,
            rev: Rev(1),
            kind,
        });
    }
    l
}

/// (name, colour).
type Row = (String, Option<String>);

/// (group label, rows) for asserting.
fn shape(l: &MemberList) -> Vec<(String, Vec<Row>)> {
    l.groups()
        .iter()
        .map(|g: &MemberGroup| {
            let label = match &g.kind {
                GroupKind::Role(_) | GroupKind::Unlisted(_) => {
                    g.name.as_deref().unwrap().to_owned()
                }
                GroupKind::Online => "ONLINE".into(),
                GroupKind::Offline => "OFFLINE".into(),
            };
            let rows = g
                .entries
                .iter()
                .map(|e| {
                    (
                        l.members()[e.index].name.to_string(),
                        e.color.as_deref().map(str::to_owned),
                    )
                })
                .collect();
            (label, rows)
        })
        .collect()
}

fn s(v: &str) -> String {
    v.to_owned()
}

#[test]
fn hoisted_roles_then_online_then_offline_with_colours_kept() {
    use UserStatus::*;
    let l = list(
        vec![
            role(1, "Owner", 100, true, Some("#e74c3c")),
            role(2, "Mod", 50, true, None),
            role(3, "Gamer", 40, false, Some("#00ff00")),
            role(4, "everyone", 0, false, None),
        ],
        vec![
            member(10, "zoe", &[1, 4], "owner", Online),
            // Two hoisted roles: the higher wins; colour from the highest coloured role.
            member(11, "amy", &[2, 3, 4], "mod", Idle),
            member(12, "bob", &[3, 4], "gamer", Dnd),
            member(13, "cat", &[4], "everyone", Online),
            member(14, "dan", &[1], "owner", Offline),
            member(15, "eve", &[2], "mod", Invisible),
        ],
    );
    assert_eq!(
        shape(&l),
        vec![
            (s("Owner"), vec![(s("zoe"), Some(s("#e74c3c")))]),
            (s("Mod"), vec![(s("amy"), Some(s("#00ff00")))]),
            (
                s("ONLINE"),
                vec![(s("bob"), Some(s("#00ff00"))), (s("cat"), None)]
            ),
            (
                s("OFFLINE"),
                vec![(s("dan"), Some(s("#e74c3c"))), (s("eve"), None)]
            ),
        ]
    );
}

/// Edge case: a member whose role ids are unknown (an older server, or a
/// role deleted mid-session) falls back to the row's top role name.
#[test]
fn rows_without_known_role_ids_group_by_top_role_name() {
    use UserStatus::*;
    let l = list(
        vec![role(1, "Admin", 10, true, Some("#f39c12"))],
        vec![
            member(1, "ann", &[], "admin", Online),
            member(2, "ben", &[99], "ghosts", Online),
            member(3, "cid", &[], "", Online),
        ],
    );
    assert_eq!(
        shape(&l),
        vec![
            (s("Admin"), vec![(s("ann"), Some(s("#f39c12")))]),
            (s("ghosts"), vec![(s("ben"), None)]),
            (s("ONLINE"), vec![(s("cid"), None)]),
        ]
    );
}

/// Edge case: a presence change moves a member between groups, and a new
/// role list regroups everyone.
#[test]
fn presence_and_role_changes_regroup() {
    use UserStatus::*;
    let mut l = list(
        vec![role(1, "Owner", 100, true, None)],
        vec![member(1, "ann", &[1], "owner", Online)],
    );
    let sid = SessionId::new(1).unwrap();
    let d = |kind| Delta {
        session_id: sid,
        rev: Rev(2),
        kind,
    };
    assert!(l.apply(&d(DeltaKind::PresenceChanged {
        user: UserId::new(1).unwrap(),
        presence: Arc::new(PresenceRow::new(Offline)),
    })));
    assert_eq!(shape(&l), vec![(s("OFFLINE"), vec![(s("ann"), None)])]);
    assert!(l.apply(&d(DeltaKind::PresenceChanged {
        user: UserId::new(1).unwrap(),
        presence: Arc::new(PresenceRow::new(Online)),
    })));
    assert!(l.apply(&d(DeltaKind::RolesChanged {
        roles: Arc::from([role(1, "Owner", 100, false, None)]),
    })));
    assert_eq!(shape(&l), vec![(s("ONLINE"), vec![(s("ann"), None)])]);
    assert!(l.apply(&d(DeltaKind::SessionEnded)));
    assert!(l.groups().is_empty());
}
