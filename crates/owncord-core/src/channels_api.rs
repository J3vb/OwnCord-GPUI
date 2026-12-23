//! The channel routes a session calls (api.md "PUT/DELETE
//! /api/v1/channels/{id}/nsfw-acknowledgement", "Categories"). The session
//! asks a [`ChannelsSource`]; production calls the server over the pinned
//! transport, tests use the fake server's store.

use std::sync::Arc;

use owncord_proto::{CategoryId, ChannelId};
use owncord_transport::Transport;
use secrecy::SecretString;
use serde_json::json;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for every reply body.
const CHANNELS_BODY_CAP: u64 = 1024 * 1024;

/// A change of the server's channels by someone who manages them. The
/// session keeps nothing of it: the server tells everybody, the viewer too,
/// with the frames it sends before it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelOp {
    /// A new category, after the others.
    CreateCategory {
        /// Its name.
        name: String,
    },
    /// Another name for a category.
    RenameCategory {
        /// The category.
        category: CategoryId,
        /// The new name.
        name: String,
    },
    /// Removes a category; its channels stay, without one.
    DeleteCategory {
        /// The category.
        category: CategoryId,
    },
    /// The order of the categories. The server refuses a list that is not
    /// every category it has.
    OrderCategories {
        /// Every category, in the new order.
        order: Vec<CategoryId>,
    },
}

/// Where the management routes are.
const MANAGE: &str = "/api/v1/moderation/channels";

/// The channel routes.
pub trait ChannelsSource: Send + Sync + 'static {
    /// The viewer agrees to view age-restricted `channel`, or takes that
    /// back. The server keeps it for the account; repeating either is fine.
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>>;

    /// Changes the server's channels.
    fn manage(&self, op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>>;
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

    fn manage(&self, _op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>> {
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

    fn manage(&self, op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let (token, cap) = (Some(&this.token), Some(CHANNELS_BODY_CAP));
            let t = &this.transport;
            match op {
                ChannelOp::CreateCategory { name } => {
                    let path = format!("{MANAGE}/categories");
                    t.post_json(&path, &json!({ "name": name }), token, cap)
                        .await?
                }
                ChannelOp::RenameCategory { category, name } => {
                    let path = format!("{MANAGE}/categories/{category}");
                    t.patch_json(&path, &json!({ "name": name }), token, cap)
                        .await?
                }
                ChannelOp::DeleteCategory { category } => {
                    let path = format!("{MANAGE}/categories/{category}");
                    t.delete(&path, token, cap).await?
                }
                ChannelOp::OrderCategories { order } => {
                    let ids: Vec<i64> = order.iter().map(|c| c.get()).collect();
                    let path = format!("{MANAGE}/categories/order");
                    t.put_json(&path, &json!({ "ids": ids }), token, cap)
                        .await?
                }
            };
            Ok(())
        })
    }
}
