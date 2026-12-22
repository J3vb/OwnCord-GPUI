//! Member, role and timeout frames (protocol.md "Initial State (ready)"
//! `members[]`, `roles[]`, `member_timeouts[]`; "Member Updates";
//! "user_update"; "member_timeouts").
//!
//! Content-bearing shapes (profile text, custom status) have a hand-written
//! `Debug` that prints ids and sizes only (LOG-3).

use std::fmt;

use serde::{Deserialize, Deserializer};

use super::{ServerPayload, UserStatus};
use crate::ServerMsgType;
use crate::ids::{RoleId, UserId};

/// Decodes a field whose absence and `null` mean different things:
/// absent is `None` (keep what you hold), `null` is `Some(None)` (cleared).
/// Use with `#[serde(default, deserialize_with = "present")]`.
pub(crate) fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

fn len(s: Option<&String>) -> usize {
    s.map_or(0, String::len)
}

/// A member as `ready.members[]` and `member_join.user` carry it.
/// `status`, `custom_status` and `mobile` ride only `ready`; `member_join`
/// carries its status beside the user.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct WireMember {
    /// User id.
    pub id: UserId,
    /// The unique handle.
    pub username: String,
    /// Avatar file path, `null` when unset.
    #[serde(default)]
    pub avatar: Option<String>,
    /// Lower-case name of the top role.
    #[serde(default)]
    pub role: Option<String>,
    /// Every role held, top role first.
    #[serde(default)]
    pub role_ids: Vec<RoleId>,
    /// Presence status (`ready` only; per viewer).
    #[serde(default)]
    pub status: Option<UserStatus>,
    /// Nickname, `null` or absent when unset.
    #[serde(default)]
    pub display_name: Option<String>,
    /// About Me text, `null` when unset.
    #[serde(default)]
    pub about: Option<String>,
    /// Account creation time (RFC 3339 UTC).
    #[serde(default, deserialize_with = "super::wire::opt_time")]
    pub created_at: Option<String>,
    /// Custom status line (`ready` only), `null` when unset.
    #[serde(default)]
    pub custom_status: Option<String>,
    /// On the phone app (`ready` only); omitted when false.
    #[serde(default)]
    pub mobile: bool,
    /// Voice E2EE identity key (base64), omitted when unpublished.
    #[serde(default)]
    pub identity_public_key: Option<String>,
    /// Banner file path, omitted when unset.
    #[serde(default)]
    pub banner: Option<String>,
    /// Banner colour, omitted when unset.
    #[serde(default)]
    pub banner_color: Option<String>,
}

impl fmt::Debug for WireMember {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireMember")
            .field("id", &self.id)
            .field("roles", &self.role_ids.len())
            .field("status", &self.status)
            .field("about_len", &len(self.about.as_ref()))
            .field("custom_status_len", &len(self.custom_status.as_ref()))
            .finish_non_exhaustive()
    }
}

/// A role as `ready.roles[]` and `roles_update` carry it. Only `id` is
/// required: a role with an odd entry must not fail a whole `ready`
/// (missing permissions read as none, the fail-safe value).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireRole {
    /// Role id.
    pub id: RoleId,
    /// Name.
    #[serde(default)]
    pub name: String,
    /// Colour, `null` when unset.
    #[serde(default)]
    pub color: Option<String>,
    /// Permission bits.
    #[serde(default)]
    pub permissions: u64,
    /// Sort position; higher ranks first.
    #[serde(default)]
    pub position: i64,
    /// The default role.
    #[serde(default)]
    pub is_default: bool,
    /// Its own member-list group. An older server omits it: every role is
    /// hoisted then (protocol.md "roles[]").
    #[serde(default)]
    pub hoist: Option<bool>,
    /// Any member may mention it.
    #[serde(default)]
    pub mentionable: bool,
}

/// One active timeout (`ready.member_timeouts[]`, `member_timeouts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WireTimeout {
    /// The member.
    pub user_id: UserId,
    /// When it ends (RFC 3339 UTC).
    #[serde(deserialize_with = "super::wire::time")]
    pub expires_at: String,
}

/// `member_join` (server to client, sequenced broadcast): a member the
/// recipient cannot have yet, or an unbanned one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemberJoin {
    /// The member.
    pub user: WireMember,
    /// The viewer-safe status they come online as; absent reads as offline
    /// (fail safe).
    #[serde(default)]
    pub status: Option<UserStatus>,
}

impl ServerPayload for MemberJoin {
    const TYPE: ServerMsgType = ServerMsgType::MemberJoin;
}

/// `member_update` (server to client, sequenced broadcast): one member's
/// roles changed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemberUpdate {
    /// The member.
    pub user_id: UserId,
    /// Name of the top role.
    pub role: String,
    /// Every role held, top role first.
    pub role_ids: Vec<RoleId>,
}

impl ServerPayload for MemberUpdate {
    const TYPE: ServerMsgType = ServerMsgType::MemberUpdate;
}

/// `member_update_batch` (server to client, sequenced broadcast): several
/// `member_update`s, applied in order.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemberUpdateBatch {
    /// The updates.
    pub members: Vec<MemberUpdate>,
}

impl ServerPayload for MemberUpdateBatch {
    const TYPE: ServerMsgType = ServerMsgType::MemberUpdateBatch;
}

/// `user_update` (server to client, sequenced broadcast): a full profile
/// snapshot. The nullable fields are always present on current servers;
/// an absent one keeps what the client holds, `null` clears it.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct UserUpdate {
    /// The user.
    pub user_id: UserId,
    /// The handle.
    pub username: String,
    /// Avatar path.
    #[serde(default, deserialize_with = "present")]
    pub avatar: Option<Option<String>>,
    /// Nickname.
    #[serde(default, deserialize_with = "present")]
    pub display_name: Option<Option<String>>,
    /// About Me text.
    #[serde(default, deserialize_with = "present")]
    pub about: Option<Option<String>>,
    /// Banner path.
    #[serde(default, deserialize_with = "present")]
    pub banner: Option<Option<String>>,
    /// Banner colour.
    #[serde(default, deserialize_with = "present")]
    pub banner_color: Option<Option<String>>,
    /// Identity key; omitted when none is published.
    #[serde(default)]
    pub identity_public_key: Option<String>,
}

impl fmt::Debug for UserUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserUpdate")
            .field("user_id", &self.user_id)
            .field(
                "about_len",
                &self.about.as_ref().map_or(0, |a| len(a.as_ref())),
            )
            .finish_non_exhaustive()
    }
}

impl ServerPayload for UserUpdate {
    const TYPE: ServerMsgType = ServerMsgType::UserUpdate;
}

/// `member_ban` (server to client, sequenced broadcast).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MemberBan {
    /// The banned member.
    pub user_id: UserId,
}

impl ServerPayload for MemberBan {
    const TYPE: ServerMsgType = ServerMsgType::MemberBan;
}

/// `roles_update` (server to client, sequenced broadcast): the whole role
/// list, position descending.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RolesUpdate {
    /// Every role.
    pub roles: Vec<WireRole>,
}

impl ServerPayload for RolesUpdate {
    const TYPE: ServerMsgType = ServerMsgType::RolesUpdate;
}

/// `member_timeouts` (server to client, targeted, unsequenced): the whole
/// list this viewer may see.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MemberTimeouts {
    /// Every active timeout.
    pub timeouts: Vec<WireTimeout>,
}

impl ServerPayload for MemberTimeouts {
    const TYPE: ServerMsgType = ServerMsgType::MemberTimeouts;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// protocol.md "member_update_batch" example; no epoch-2 fixture
    /// journey carries the frame.
    #[test]
    fn member_update_batch_doc_sample_decodes() {
        let b: MemberUpdateBatch = serde_json::from_str(
            r#"{"members":[{"user_id":5,"role":"moderator","role_ids":[3,4]},
                {"user_id":9,"role":"member","role_ids":[4]}]}"#,
        )
        .unwrap();
        assert_eq!(b.members.len(), 2);
        assert_eq!(b.members[0].role_ids.len(), 2);
        assert!(
            serde_json::from_str::<MemberUpdateBatch>(r#"{"members":[{"user_id":5,"role":"m"}]}"#)
                .is_err(),
            "role_ids is required"
        );
    }

    #[test]
    fn user_update_tells_absent_from_null() {
        let u: UserUpdate =
            serde_json::from_str(r#"{"user_id":5,"username":"n","avatar":null,"about":"hi"}"#)
                .unwrap();
        assert_eq!(u.avatar, Some(None));
        assert_eq!(u.about, Some(Some("hi".into())));
        assert_eq!(u.display_name, None);
        assert!(!format!("{u:?}").contains("hi"));
    }

    #[test]
    fn older_server_roles_are_hoisted_by_absence() {
        let r: WireRole =
            serde_json::from_str(r#"{"id":1,"name":"a","permissions":0,"position":1}"#).unwrap();
        assert_eq!(r.hoist, None);
    }
}
