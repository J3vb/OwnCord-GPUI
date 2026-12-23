//! The channel routes a session calls (api.md "PUT/DELETE
//! /api/v1/channels/{id}/nsfw-acknowledgement"). The session asks a
//! [`ChannelsSource`]; production calls the server over the pinned
//! transport, tests use the fake server's store.

use std::sync::Arc;

use owncord_proto::ChannelId;
use owncord_transport::Transport;
use secrecy::SecretString;
use serde_json::json;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for every reply body.
const CHANNELS_BODY_CAP: u64 = 1024 * 1024;

/// The channel routes.
pub trait ChannelsSource: Send + Sync + 'static {
    /// The viewer agrees to view age-restricted `channel`, or takes that
    /// back. The server keeps it for the account; repeating either is fine.
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>>;
}

/// A session without the channel routes: every call is
/// [`ApiError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoChannels;

impl ChannelsSource for NoChannels {
    fn set_age_consent(
        &self,
        _channel: ChannelId,
        _agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The channel routes over the pinned transport.
#[derive(Clone)]
pub struct RestChannels {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestChannels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestChannels").finish_non_exhaustive()
    }
}

impl RestChannels {
    /// The channel routes of the server of `transport`, authorised by
    /// `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

impl ChannelsSource for RestChannels {
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let path = format!("/api/v1/channels/{channel}/nsfw-acknowledgement");
            let (token, cap) = (Some(&this.token), Some(CHANNELS_BODY_CAP));
            if agreed {
                // The route takes no fields.
                this.transport
                    .put_json(&path, &json!({}), token, cap)
                    .await?;
            } else {
                this.transport.delete(&path, token, cap).await?;
            }
            Ok(())
        })
    }
}
