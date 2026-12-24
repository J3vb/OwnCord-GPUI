//! What a moderator does to a member outside a report: warn, time out, ban,
//! sign out, rename, hand out roles, refuse new accounts and clear a channel
//! (OwnCord `docs/api.md` "Moderator actions", "Member actions", "Server
//! Lockdown", "Message Endpoints").
//!
//! The calls hold the transport and token their session had when they were
//! made, as [`crate::moderation`]'s; a refusal means the same there.

use std::time::Duration;

use owncord_proto::payloads::{Entries, Timestamp};
use owncord_proto::{ChannelId, RoleId, UserId, decode_json};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::moderation::{Answer, Moderation, ModerationError, VoiceHalf, voice_half};

/// The server deletes this many messages at most at once.
pub const MAX_PURGE: u32 = 100;

const MEMBERS: &str = "/api/v1/moderation/members";

/// Longest reason of a ban outside a report, in characters.
pub const MAX_BAN_REASON_CHARS: usize = 200;

/// How long after the first request the server takes the same ban again as
/// "go on deleting": an hour, less the time a request may be on its way.
pub const BAN_RETRY: Duration = Duration::from_secs(55 * 60);

/// A ban that also deletes messages answers when they are gone; the server
/// takes up to 20 seconds for them.
const BAN_TIMEOUT: Duration = Duration::from_secs(60);

/// The server lists this many members at most at a time.
const PAGE: usize = 500;
/// Pages read at most: more bans than anyone scrolls through.
const MAX_PAGES: usize = 20;

/// A ban as it is asked for. A retry has to be the very same.
#[derive(Clone, PartialEq, Eq)]
pub struct Ban {
    /// Shown to the member once the ban ends; may be empty.
    pub reason: String,
    /// Its length in hours; `None` for good.
    pub hours: Option<u32>,
    /// Deletes what they wrote in the last so many seconds; `0` nothing.
    pub delete_seconds: u32,
}

impl std::fmt::Debug for Ban {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ban")
            .field("hours", &self.hours)
            .field("delete_seconds", &self.delete_seconds)
            .finish_non_exhaustive()
    }
}

/// How the deletion that came with a ban went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Purge {
    /// Messages this request deleted.
    pub deleted: u64,
    /// Nothing is left to delete.
    pub complete: bool,
}

/// A banned member.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct BannedMember {
    /// Who.
    pub id: UserId,
    /// Their name to sign in with.
    pub username: String,
    /// Their nickname.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Why; may be empty.
    #[serde(default)]
    pub ban_reason: String,
    /// When it ends; `None` for good.
    #[serde(default)]
    pub ban_expires: Option<Timestamp>,
    /// Their roles, which the ban leaves.
    #[serde(default)]
    pub role_ids: Vec<RoleId>,
}

impl BannedMember {
    /// The name they are known by.
    #[must_use]
    pub fn shown_name(&self) -> &str {
        let nickname = self.display_name.as_deref();
        nickname.filter(|n| !n.is_empty()).unwrap_or(&self.username)
    }
}

impl std::fmt::Debug for BannedMember {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BannedMember")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The calls. [`Moderation`] is the production implementation; tests use a
/// fake.
pub trait MemberApi: Send + Sync + 'static {
    /// Warns `user`; they have to acknowledge it.
    fn warn(&self, user: UserId, reason: String) -> Answer<'_, ()>;
    /// Times `user` out for `seconds`.
    fn time_out(&self, user: UserId, seconds: u32, reason: String) -> Answer<'_, VoiceHalf>;
    /// Ends `user`'s timeout early; [`ModerationError::Gone`] without one.
    fn end_timeout(&self, user: UserId) -> Answer<'_, ()>;
    /// Bans `user`. `None` when the server knows nothing of deleting along
    /// with it.
    fn ban(&self, user: UserId, ban: Ban) -> Answer<'_, Option<Purge>>;
    /// Lifts the ban of `user`.
    fn unban(&self, user: UserId) -> Answer<'_, ()>;
    /// Who is banned now.
    fn banned(&self) -> Answer<'_, Vec<BannedMember>>;
    /// Signs `user` out on every device.
    fn sign_out(&self, user: UserId) -> Answer<'_, ()>;
    /// Gives `user` another nickname, or none.
    fn rename(&self, user: UserId, name: Option<String>) -> Answer<'_, ()>;
    /// Gives `user` a role or takes it from them;
    /// [`ModerationError::Changed`] for their last one.
    fn set_role(&self, user: UserId, role: RoleId, on: bool) -> Answer<'_, ()>;
    /// Refuses new accounts for an hour.
    fn lock_down(&self) -> Answer<'_, ()>;
    /// Deletes the newest `count` messages of `channel`; how many it were.
    fn purge(&self, channel: ChannelId, count: u32) -> Answer<'_, u64>;
}

#[derive(Serialize)]
struct BanBody<'a> {
    banned: bool,
    ban_reason: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    ban_duration_hours: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delete_message_seconds: Option<u32>,
}

/// The ban stands whatever the answer says.
fn purge(answer: &[u8]) -> Option<Purge> {
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        purge: Option<Purge>,
    }
    let text = std::str::from_utf8(answer).ok()?;
    decode_json::<Reply>("ban", text).ok()?.purge
}

/// How many messages went; `None` for an answer this build cannot read.
fn purged(answer: &[u8]) -> Option<u64> {
    #[derive(Deserialize)]
    struct Reply {
        count: u64,
    }
    let text = std::str::from_utf8(answer).ok()?;
    Some(decode_json::<Reply>("purge", text).ok()?.count)
}

fn act_path(user: UserId, act: &str) -> String {
    format!("/api/v1/moderation/users/{user}/{act}")
}

impl MemberApi for Moderation {
    fn warn(&self, user: UserId, reason: String) -> Answer<'_, ()> {
        Box::pin(async move {
            let body = json!({ "reason": reason });
            self.post(&act_path(user, "warn"), &body).await.map(drop)
        })
    }

    fn time_out(&self, user: UserId, seconds: u32, reason: String) -> Answer<'_, VoiceHalf> {
        Box::pin(async move {
            let body = json!({ "reason": reason, "duration_seconds": seconds });
            let answer = self.post(&act_path(user, "timeout"), &body).await?;
            Ok(voice_half(&answer))
        })
    }

    fn end_timeout(&self, user: UserId) -> Answer<'_, ()> {
        crate::moderation::ModerationApi::lift_timeout(self, user)
    }

    fn ban(&self, user: UserId, ban: Ban) -> Answer<'_, Option<Purge>> {
        Box::pin(async move {
            let body = BanBody {
                banned: true,
                ban_reason: &ban.reason,
                ban_duration_hours: ban.hours,
                delete_message_seconds: (ban.delete_seconds > 0).then_some(ban.delete_seconds),
            };
            let path = format!("{MEMBERS}/{user}");
            let answer = if ban.delete_seconds > 0 {
                self.patch_within(&path, &body, BAN_TIMEOUT).await?
            } else {
                self.patch(&path, &body).await?
            };
            Ok(purge(&answer))
        })
    }

    fn unban(&self, user: UserId) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{MEMBERS}/{user}");
            self.patch(&path, &json!({ "banned": false }))
                .await
                .map(drop)
        })
    }

    fn banned(&self) -> Answer<'_, Vec<BannedMember>> {
        Box::pin(async move {
            let mut all = Vec::new();
            for page in 0..MAX_PAGES {
                let offset = page * PAGE;
                let path = format!("{MEMBERS}/?limit={PAGE}&offset={offset}&banned=1");
                let rows: Entries<BannedMember> = self.read("banned members", &path).await?;
                let read = rows.len() + usize::try_from(rows.skipped()).unwrap_or(0);
                all.extend(rows.to_vec());
                if read < PAGE {
                    break;
                }
            }
            Ok(all)
        })
    }

    fn sign_out(&self, user: UserId) -> Answer<'_, ()> {
        Box::pin(async move { self.delete(&format!("{MEMBERS}/{user}/sessions")).await })
    }

    fn rename(&self, user: UserId, name: Option<String>) -> Answer<'_, ()> {
        Box::pin(async move {
            let body = json!({ "display_name": name });
            self.put(&act_path(user, "nickname"), &body).await
        })
    }

    fn set_role(&self, user: UserId, role: RoleId, on: bool) -> Answer<'_, ()> {
        Box::pin(async move {
            let path = format!("{MEMBERS}/{user}/roles/{role}");
            if on {
                self.put(&path, &json!({})).await
            } else {
                self.delete(&path).await
            }
        })
    }

    fn lock_down(&self) -> Answer<'_, ()> {
        Box::pin(async move {
            let body = json!({ "minutes": 60 });
            self.put("/api/v1/server/lockdown", &body).await
        })
    }

    fn purge(&self, channel: ChannelId, count: u32) -> Answer<'_, u64> {
        Box::pin(async move {
            let path = format!("/api/v1/channels/{channel}/messages/purge");
            let answer = self.post(&path, &json!({ "limit": count })).await?;
            purged(&answer).ok_or(ModerationError::Unconfirmed)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ban_names_only_what_was_chosen() {
        let body = |hours, delete: Option<u32>| {
            serde_json::to_string(&BanBody {
                banned: true,
                ban_reason: "",
                ban_duration_hours: hours,
                delete_message_seconds: delete,
            })
            .unwrap()
        };
        assert_eq!(body(None, None), r#"{"banned":true,"ban_reason":""}"#);
        assert_eq!(
            body(Some(24), Some(3600)),
            r#"{"banned":true,"ban_reason":"","ban_duration_hours":24,"delete_message_seconds":3600}"#
        );
    }

    #[test]
    fn a_deletion_is_known_only_from_the_answer() {
        let part = br#"{"id":3,"purge":{"deleted":10000,"complete":false}}"#;
        let some = Purge {
            deleted: 10_000,
            complete: false,
        };
        assert_eq!(purge(part), Some(some));
        assert_eq!(purge(br#"{"id":3}"#), None);
        assert_eq!(purge(b""), None);
        assert_eq!(
            purged(br#"{"channel_id":5,"ids":[2,1],"count":2}"#),
            Some(2)
        );
        assert_eq!(purged(b""), None);
    }

    #[test]
    fn debug_prints_no_reason_and_no_name() {
        let b: BannedMember = serde_json::from_str(
            r#"{"id":3,"username":"alex","ban_reason":"spam","ban_expires":null,"banned":true}"#,
        )
        .unwrap();
        let ban = Ban {
            reason: "spam".into(),
            hours: None,
            delete_seconds: 0,
        };
        let text = format!("{b:?} {ban:?}");
        assert!(!text.contains("spam") && !text.contains("alex"), "{text}");
    }
}
