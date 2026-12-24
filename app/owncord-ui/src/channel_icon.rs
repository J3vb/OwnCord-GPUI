//! The icon of a channel, with a small lock on its lower corner when not
//! everyone sees the channel (UI-174).

use gpui::{
    App, Div, InteractiveElement as _, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};

use crate::components::ChannelGlyph;
use crate::kit::{IconName, icon, tooltip};
use crate::server_marks::Ground;
use crate::text::{Key, Text};
use crate::theme::Theme;

/// A channel's icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelIcon {
    /// The icon of its kind.
    pub glyph: ChannelGlyph,
    /// Not everyone sees the channel.
    pub private: bool,
}

impl From<ChannelGlyph> for ChannelIcon {
    fn from(glyph: ChannelGlyph) -> Self {
        Self {
            glyph,
            private: false,
        }
    }
}

impl ChannelIcon {
    /// The icon `size` wide on `ground`, in the colour of the text around it;
    /// a "#" is as large as that text.
    pub fn draw(self, size: f32, ground: &Ground, cx: &App) -> Stateful<Div> {
        div()
            .id("channel-icon")
            .flex_none()
            .relative()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(self.glyph.mark(size))
            .when(self.private, |d| {
                let ink = Theme::of(cx).colors.text_normal;
                d.tooltip(tooltip(Text::new(Key::ChannelPrivate).resolve()))
                    .child(
                        ground
                            .under(div())
                            .debug_selector(|| "channel-private".into())
                            .absolute()
                            .right(px(size * -0.3))
                            .bottom(px(size * -0.35))
                            .size(px(size * 0.78))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(ink)
                            .child(icon(IconName::Lock).size(px(size * 0.62))),
                    )
            })
    }
}
