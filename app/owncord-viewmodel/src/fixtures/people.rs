//! A sample crowd of members, and blocks.

use std::sync::Arc;

use gpui::{App, Entity};
use owncord_client::types::{
    ChannelKind, DeltaGroup, DeltaKind, MemberRow, PresenceRow, Rev, RoleId, RoleRow, SessionId,
    UserId, UserStatus,
};

use super::{channel, channels, id, person_name, user};
use crate::models::ViewModels;

/// A large server over the sample: `members` people under two hoisted
/// roles, two in three of them present and every fourth with a custom
/// status, and `channels` more text channels.
pub fn crowd(
    models: &Entity<ViewModels>,
    session: SessionId,
    members: i64,
    extra_channels: i64,
    cx: &mut App,
) {
    let role = |n: i64, name: &str| {
        let mut r = RoleRow::new(id(n, RoleId::new), name, n);
        r.hoist = true;
        r.color = Some(Arc::from("#5865f2"));
        Arc::new(r)
    };
    let people: Vec<_> = (1..=members)
        .map(|n| {
            let mut row = MemberRow::new(user(n), &person_name(n));
            if n % 50 == 1 {
                row.role_ids = Arc::from([id(2, RoleId::new)]);
            } else if n % 10 == 1 {
                row.role_ids = Arc::from([id(1, RoleId::new)]);
            }
            let status = match n % 3 {
                0 => UserStatus::Offline,
                1 => UserStatus::Online,
                _ => UserStatus::Idle,
            };
            let mut presence = PresenceRow::new(status);
            if n % 4 == 0 {
                presence.custom_status = Some(Arc::from("away for a bit"));
            }
            (Arc::new(row), Arc::new(presence))
        })
        .collect();
    let mut tree = channels().to_vec();
    tree.extend((0..extra_channels).map(|n| {
        channel(
            1000 + n,
            &format!("room-{n}"),
            ChannelKind::Text,
            (1, "Text Channels", 0),
            None,
        )
    }));
    let group = DeltaGroup::new(
        session,
        Rev(60),
        vec![
            DeltaKind::ChannelTreeChanged {
                channels: tree.into(),
            },
            DeltaKind::RolesChanged {
                roles: Arc::from([role(2, "Owner"), role(1, "Moderator")]),
            },
            DeltaKind::MembersSnapshot {
                members: people.into(),
            },
        ],
    );
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

/// Replaces the users blocked in `session` as core does.
pub fn set_blocks(
    models: &Entity<ViewModels>,
    session: SessionId,
    users: Vec<UserId>,
    cx: &mut App,
) {
    let group = DeltaGroup::new(
        session,
        Rev(101),
        vec![DeltaKind::BlocksChanged {
            users: users.into(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}
