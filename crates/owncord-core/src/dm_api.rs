//! The DM REST routes a session calls (api.md "Direct Messages"). The
//! session asks a [`DmSource`]; production calls the server over the pinned
//! transport, tests use the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::{
    AddGroupMembersRequest, CreateGroupDmRequest, DmList, DmRequestList, DmSummary, OpenDmReply,
    OpenDmRequest, RenameGroupDmRequest, TransferGroupOwnerRequest,
};
use owncord_proto::{ChannelId, DmRequestId, UserId};
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for a DM list reply: up to a few hundred summaries.
const DM_LIST_BODY_CAP: u64 = 2 * 1024 * 1024;

/// Cap for the small open/close replies.
const DM_SMALL_BODY_CAP: u64 = 64 * 1024;

/// A recipient's decision on a waiting message request (api.md "Message
/// Requests"). Only the recipient may decide, and only from `pending`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestDecision {
    /// Trust the sender and open the conversation.
    Accept,
    /// Drop the request out of the inbox; nothing else changes.
    Ignore,
    /// The same as ignore for the server; the held message stays.
    Delete,
    /// Block the sender, then drop the request.
    Block,
}

impl RequestDecision {
    /// The last path part of `POST /api/v1/dm-requests/{id}/{action}`.
    pub fn action(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Ignore => "ignore",
            Self::Delete => "delete",
            Self::Block => "block",
        }
    }
}

/// The DM routes.
pub trait DmSource: Send + Sync + 'static {
    /// `GET /api/v1/dms`: every open DM, most recent first.
    fn list(&self) -> BoxFuture<'static, Result<DmList, ApiError>>;

    /// `POST /api/v1/dms`: opens (or creates) the 1:1 DM with `user`.
    fn open(&self, user: UserId) -> BoxFuture<'static, Result<OpenDmReply, ApiError>>;

    /// `DELETE /api/v1/dms/{id}`: closes a 1:1 DM or leaves a group. The
    /// server confirms with `dm_channel_close`.
    fn close(&self, channel: ChannelId) -> BoxFuture<'static, Result<(), ApiError>>;

    /// `POST /api/v1/dms/group` (201): creates a group of the caller and
    /// 2 to 9 `recipients`; `name` may be `""`. Answers the new group from
    /// the creator's seat.
    fn create_group(
        &self,
        recipients: Vec<UserId>,
        name: String,
    ) -> BoxFuture<'static, Result<DmSummary, ApiError>>;

    /// `PATCH /api/v1/dms/{id}`: sets or (with `""`) clears a group's name.
    /// `None` is a `204`: the change happened, the summary follows as
    /// `dm_channel_open` (api.md; D-132).
    fn rename_group(
        &self,
        channel: ChannelId,
        name: String,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>>;

    /// `POST /api/v1/dms/{id}/members`: adds 1 to 9 people. `None` is a
    /// `204`, as for [`DmSource::rename_group`].
    fn add_members(
        &self,
        channel: ChannelId,
        users: Vec<UserId>,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>>;

    /// `DELETE /api/v1/dms/{id}/members/{user}` (204, owner only). The
    /// removed member gets `dm_channel_close`, the rest a refreshed
    /// `dm_channel_open`.
    fn remove_member(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<(), ApiError>>;

    /// `PUT /api/v1/dms/{id}/owner` (owner only). `None` is a `204`, as for
    /// [`DmSource::rename_group`].
    fn transfer_owner(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>>;

    /// `DELETE /api/v1/dms/{id}/icon`. `None` is a `204`, as for
    /// [`DmSource::rename_group`]. Uploading an icon is not a DM route of
    /// this trait.
    fn remove_icon(
        &self,
        channel: ChannelId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>>;

    /// `GET /api/v1/dm-requests`: the viewer's waiting message requests,
    /// newest first. The only way to recover a `dm_request` frame missed
    /// while offline (D-135).
    fn list_requests(&self) -> BoxFuture<'static, Result<DmRequestList, ApiError>>;

    /// `POST /api/v1/dm-requests/{id}/{accept|ignore|delete|block}`. A
    /// request that is no longer waiting answers 409 (or 404 when it is
    /// not the viewer's or is gone); the body of a 200 (`id`, `state`,
    /// `decided_at`) says nothing the status does not, so it is not read.
    fn decide_request(
        &self,
        id: DmRequestId,
        decision: RequestDecision,
    ) -> BoxFuture<'static, Result<(), ApiError>>;
}

/// A session without DM routes: every call is [`ApiError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDms;

impl DmSource for NoDms {
    fn list(&self) -> BoxFuture<'static, Result<DmList, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn open(&self, _user: UserId) -> BoxFuture<'static, Result<OpenDmReply, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn close(&self, _channel: ChannelId) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn create_group(
        &self,
        _recipients: Vec<UserId>,
        _name: String,
    ) -> BoxFuture<'static, Result<DmSummary, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn rename_group(
        &self,
        _channel: ChannelId,
        _name: String,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn add_members(
        &self,
        _channel: ChannelId,
        _users: Vec<UserId>,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn remove_member(
        &self,
        _channel: ChannelId,
        _user: UserId,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn transfer_owner(
        &self,
        _channel: ChannelId,
        _user: UserId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn remove_icon(
        &self,
        _channel: ChannelId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn list_requests(&self) -> BoxFuture<'static, Result<DmRequestList, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn decide_request(
        &self,
        _id: DmRequestId,
        _decision: RequestDecision,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The DM routes over the pinned transport.
#[derive(Clone)]
pub struct RestDms {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestDms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestDms").finish_non_exhaustive()
    }
}

impl RestDms {
    /// DM routes for the server of `transport`, authorised by `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

/// The summary a group route answers with; an empty body is the `204` the
/// docs allow after the change committed, not a failure.
fn summary_or_none(what: &'static str, body: &[u8]) -> Result<Option<DmSummary>, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    owncord_proto::decode_json::<DmSummary>(what, text(body)?)
        .map(Some)
        .map_err(|_| ApiError::BadReply)
}

fn text(body: &[u8]) -> Result<&str, ApiError> {
    std::str::from_utf8(body).map_err(|_| ApiError::BadReply)
}

impl DmSource for RestDms {
    fn list(&self) -> BoxFuture<'static, Result<DmList, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .get("/api/v1/dms", Some(&this.token), Some(DM_LIST_BODY_CAP))
                .await?;
            owncord_proto::decode_json::<DmList>("dm list", text(&body)?)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn open(&self, user: UserId) -> BoxFuture<'static, Result<OpenDmReply, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .post_json(
                    "/api/v1/dms",
                    &OpenDmRequest { recipient_id: user },
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            owncord_proto::decode_json::<OpenDmReply>("dm open", text(&body)?)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn close(&self, channel: ChannelId) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            this.transport
                .delete(
                    &format!("/api/v1/dms/{channel}"),
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            Ok(())
        })
    }

    fn create_group(
        &self,
        recipients: Vec<UserId>,
        name: String,
    ) -> BoxFuture<'static, Result<DmSummary, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .post_json(
                    "/api/v1/dms/group",
                    &CreateGroupDmRequest {
                        recipient_ids: recipients,
                        name,
                    },
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            // The 201 always carries the summary; without it the caller
            // could not name the new group.
            summary_or_none("group dm create", &body)?.ok_or(ApiError::BadReply)
        })
    }

    fn rename_group(
        &self,
        channel: ChannelId,
        name: String,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .patch_json(
                    &format!("/api/v1/dms/{channel}"),
                    &RenameGroupDmRequest { name },
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            summary_or_none("group dm rename", &body)
        })
    }

    fn add_members(
        &self,
        channel: ChannelId,
        users: Vec<UserId>,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .post_json(
                    &format!("/api/v1/dms/{channel}/members"),
                    &AddGroupMembersRequest { user_ids: users },
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            summary_or_none("group dm add", &body)
        })
    }

    fn remove_member(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            this.transport
                .delete(
                    &format!("/api/v1/dms/{channel}/members/{user}"),
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            Ok(())
        })
    }

    fn transfer_owner(
        &self,
        channel: ChannelId,
        user: UserId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .put_json(
                    &format!("/api/v1/dms/{channel}/owner"),
                    &TransferGroupOwnerRequest { user_id: user },
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            summary_or_none("group dm owner", &body)
        })
    }

    fn remove_icon(
        &self,
        channel: ChannelId,
    ) -> BoxFuture<'static, Result<Option<DmSummary>, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .delete(
                    &format!("/api/v1/dms/{channel}/icon"),
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            summary_or_none("group dm icon", &body)
        })
    }

    fn list_requests(&self) -> BoxFuture<'static, Result<DmRequestList, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .get(
                    "/api/v1/dm-requests",
                    Some(&this.token),
                    Some(DM_LIST_BODY_CAP),
                )
                .await?;
            owncord_proto::decode_json::<DmRequestList>("dm request list", text(&body)?)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn decide_request(
        &self,
        id: DmRequestId,
        decision: RequestDecision,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            this.transport
                .post_json(
                    &format!("/api/v1/dm-requests/{id}/{}", decision.action()),
                    &serde_json::Map::new(),
                    Some(&this.token),
                    Some(DM_SMALL_BODY_CAP),
                )
                .await?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMARY: &str = r#"{"channel_id": 100, "name": "Lunch crew", "is_group": true,
        "owner_id": 2, "icon": "", "recipients": [], "last_message_id": null,
        "last_message": "", "last_message_at": "", "unread_count": 0}"#;

    /// Edge case: the 200 routes may answer `204 No Content` once the change
    /// committed. An empty body is "no summary yet", not a failure.
    #[test]
    fn an_empty_reply_is_no_summary_not_an_error() {
        assert_eq!(summary_or_none("x", b"").unwrap(), None);
        assert_eq!(summary_or_none("x", b" \n").unwrap(), None);
        let s = summary_or_none("x", SUMMARY.as_bytes()).unwrap().unwrap();
        assert_eq!(s.channel_id.get(), 100);
        assert!(s.is_group);
    }

    #[test]
    fn a_decision_names_its_route() {
        assert_eq!(RequestDecision::Accept.action(), "accept");
        assert_eq!(RequestDecision::Ignore.action(), "ignore");
        assert_eq!(RequestDecision::Delete.action(), "delete");
        assert_eq!(RequestDecision::Block.action(), "block");
    }

    #[test]
    fn a_body_that_is_not_a_summary_is_a_bad_reply() {
        assert!(matches!(
            summary_or_none("x", b"{\"ok\":true}"),
            Err(ApiError::BadReply)
        ));
        assert!(matches!(
            summary_or_none("x", &[0xff, 0xfe]),
            Err(ApiError::BadReply)
        ));
    }
}
