//! What a user's roles allow on a server. It only decides what is offered:
//! the server checks every action itself.

use std::sync::Arc;

use owncord_client::types::{RoleId, RoleRow, permissions as bits};

/// One right a role can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Right(u64);

impl Right {
    /// Delete, pin and post past slow mode in any channel.
    pub const MANAGE_MESSAGES: Self = Self(bits::MANAGE_MESSAGES);
    /// Create, edit, order and delete channels and categories.
    pub const MANAGE_CHANNELS: Self = Self(bits::MANAGE_CHANNELS);
    /// Remove a member from the server.
    pub const KICK_MEMBERS: Self = Self(bits::KICK_MEMBERS);
    /// Ban and unban.
    pub const BAN_MEMBERS: Self = Self(bits::BAN_MEMBERS);
    /// Ping `@everyone`, `@here` and any role.
    pub const MENTION_EVERYONE: Self = Self(bits::MENTION_EVERYONE);
    /// The Moderation Center: reports, notes, warnings, timeouts.
    pub const MODERATE_MEMBERS: Self = Self(bits::MODERATE_MEMBERS);
    /// Change others' nicknames.
    pub const MANAGE_NICKNAMES: Self = Self(bits::MANAGE_NICKNAMES);
    /// Create roles and hand them out.
    pub const MANAGE_ROLES: Self = Self(bits::MANAGE_ROLES);
    /// Change the server's name, icon and emoji.
    pub const MANAGE_SERVER: Self = Self(bits::MANAGE_SERVER);
    /// Create and revoke invites.
    pub const MANAGE_INVITES: Self = Self(bits::MANAGE_INVITES);
    /// Read the audit log.
    pub const VIEW_AUDIT_LOG: Self = Self(bits::VIEW_AUDIT_LOG);
    /// Everything.
    pub const ADMINISTRATOR: Self = Self(bits::ADMINISTRATOR);

    /// Only an administrator or the owner may hand these out.
    const BY_ADMINISTRATORS: u64 = bits::MOVE_MEMBERS
        | bits::MANAGE_BACKUPS
        | bits::VIEW_DIAGNOSTICS
        | bits::ERASE_ACCOUNTS
        | Self::BY_THE_OWNER;
    /// Only the owner may hand these out.
    const BY_THE_OWNER: u64 = bits::RESTORE_BACKUPS
        | bits::MANAGE_CONFIG
        | bits::MANAGE_UPDATES
        | bits::MANAGE_TOKENS
        | bits::ISSUE_RECOVERY;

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

    /// Whether a user with these rights may take `role` from a member, as
    /// far as what it allows goes; `owner` when they own the server.
    #[must_use]
    pub fn may_take(self, role: &RoleRow, owner: bool) -> bool {
        let kept = if owner {
            0
        } else if self.has(Right::ADMINISTRATOR) {
            Right::BY_THE_OWNER
        } else {
            Right::BY_ADMINISTRATORS
        };
        role.permissions & kept == 0
    }

    /// Whether they may give `role` to a member with the rights `has`:
    /// nobody hands out what they do not hold.
    #[must_use]
    pub fn may_give(self, role: &RoleRow, has: Self, owner: bool) -> bool {
        let missing = role.permissions & !has.0 & !self.0;
        self.may_take(role, owner) && (missing == 0 || self.has(Right::ADMINISTRATOR))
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

    #[test]
    fn nobody_hands_out_what_they_do_not_hold() {
        let kick = role(1, Right::KICK_MEMBERS.0);
        let voice = role(2, bits::MOVE_MEMBERS);
        let tokens = role(3, bits::MANAGE_TOKENS);
        let none = Rights::default();
        let mover = Rights(Right::MANAGE_ROLES.0 | bits::MOVE_MEMBERS);
        assert!(!mover.may_give(&kick, none, false));
        assert!(mover.may_give(&kick, Rights(Right::KICK_MEMBERS.0), false));
        assert!(mover.may_take(&kick, false));
        assert!(!mover.may_give(&voice, none, false) && !mover.may_take(&voice, false));
        let admin = Rights(Right::ADMINISTRATOR.0);
        assert!(admin.may_give(&kick, none, false) && admin.may_give(&voice, none, false));
        assert!(!admin.may_give(&tokens, none, false) && !admin.may_take(&tokens, false));
        assert!(admin.may_give(&tokens, none, true) && admin.may_take(&tokens, true));
    }
}
