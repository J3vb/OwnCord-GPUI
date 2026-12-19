//! The DM REST routes a session calls (api.md "Direct Messages"). The
//! session asks a [`DmSource`]; production calls the server over the pinned
//! transport, tests use the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::{DmList, OpenDmReply, OpenDmRequest};
use owncord_proto::{ChannelId, UserId};
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for a DM list reply: up to a few hundred summaries.
const DM_LIST_BODY_CAP: u64 = 2 * 1024 * 1024;

/// Cap for the small open/close replies.
const DM_SMALL_BODY_CAP: u64 = 64 * 1024;

/// The DM routes.
pub trait DmSource: Send + Sync + 'static {
    /// `GET /api/v1/dms`: every open DM, most recent first.
    fn list(&self) -> BoxFuture<'static, Result<DmList, ApiError>>;

    /// `POST /api/v1/dms`: opens (or creates) the 1:1 DM with `user`.
    fn open(&self, user: UserId) -> BoxFuture<'static, Result<OpenDmReply, ApiError>>;

    /// `DELETE /api/v1/dms/{id}`: closes a 1:1 DM or leaves a group. The
    /// server confirms with `dm_channel_close`.
    fn close(&self, channel: ChannelId) -> BoxFuture<'static, Result<(), ApiError>>;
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
}
