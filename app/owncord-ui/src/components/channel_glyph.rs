//! The glyph before a channel's name.

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px};

use crate::kit::{IconName, icon};

/// What a channel row shows as its glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelGlyph {
    /// `#`.
    Text,
    /// A megaphone: an announcement channel.
    Announcement,
    /// A speech bubble: a forum.
    Forum,
    /// A speaker.
    Voice,
    /// A moon: the server moves idle people here.
    Afk,
    /// Two speech bubbles: a followed thread, drawn smaller and indented
    /// under its channel.
    Thread,
}

impl ChannelGlyph {
    /// The icon `size` wide, in the colour of the text around it.
    pub fn mark(self, size: f32) -> AnyElement {
        let name = match self {
            Self::Text => return div().child("#").into_any_element(),
            Self::Announcement => IconName::Megaphone,
            Self::Forum => IconName::MessageSquare,
            Self::Voice => IconName::Volume2,
            Self::Afk => IconName::Moon,
            Self::Thread => IconName::MessagesSquare,
        };
        icon(name).size(px(size)).into_any_element()
    }
}
