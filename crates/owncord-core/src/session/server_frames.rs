//! Dispatch of the server-wide frames reduced by [`crate::server_state`]
//! and `nsfw_ack` (section 5.5, "Sidebar", "Emoji and stickers",
//! "Policies"), kept out of the main dispatch so lanes do not collide in it.

use owncord_proto::payloads::{
    ChannelCategories, EmojiUpdate, GameActivityPolicy, NotificationDefault, NsfwAck,
    ServerSettingsUpdate, SidebarPinOk, SidebarPinsUpdate, StickerUpdate, UploadPolicyUpdate,
    VideoBitrateCap, VoiceTextChat,
};
use owncord_proto::{DecodeError, Envelope, ServerMsgType};

use super::{Task, decode};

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
