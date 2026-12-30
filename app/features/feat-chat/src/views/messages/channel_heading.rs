//! The channel's name, lock and topic in the main pane's header.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px, relative,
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
        icon.draw(18., &Ground::new(c.bg_primary), cx)
            .text_color(c.text_micro)
            .text_size(px(22.))
            .font_weight(FontWeight::SEMIBOLD)
            // The lock stands over its corner.
            .when(icon.private, |d| d.mr(px(3.)))
            .into_any_element(),
        div()
            .id("main-title")
            .debug_selector(|| "main-title".into())
            .min_w_0()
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
                .ml(px(6.))
                .text_color(c.text_muted)
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::VoicePasswordProtected).resolve(),
                ))
                .child(owncord_ui::kit::icon(owncord_ui::kit::IconName::Lock).size(px(14.)))
                .into_any_element(),
        );
    }
    // The topic gives way first; its room stays without one, so the tools
    // stand at the end.
    let name = div()
        .min_w_0()
        .max_w(relative(0.7))
        .flex()
        .items_center()
        .children(parts);
    let line = topic.is_some().then(|| {
        let line = div().flex_none().w(px(1.)).h(px(24.)).bg(c.border);
        line.into_any_element()
    });
    let topic = match topic {
        Some(topic) => div()
            .id("channel-topic")
            .debug_selector(|| "channel-topic".into())
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .tooltip(owncord_ui::kit::tooltip(topic.clone()))
            .child(topic)
            .into_any_element(),
        None => div().flex_1().into_any_element(),
    };
    [Some(name.into_any_element()), line, Some(topic)]
        .into_iter()
        .flatten()
        .collect()
}
