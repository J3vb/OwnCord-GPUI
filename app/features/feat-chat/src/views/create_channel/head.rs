//! The top of the dialog that makes a channel: its title bar, the card of
//! each type, and what stands at the name and the topic.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelKind;
use owncord_ui::components::ChannelGlyph;
use owncord_ui::kit::{Button, IconName};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, Text, Theme};

use super::{CreateChannel, MAX_TOPIC_CHARS, TYPES};
use crate::views::channel_fields::label;

/// "NEW CHANNEL / Create channel", where it lands, and the ways out.
pub(super) fn head(
    t: &ThemeTokens,
    place: SharedString,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    let c = t.colors;
    let chip = |text: SharedString| {
        div()
            .px(t.space.s2)
            .py(px(1.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_control)
            .text_size(t.text.sm)
            .child(text)
    };
    let eyebrow = Text::new(Key::ChannelNewEyebrow).resolve().to_uppercase();
    let place = Text::new(Key::ChannelCreateIn).arg("group", place.to_string());
    let x = Text::new(Key::AccountSecurityClose);
    div()
        .min_h(px(42.))
        .pl(px(14.))
        .pr(t.space.s2)
        .flex()
        .items_center()
        .gap(px(10.))
        .border_b_1()
        .border_color(c.border)
        .rounded_t(t.radius.sm)
        .bg(c.bg_secondary)
        .text_color(c.text_muted)
        .child(
            div()
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .child(eyebrow),
        )
        .child("/")
        .child(
            div()
                .text_size(t.text.md)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(Text::new(Key::ChannelCreate).resolve()),
        )
        .child(
            chip(place.resolve())
                .min_w_0()
                .truncate()
                .text_color(c.text_normal),
        )
        .child(div().flex_1())
        .child(chip("Esc".into()))
        .child(
            Button::icon("create-channel-close", IconName::X, x)
                .small()
                .on_click(close),
        )
}

/// The icon of `kind`, before the name.
pub(super) fn lead(t: &ThemeTokens, kind: ChannelKind) -> gpui::Div {
    let glyph = TYPES.iter().find(|row| row.0 == kind);
    div()
        .text_color(t.colors.text_muted)
        .child(glyph.map_or(ChannelGlyph::Text, |row| row.1).mark(16.))
}

/// The topic's label, which says that it may stay empty, and how far over its
/// limit the topic is.
pub(super) fn topic_label(t: &ThemeTokens, used: usize) -> gpui::Div {
    let optional = div()
        .flex_1()
        .ml(t.space.s1)
        .font_weight(FontWeight::NORMAL)
        .child(Text::new(Key::ChannelOptional).resolve());
    let over = (used > MAX_TOPIC_CHARS).then(|| {
        div()
            .text_color(t.colors.text_danger)
            .child(format!("{used}/{MAX_TOPIC_CHARS}"))
    });
    label(t, Key::ChannelTopic, None)
        .justify_start()
        .child(optional)
        .children(over)
}

/// The dot of a card: filled on the picked one.
fn radio(t: &ThemeTokens, on: bool) -> gpui::Div {
    let c = t.colors;
    div()
        .flex_none()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.pill)
        .border_2()
        .border_color(if on { c.accent } else { c.border_control })
        .when(on, |d| {
            d.child(div().size(px(8.)).rounded(t.radius.pill).bg(c.accent))
        })
}

impl CreateChannel {
    /// The cards that say what each type is for.
    pub(super) fn types(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let ring = owncord_ui::focus_ring(cx);
        let forums = self.models.read(cx).policies(self.session).forums;
        let shown = (TYPES.iter().zip(&self.cards))
            .filter(|((kind, ..), _)| forums || *kind != ChannelKind::Forum);
        let cards = shown.map(|((kind, glyph, label, hint, id), focus)| {
            let (kind, on) = (*kind, *kind == self.kind);
            let id = format!("channel-type-{id}");
            let selector = id.clone();
            let ring = ring.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || selector)
                .track_focus(focus)
                .w(px(226.))
                .flex_grow_1()
                .min_h(px(64.))
                .px(t.space.s3)
                .py(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s3)
                .rounded(t.radius.md)
                .border_1()
                .border_color(if on { c.accent } else { c.border_control })
                .focus_visible(move |s| s.shadow(ring.clone()))
                .cursor_pointer()
                .when(on, |d| d.bg(c.accent.opacity(0.12)))
                .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                .on_click(cx.listener(move |this, _, window, cx| this.pick(kind, window, cx)))
                .child(
                    div()
                        .w(px(20.))
                        .flex()
                        .justify_center()
                        .text_size(t.text.lg)
                        .text_color(if on { c.accent_text } else { c.text_muted })
                        .child(glyph.mark(16.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(t.text.md)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.header_primary)
                                .child(Text::new(*label).resolve()),
                        )
                        .child(
                            div()
                                .text_size(t.text.sm)
                                .text_color(c.text_muted)
                                .child(Text::new(*hint).resolve()),
                        ),
                )
                .child(radio(&t, on))
        });
        div()
            .flex()
            .flex_wrap()
            .gap(t.space.s2)
            .children(cards.collect::<Vec<_>>())
            .into_any_element()
    }
}
