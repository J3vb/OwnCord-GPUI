//! The custom emoji and sticker lists and their routes.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, AssetSource};
use owncord_proto::payloads::{WireEmoji, WireSticker};
use serde_json::Value;

use super::FakeServer;

impl FakeServer {
    /// The custom emoji and stickers the list routes answer with (not
    /// announced: broadcast an `emoji_update` for that).
    pub fn set_assets(&self, emoji: Vec<Value>, stickers: Vec<Value>) {
        let mut st = self.lock();
        st.emoji = emoji;
        st.stickers = stickers;
    }

    /// How many times the emoji list was read.
    pub fn emoji_reads(&self) -> u32 {
        self.lock().emoji_reads
    }

    /// The emoji and sticker list routes over the held lists.
    pub fn assets(&self) -> Arc<dyn AssetSource> {
        Arc::new(FakeAssets {
            server: self.clone(),
        })
    }
}

struct FakeAssets {
    server: FakeServer,
}

impl AssetSource for FakeAssets {
    fn emoji(&self) -> BoxFuture<'static, Result<Vec<WireEmoji>, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let list = {
                let mut st = server.lock();
                st.emoji_reads += 1;
                st.emoji.clone()
            };
            serde_json::from_value(Value::Array(list)).map_err(|_| ApiError::BadReply)
        })
    }

    fn stickers(&self) -> BoxFuture<'static, Result<Vec<WireSticker>, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let list = server.lock().stickers.clone();
            serde_json::from_value(Value::Array(list)).map_err(|_| ApiError::BadReply)
        })
    }
}
