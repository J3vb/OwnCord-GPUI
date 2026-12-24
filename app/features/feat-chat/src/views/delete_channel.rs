//! "Delete Channel" in a channel's menu, which asks first.

use std::rc::Rc;

use gpui::{App, Window};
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
        m.channel(self.session, channel)?;
        let source = self.clone();
        let item = MenuItem::new(Text::new(Key::ChannelDelete), move |window, cx| {
            source.ask_delete_channel(channel, window, cx);
        });
        Some(item.icon(IconName::Trash).danger())
    }

    /// Asks before `channel` goes.
    pub(super) fn ask_delete_channel(&self, channel: ChannelId, window: &mut Window, cx: &mut App) {
        let Some(row) = self.models.read(cx).channel(self.session, channel) else {
            return;
        };
        let name = match row.kind {
            ChannelKind::Voice => row.name.to_string(),
            _ => format!("#{}", row.name),
        };
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        let (chat, session) = (Rc::clone(&self.chat), self.session);
        ConfirmDialog::ask(
            &overlay,
            "delete-channel",
            Text::new(Key::ChannelDelete),
            vec![Text::new(Key::ChannelDeleteWarning).arg("channel", name)],
            Text::new(Key::ChannelDelete),
            ButtonKind::Danger,
            move |_, cx| {
                ask_server(&chat, session, ChannelOp::DeleteChannel { channel }, cx);
            },
            window,
            cx,
        );
    }
}
