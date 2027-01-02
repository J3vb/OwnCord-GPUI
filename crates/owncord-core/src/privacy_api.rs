//! The privacy routes a session calls (api.md "GET/PUT /api/v1/users/me/privacy",
//! "GET /api/v1/blocks", "PUT/DELETE /api/v1/blocks/{userId}"). The session asks a
//! [`PrivacySource`]; production calls the server over the pinned transport,
//! tests use the fake server's store. The server owns the values; the
//! session keeps only the block list ([`crate::state::BlockState`]).

use owncord_proto::UserId;
use owncord_transport::RestCalls;
use serde_json::{Value, json};

use crate::api::BoxFuture;
use crate::error::ApiError;
use crate::reply;

/// The route of both switches.
const PRIVACY: &str = "/api/v1/users/me/privacy";

/// Cap for every reply body (two flags, or a list of user ids).
const PRIVACY_BODY_CAP: Option<u64> = Some(1024 * 1024);

/// The two per-member direct message switches the server stores and
/// enforces. Both default to `true` on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmPrivacy {
    /// Members the user has not trusted may start a direct message.
    pub allow_member_dms: bool,
    /// A first message from such a member arrives as a message request.
    pub message_requests: bool,
}

impl DmPrivacy {
    /// The request body: both fields, as the server requires.
    fn body(self) -> Value {
        json!({
            "allow_member_dms": self.allow_member_dms,
            "message_requests": self.message_requests,
        })
    }

    /// Reads a reply: both fields must be booleans, others are ignored.
    fn from_body(body: &[u8]) -> Result<Self, ApiError> {
        let what = "privacy";
        let v: Value = reply::read(what, body)?;
        let flag = |key| reply::field(what, &v, key, Value::as_bool);
        Ok(Self {
            allow_member_dms: flag("allow_member_dms")?,
            message_requests: flag("message_requests")?,
        })
    }
}

/// Reads `{"blocked_user_ids": [..]}`. An id that is not a positive number
/// makes the reply unusable.
fn blocks_from_body(body: &[u8]) -> Result<Vec<UserId>, ApiError> {
    let what = "block list";
    let v: Value = reply::read(what, body)?;
    let id = |id: &Value| id.as_i64().and_then(UserId::new);
    reply::field(what, &v, "blocked_user_ids", |ids| {
        ids.as_array()?.iter().map(id).collect()
    })
}

/// The privacy routes.
pub trait PrivacySource: Send + Sync + 'static {
    /// `GET /api/v1/users/me/privacy`.
    fn get_dm_privacy(&self) -> BoxFuture<'static, Result<DmPrivacy, ApiError>>;

    /// `PUT /api/v1/users/me/privacy`: replaces both values and returns the
    /// stored ones. A refusal is [`ApiError::Transport`] with its HTTP
    /// status (400, 429).
    fn set_dm_privacy(&self, value: DmPrivacy) -> BoxFuture<'static, Result<DmPrivacy, ApiError>>;

    /// `GET /api/v1/blocks`: the ids of the users the signed-in user has
    /// blocked, in the server's order.
    fn list_blocks(&self) -> BoxFuture<'static, Result<Vec<UserId>, ApiError>>;

    /// `PUT /api/v1/blocks/{userId}`. Blocking someone already blocked
    /// succeeds.
    fn block(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>>;

    /// `DELETE /api/v1/blocks/{userId}`. Unblocking someone who is not
    /// blocked is a no-op the server answers 200.
    fn unblock(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>>;
}

/// One call of the privacy routes, as the session queues it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyCall {
    /// [`PrivacySource::get_dm_privacy`].
    GetDmPrivacy,
    /// [`PrivacySource::set_dm_privacy`].
    SetDmPrivacy(DmPrivacy),
    /// [`PrivacySource::list_blocks`].
    ListBlocks,
    /// [`PrivacySource::block`].
    Block(UserId),
    /// [`PrivacySource::unblock`].
    Unblock(UserId),
}

/// What a [`PrivacyCall`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivacyReply {
    /// The stored switches (a get or a set).
    DmPrivacy(DmPrivacy),
    /// The blocked users.
    Blocks(Vec<UserId>),
    /// The call has no data (a block or an unblock).
    Done,
}

impl PrivacyCall {
    /// Makes the call on `source`.
    pub(crate) async fn run(self, source: &dyn PrivacySource) -> Result<PrivacyReply, ApiError> {
        match self {
            Self::GetDmPrivacy => source.get_dm_privacy().await.map(PrivacyReply::DmPrivacy),
            Self::SetDmPrivacy(v) => source.set_dm_privacy(v).await.map(PrivacyReply::DmPrivacy),
            Self::ListBlocks => source.list_blocks().await.map(PrivacyReply::Blocks),
            Self::Block(u) => source.block(u).await.map(|()| PrivacyReply::Done),
            Self::Unblock(u) => source.unblock(u).await.map(|()| PrivacyReply::Done),
        }
    }
}

/// A session without the privacy routes: every call is
/// [`ApiError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPrivacy;

impl PrivacySource for NoPrivacy {
    fn get_dm_privacy(&self) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn set_dm_privacy(&self, _value: DmPrivacy) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn list_blocks(&self) -> BoxFuture<'static, Result<Vec<UserId>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn block(&self, _user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn unblock(&self, _user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The privacy routes over the pinned transport.
#[derive(Debug, Clone)]
pub struct RestPrivacy {
    calls: RestCalls,
}

impl RestPrivacy {
    /// The privacy routes, called with `calls`.
    pub fn new(calls: RestCalls) -> Self {
        Self { calls }
    }
}

impl PrivacySource for RestPrivacy {
    fn get_dm_privacy(&self) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        let sent = self.calls.get(PRIVACY, PRIVACY_BODY_CAP);
        reply::answer(sent, DmPrivacy::from_body)
    }

    fn set_dm_privacy(&self, value: DmPrivacy) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        let sent = self.calls.put(PRIVACY, value.body(), PRIVACY_BODY_CAP);
        reply::answer(sent, DmPrivacy::from_body)
    }

    fn list_blocks(&self) -> BoxFuture<'static, Result<Vec<UserId>, ApiError>> {
        let sent = self.calls.get("/api/v1/blocks", PRIVACY_BODY_CAP);
        reply::answer(sent, blocks_from_body)
    }

    fn block(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        let path = format!("/api/v1/blocks/{user}");
        // The route takes no fields.
        reply::done(self.calls.put(path, json!({}), PRIVACY_BODY_CAP))
    }

    fn unblock(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        let path = format!("/api/v1/blocks/{user}");
        reply::done(self.calls.delete(path, PRIVACY_BODY_CAP))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_privacy_reply_needs_both_flags_as_booleans() {
        let ok = DmPrivacy::from_body(br#"{"allow_member_dms":false,"message_requests":true}"#);
        assert_eq!(
            ok.unwrap(),
            DmPrivacy {
                allow_member_dms: false,
                message_requests: true
            }
        );
        for bad in [
            &br#"{"allow_member_dms":false}"#[..],
            br#"{"allow_member_dms":"no","message_requests":true}"#,
            b"not json",
        ] {
            assert!(matches!(DmPrivacy::from_body(bad), Err(ApiError::BadReply)));
        }
    }

    #[test]
    fn the_request_body_carries_both_fields() {
        let v = DmPrivacy {
            allow_member_dms: true,
            message_requests: false,
        };
        assert_eq!(
            v.body(),
            json!({"allow_member_dms": true, "message_requests": false})
        );
    }

    #[test]
    fn a_block_list_reads_ids_and_refuses_junk() {
        let ids = blocks_from_body(br#"{"blocked_user_ids":[2,7]}"#).unwrap();
        assert_eq!(ids.iter().map(|u| u.get()).collect::<Vec<_>>(), vec![2, 7]);
        assert!(
            blocks_from_body(br#"{"blocked_user_ids":[]}"#)
                .unwrap()
                .is_empty()
        );
        for bad in [
            &br#"{"blocked_user_ids":[0]}"#[..],
            br#"{"blocked_user_ids":["x"]}"#,
            br#"{}"#,
        ] {
            assert!(matches!(blocks_from_body(bad), Err(ApiError::BadReply)));
        }
    }
}
