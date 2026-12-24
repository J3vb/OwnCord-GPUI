//! The channel's name, lock and topic in the main pane's header.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_ui::{ChannelIcon, Ground, Key, Text, Theme};

/// "#" or the icon of its kind, a channel's name, the lock of a voice channel
/// that asks for a password (`locked`) and its topic.
pub(super) fn channel_heading(
    name: SharedString,
    topic: Option<SharedString>,
    (icon, locked): (ChannelIcon, bool),
    cx: &App,
) -> Vec<AnyElement> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let mut parts = vec![
        icon.draw(20., &Ground::new(c.bg_primary), cx)
            .text_color(c.channel_icon)
            .text_size(t.text.xl)
            .into_any_element(),
        div()
            .id("main-title")
            .debug_selector(|| "main-title".into())
            // The topic gives way first.
            .flex_none()
            .max_w(relative(if topic.is_some() { 0.6 } else { 0.9 }))
            .truncate()
            .font_weight(FontWeight::BOLD)
            .text_size(t.text.lg)
            .text_color(c.header_primary)
            .tooltip(owncord_ui::kit::tooltip(name.clone()))
            .child(name)
            .into_any_element(),
    ];
    if locked {
        parts.push(
            div()
                .id("main-locked")
                .debug_selector(|| "main-locked".into())
                .flex_none()
                .text_color(c.text_muted)
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::VoicePasswordProtected).resolve(),
                ))
                .child(owncord_ui::kit::icon(owncord_ui::kit::IconName::Lock).size(px(14.)))
                .into_any_element(),
        );
    }
    if let Some(topic) = topic {
        parts.push(
            div()
                .w(px(1.))
                .h(px(24.))
                .mx(t.space.s2)
                .bg(c.border)
                .into_any_element(),
        );
        parts.push(
            div()
                .id("channel-topic")
                .debug_selector(|| "channel-topic".into())
                .truncate()
                .text_size(t.text.md)
                .text_color(c.text_muted)
                .tooltip(owncord_ui::kit::tooltip(topic.clone()))
                .child(topic)
                .into_any_element(),
        );
    }
    parts
}
