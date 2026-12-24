//! What the main pane shows when it is not a chat.

use gpui::App;
use owncord_client::types::ChannelKind;

use crate::ViewModels;

/// A kind of content that takes the chat's place in the main pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MainContent {
    /// The posts of the open forum channel.
    Forum,
    /// The Moderation Center of the server. It is no channel: it draws its
    /// own heading.
    Moderation,
}

impl ViewModels {
    /// What the main pane shows in place of a chat. A channel the tree does
    /// not hold yet counts as a chat.
    pub fn main_content(&self, cx: &App) -> Option<MainContent> {
        if self.navigator.read(cx).moderation_open() {
            return Some(MainContent::Moderation);
        }
        let channel = self.navigator.read(cx).main_channel()?;
        let kind = self.shown_tree().read(cx).channel(channel)?.kind;
        (kind == ChannelKind::Forum).then_some(MainContent::Forum)
    }
}
