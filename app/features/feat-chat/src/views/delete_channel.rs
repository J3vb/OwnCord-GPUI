//! "Delete Channel" in a channel's menu, which asks first.

use std::rc::Rc;

use gpui::App;
use owncord_client::types::{ChannelId, ChannelKind, ChannelOp};
use owncord_ui::kit::{ButtonKind, IconName, MenuItem};
use owncord_ui::{ConfirmDialog, Key, Text};
use owncord_viewmodel::Right;

use super::categories::ask_server;
use super::channel_menu::MenuSource;

impl MenuSource {
    /// The entry for `channel`; none without the right to manage channels.
    pub(super) fn delete_channel_item(&self, channel: ChannelId, cx: &App) -> Option<MenuItem> {
        let m = self.models.read(cx);
        if !m.rights(self.session, cx).has(Right::MANAGE_CHANNELS) {
            return None;
        }
        let row = m.channel(self.session, channel)?;
        let name = match row.kind {
            ChannelKind::Voice => row.name.to_string(),
            _ => format!("#{}", row.name),
        };
        let (host, chat, session) = (self.overlay.clone(), Rc::clone(&self.chat), self.session);
        let item = MenuItem::new(Text::new(Key::ChannelDelete), move |window, cx| {
            let chat = Rc::clone(&chat);
            ConfirmDialog::ask(
                &host,
                "delete-channel",
                Text::new(Key::ChannelDelete),
                vec![Text::new(Key::ChannelDeleteWarning).arg("channel", name.clone())],
                Text::new(Key::ChannelDelete),
                ButtonKind::Danger,
                move |_, cx| {
                    ask_server(&chat, session, ChannelOp::DeleteChannel { channel }, cx);
                },
                window,
                cx,
            );
        });
        Some(item.icon(IconName::Trash).danger())
    }
}
