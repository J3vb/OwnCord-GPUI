//! Dispatch of the server-wide frames reduced by [`crate::server_state`]
//! and `nsfw_ack` (section 5.5, "Sidebar", "Emoji and stickers",
//! "Policies"), kept out of the main dispatch so lanes do not collide in it.

use owncord_proto::payloads::{
    ChannelCategories, EmojiUpdate, GameActivityPolicy, NotificationDefault, NsfwAck,
    ServerSettingsUpdate, SidebarPinOk, SidebarPinsUpdate, StickerUpdate, UploadPolicyUpdate,
    VideoBitrateCap, VoiceTextChat,
};
use owncord_proto::payloads::{WireEmoji, WireSticker};
use owncord_proto::{DecodeError, Envelope, ServerMsgType};

use super::{FETCH_RETRY_DELAYS, Task, decode};
use crate::error::ApiError;
use crate::server_state::ListRead;

/// The emoji and sticker lists one `ready` asked for.
pub(super) struct ListsRead {
    read: ListRead,
    emoji: Result<Vec<WireEmoji>, ApiError>,
    stickers: Result<Vec<WireSticker>, ApiError>,
}

/// One list, retried like a history page while the error is retryable.
pub(super) async fn with_retries<T, F, Fut>(mut call: F) -> Result<T, ApiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ApiError>>,
{
    let mut result = call().await;
    for delay in FETCH_RETRY_DELAYS {
        if !result.as_ref().is_err_and(ApiError::is_retryable) {
            break;
        }
        tokio::time::sleep(delay).await;
        result = call().await;
    }
    result
}

/// Whether [`Task::dispatch_server_frame`] reduces `kind`.
pub(super) fn handles(kind: ServerMsgType) -> bool {
    matches!(
        kind,
        ServerMsgType::SidebarPinsUpdate
            | ServerMsgType::SidebarPinOk
            | ServerMsgType::ChannelCategories
            | ServerMsgType::NsfwAck
            | ServerMsgType::EmojiUpdate
            | ServerMsgType::StickerUpdate
            | ServerMsgType::UploadPolicy
            | ServerMsgType::ServerSettings
            | ServerMsgType::GameActivityPolicy
            | ServerMsgType::VideoBitrateCap
            | ServerMsgType::NotificationDefault
            | ServerMsgType::VoiceTextChat
    )
}

impl Task {
    /// Reads the emoji and sticker lists (neither set is in `ready`; the
    /// frames carry later changes). A read from an earlier `ready`, or one
    /// a frame overtook, does not land ([`ListRead`]).
    pub(super) fn start_list_read(&mut self) {
        let read = self.domain.server_mut().begin_list_read();
        let assets = std::sync::Arc::clone(&self.assets);
        let tx = self.lists_tx.clone();
        self.aux.spawn(async move {
            let (emoji, stickers) = tokio::join!(
                with_retries(|| assets.emoji()),
                with_retries(|| assets.stickers())
            );
            // A separate task may wait for room; the session never does.
            let _ = tx
                .send(ListsRead {
                    read,
                    emoji,
                    stickers,
                })
                .await;
        });
    }

    pub(super) fn finish_list_read(&mut self, lists: ListsRead) {
        let server = self.domain.server_mut();
        let mut d = Vec::new();
        match &lists.emoji {
            Ok(list) => d.extend(server.apply_emoji_list(lists.read, list)),
            Err(e) => tracing::debug!(error = %e, "the emoji list was not read"),
        }
        match &lists.stickers {
            Ok(list) => d.extend(server.apply_sticker_list(lists.read, list)),
            Err(e) => tracing::debug!(error = %e, "the sticker list was not read"),
        }
        self.emit(d);
    }

    /// Decodes and reduces one frame [`handles`] accepts.
    pub(super) fn dispatch_server_frame(
        &mut self,
        kind: ServerMsgType,
        env: &Envelope<'_>,
    ) -> Result<(), DecodeError> {
        let d = match kind {
            ServerMsgType::SidebarPinsUpdate => {
                let p: SidebarPinsUpdate = decode(env)?;
                self.domain.server_mut().apply_pins(&p.0)
            }
            ServerMsgType::SidebarPinOk => {
                let p: SidebarPinOk = decode(env)?;
                self.domain.server_mut().apply_pins(&p.pins())
            }
            ServerMsgType::ChannelCategories => {
                let c: ChannelCategories = decode(env)?;
                self.domain.server_mut().apply_categories(&c.categories)
            }
            ServerMsgType::NsfwAck => {
                let a: NsfwAck = decode(env)?;
                self.domain.apply_nsfw_ack(a.channel_id, a.acknowledged)
            }
            ServerMsgType::EmojiUpdate => {
                let e: EmojiUpdate = decode(env)?;
                self.domain.server_mut().apply_emoji(&e.emoji)
            }
            ServerMsgType::StickerUpdate => {
                let s: StickerUpdate = decode(env)?;
                self.domain.server_mut().apply_stickers(&s.stickers)
            }
            ServerMsgType::UploadPolicy => {
                let u: UploadPolicyUpdate = decode(env)?;
                self.domain.server_mut().apply_upload_policy(&u)
            }
            ServerMsgType::ServerSettings => {
                let u: ServerSettingsUpdate = decode(env)?;
                self.domain.server_mut().apply_server_settings(&u.settings)
            }
            ServerMsgType::GameActivityPolicy => {
                let g: GameActivityPolicy = decode(env)?;
                self.domain.server_mut().apply_game_activity(g.enabled)
            }
            ServerMsgType::VideoBitrateCap => {
                let c: VideoBitrateCap = decode(env)?;
                self.domain
                    .server_mut()
                    .apply_video_cap(c.max_video_bitrate)
            }
            ServerMsgType::NotificationDefault => {
                let n: NotificationDefault = decode(env)?;
                self.domain.server_mut().apply_notification_default(n.level)
            }
            ServerMsgType::VoiceTextChat => {
                let v: VoiceTextChat = decode(env)?;
                self.domain.server_mut().apply_voice_text_chat(v.enabled)
            }
            _ => Vec::new(),
        };
        self.emit(d);
        Ok(())
    }
}
