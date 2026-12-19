//! The custom emoji and sticker lists a session reads at each `ready`
//! (api.md "Emoji", "Stickers"): `emoji_update` and `sticker_update` carry
//! later changes, and neither set is in `ready`. The session asks an
//! [`AssetSource`]; production calls the server over the pinned transport,
//! tests use the fake server's lists.

use std::sync::Arc;

use owncord_proto::payloads::{WireEmoji, WireSticker};
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for one list reply: a few thousand short entries.
const LIST_BODY_CAP: u64 = 2 * 1024 * 1024;

/// The emoji and sticker list routes.
pub trait AssetSource: Send + Sync + 'static {
    /// `GET /api/v1/emoji/`: the server's custom emoji.
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>>;

    /// `GET /api/v1/stickers/`: the server's stickers.
    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>>;
}

/// A session without the list routes: every call is
/// [`ApiError::Unavailable`], and the sets fill from the live frames only.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoAssets;

impl AssetSource for NoAssets {
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The list routes over the pinned transport.
#[derive(Clone)]
pub struct RestAssets {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestAssets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestAssets").finish_non_exhaustive()
    }
}

impl RestAssets {
    /// List routes for the server of `transport`, authorised by `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    /// The body of `GET path`, as text.
    fn get(&self, path: &'static str) -> BoxFuture<'static, Result<String, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let body = this
                .transport
                .get(path, Some(&this.token), Some(LIST_BODY_CAP))
                .await?;
            String::from_utf8(body.to_vec()).map_err(|_| ApiError::BadReply)
        })
    }
}

impl AssetSource for RestAssets {
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>> {
        let body = self.get("/api/v1/emoji/");
        Box::pin(async move {
            owncord_proto::decode_json("emoji list", &body.await?).map_err(|_| ApiError::BadReply)
        })
    }

    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>> {
        let body = self.get("/api/v1/stickers/");
        Box::pin(async move {
            owncord_proto::decode_json("sticker list", &body.await?).map_err(|_| ApiError::BadReply)
        })
    }
}
