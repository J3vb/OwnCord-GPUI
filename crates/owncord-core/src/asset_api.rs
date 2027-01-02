//! The custom emoji and sticker lists a session reads at each `ready`
//! (api.md "Emoji", "Stickers"): `emoji_update` and `sticker_update` carry
//! later changes, and neither set is in `ready`. The session asks an
//! [`AssetSource`]; production calls the server over the pinned transport,
//! tests use the fake server's lists.

use owncord_proto::payloads::{WireEmoji, WireSticker};
use owncord_transport::RestCalls;

use crate::api::BoxFuture;
use crate::error::ApiError;
use crate::reply;

/// Cap for one list reply: a few thousand short entries.
const LIST_BODY_CAP: Option<u64> = Some(2 * 1024 * 1024);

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
#[derive(Debug, Clone)]
pub struct RestAssets {
    calls: RestCalls,
}

impl RestAssets {
    /// The list routes, called with `calls`.
    pub fn new(calls: RestCalls) -> Self {
        Self { calls }
    }
}

impl AssetSource for RestAssets {
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>> {
        let sent = self.calls.get("/api/v1/emoji/", LIST_BODY_CAP);
        reply::answer(sent, |body| reply::read("emoji list", body))
    }

    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>> {
        let sent = self.calls.get("/api/v1/stickers/", LIST_BODY_CAP);
        reply::answer(sent, |body| reply::read("sticker list", body))
    }
}
