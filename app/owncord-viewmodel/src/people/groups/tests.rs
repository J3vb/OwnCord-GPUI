use std::sync::Arc;

use owncord_client::types::{
    Delta, DeltaKind, GameActivity, ListeningActivity, MemberRow, PresenceRow, Rev, RoleId,
    RoleRow, SessionId, UserId, UserStatus,
};

use super::MemberGroup;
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
            let label = g.kind.id().trim_start_matches("members:").to_owned();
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

/// A game counts before the status, except for who is offline, and the song
/// somebody listens to counts for nothing. The hoisted roles make no group,
/// and the names keep their colours.
#[test]
fn the_groups_are_what_people_do() {
    use UserStatus::*;
    let playing = |mut m: (Arc<MemberRow>, Arc<PresenceRow>)| {
        Arc::make_mut(&mut m.1).activity = GameActivity::new("Chess", 0);
        m
    };
    let mut listener = member(17, "gus", &[4], "everyone", Online);
    Arc::make_mut(&mut listener.1).listening = ListeningActivity::new("Song", "", "Player", 0, 0);
    let l = list(
        vec![
            role(1, "Owner", 100, true, Some("#e74c3c")),
            role(2, "Mod", 50, true, None),
            role(3, "Gamer", 40, false, Some("#00ff00")),
            role(4, "everyone", 0, false, None),
        ],
        vec![
            member(10, "zoe", &[1, 4], "owner", Online),
            // The colour comes from the highest role that has one.
            member(11, "amy", &[2, 3, 4], "mod", Idle),
            member(12, "bob", &[3, 4], "gamer", Dnd),
            playing(member(13, "cat", &[4], "everyone", Dnd)),
            playing(member(14, "dan", &[1], "owner", Offline)),
            member(15, "eve", &[2], "mod", Invisible),
            playing(member(16, "ben", &[4], "everyone", Online)),
            listener,
        ],
    );
    assert_eq!(
        shape(&l),
        vec![
            (s("game"), vec![(s("ben"), None), (s("cat"), None)]),
            (
                s("online"),
                vec![(s("gus"), None), (s("zoe"), Some(s("#e74c3c")))]
            ),
            (s("away"), vec![(s("amy"), Some(s("#00ff00")))]),
            (s("dnd"), vec![(s("bob"), Some(s("#00ff00")))]),
            (
                s("offline"),
                vec![(s("dan"), Some(s("#e74c3c"))), (s("eve"), None)]
            ),
        ]
    );
    assert_eq!(l.online(), 6);
}

/// Edge case: a member whose role ids are unknown (an older server, or a
/// role deleted mid-session) takes the colour of the row's top role name.
#[test]
fn rows_without_known_role_ids_take_the_colour_of_the_top_role() {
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
        vec![(
            s("online"),
            vec![
                (s("ann"), Some(s("#f39c12"))),
                (s("ben"), None),
                (s("cid"), None)
            ]
        )]
    );
}

/// Edge case: a presence change moves a member between groups, and so does a
/// game that starts; a new role list colours the names again.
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
    let is = |presence| {
        d(DeltaKind::PresenceChanged {
            user: UserId::new(1).unwrap(),
            presence: Arc::new(presence),
        })
    };
    assert!(l.apply(&is(PresenceRow::new(Offline))));
    assert_eq!(shape(&l), vec![(s("offline"), vec![(s("ann"), None)])]);
    let mut game = PresenceRow::new(Online);
    game.activity = GameActivity::new("Chess", 0);
    assert!(l.apply(&is(game)));
    assert_eq!(shape(&l), vec![(s("game"), vec![(s("ann"), None)])]);
    assert!(l.apply(&is(PresenceRow::new(Online))));
    assert!(l.apply(&d(DeltaKind::RolesChanged {
        roles: Arc::from([role(1, "Owner", 100, false, Some("#00ff00"))]),
    })));
    assert_eq!(
        shape(&l),
        vec![(s("online"), vec![(s("ann"), Some(s("#00ff00")))])]
    );
    assert!(l.apply(&d(DeltaKind::SessionEnded)));
    assert!(l.groups().is_empty());
}
