//! What a user's roles allow on a server. It only decides what is offered:
//! the server checks every action itself. The bits are the server's
//! (J3vb/OwnCord `Server/permissions/permissions.go`; AGPL-3.0).

use std::sync::Arc;

use owncord_client::types::{RoleId, RoleRow};

/// One right a role can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Right(u64);

impl Right {
    /// Delete, pin and post past slow mode in any channel.
    pub const MANAGE_MESSAGES: Self = Self(0x0001_0000);
    /// Create, edit, order and delete channels and categories.
    pub const MANAGE_CHANNELS: Self = Self(0x0002_0000);
    /// Remove a member from the server.
    pub const KICK_MEMBERS: Self = Self(0x0004_0000);
    /// Ban and unban.
    pub const BAN_MEMBERS: Self = Self(0x0008_0000);
    /// Mute and deafen others in voice.
    pub const MUTE_MEMBERS: Self = Self(0x0010_0000);
    /// Ping `@everyone`, `@here` and any role.
    pub const MENTION_EVERYONE: Self = Self(0x0020_0000);
    /// The Moderation Center: reports, notes, warnings, timeouts.
    pub const MODERATE_MEMBERS: Self = Self(0x0040_0000);
    /// Change others' nicknames.
    pub const MANAGE_NICKNAMES: Self = Self(0x0080_0000);
    /// Create roles and hand them out.
    pub const MANAGE_ROLES: Self = Self(0x0100_0000);
    /// Change the server's name, icon and emoji.
    pub const MANAGE_SERVER: Self = Self(0x0200_0000);
    /// Create and revoke invites.
    pub const MANAGE_INVITES: Self = Self(0x0400_0000);
    /// Read the audit log.
    pub const VIEW_AUDIT_LOG: Self = Self(0x0800_0000);
    /// Everything.
    pub const ADMINISTRATOR: Self = Self(0x4000_0000);

    /// The right as a role's `permissions` hold it.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }
}

/// The rights of one user; none by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rights(u64);

impl Rights {
    /// What `held` allow together, out of the server's `roles`. A role the
    /// server did not send allows nothing.
    #[must_use]
    pub fn of(roles: &[Arc<RoleRow>], held: &[RoleId]) -> Self {
        let held = roles.iter().filter(|r| held.contains(&r.id));
        Self(held.fold(0, |all, r| all | r.permissions))
    }

    /// Whether they include `right`; an administrator has every right.
    #[must_use]
    pub fn has(self, right: Right) -> bool {
        self.0 & (right.0 | Right::ADMINISTRATOR.0) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: i64) -> RoleId {
        RoleId::new(n).unwrap()
    }

    fn role(n: i64, permissions: u64) -> Arc<RoleRow> {
        let mut r = RoleRow::new(id(n), "role", n);
        r.permissions = permissions;
        Arc::new(r)
    }

    #[test]
    fn any_held_role_grants_and_an_administrator_has_all() {
        let roles = [
            role(1, Right::VIEW_AUDIT_LOG.0),
            role(2, Right::MANAGE_INVITES.0),
            role(3, Right::ADMINISTRATOR.0),
        ];
        let of =
            |held: &[i64]| Rights::of(&roles, &held.iter().map(|n| id(*n)).collect::<Vec<_>>());
        let has = |held: &[i64]| {
            [
                Right::VIEW_AUDIT_LOG,
                Right::MANAGE_INVITES,
                Right::MODERATE_MEMBERS,
            ]
            .map(|r| of(held).has(r))
        };
        assert_eq!(has(&[1]), [true, false, false]);
        assert_eq!(has(&[1, 2]), [true, true, false]);
        assert_eq!(has(&[3]), [true, true, true]);
        assert_eq!(has(&[]), [false; 3]);
        assert_eq!(has(&[9]), [false; 3], "a role the server did not send");
    }
}
