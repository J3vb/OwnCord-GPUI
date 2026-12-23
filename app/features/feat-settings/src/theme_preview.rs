//! A small picture of the app, drawn with a theme that is not in use.

use std::sync::Arc;

use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, RenderImage, Styled as _, div, px,
};
use owncord_ui::backdrop::backdrop;
use owncord_ui::{Key, Text, Theme, ThemeTokens};

/// The two people of the sample chat, each with a role colour.
const PEOPLE: [(&str, &str, u32); 2] =
    [("Mira", "18:02", 0xe0_6c8a), ("Jonas", "18:03", 0x2a_9d8f)];

/// The channel list, two messages, the message box and a button in `of`,
/// with `picture` and how much lies over it behind the messages.
pub(crate) fn sample(
    of: &ThemeTokens,
    picture: Option<(Arc<RenderImage>, u8)>,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = of.colors;
    let small = t.text.xs;
    let channel = |key, open: bool| {
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(3.))
            .text_color(if open {
                c.interactive_active
            } else {
                c.text_muted
            })
            .bg(if open { c.bg_active } else { c.bg_secondary })
            .child(Text::new(key).resolve())
    };
    let message = |i: usize, text: gpui::Div| {
        let (name, time, color) = PEOPLE[i];
        let role = Hsla::from(gpui::rgb(color));
        // As the chat does: a role colour that does not read is dropped.
        let shown = if c.reads_on_chat(role) {
            role
        } else {
            c.text_normal
        };
        div()
            .flex()
            .gap(px(8.))
            .child(div().flex_none().size(px(26.)).rounded_full().bg(role))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(shown)
                                    .child(name),
                            )
                            .child(div().text_color(c.text_muted).child(time)),
                    )
                    .child(text.text_color(c.text_normal)),
            )
    };
    let link = Text::new(Key::ThemeSampleLink).resolve();
    div()
        .debug_selector(|| "own-theme-preview".into())
        .rounded(t.radius.sm)
        .border_1()
        .border_color(t.colors.border)
        .overflow_hidden()
        .text_size(small)
        .bg(c.bg_tertiary)
        .child(
            div()
                .px(px(8.))
                .py(px(3.))
                .text_color(c.text_muted)
                .child(Text::new(Key::ThemeSampleServer).resolve()),
        )
        .child(
            div()
                .flex()
                .child(
                    div()
                        .w(px(120.))
                        .flex_none()
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .bg(c.bg_secondary)
                        .child(channel(Key::ThemeSampleChannel, true))
                        .child(channel(Key::ThemeSampleGames, false))
                        .child(channel(Key::ThemeSamplePhotos, false)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .relative()
                        .bg(c.bg_primary)
                        .children(
                            picture.map(|(image, dim)| backdrop(image, dim, c.bg_primary, px(0.))),
                        )
                        .child(message(
                            0,
                            div().child(Text::new(Key::AppearanceSampleOne).resolve()),
                        ))
                        .child(message(
                            1,
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(Text::new(Key::ThemeSampleReply).resolve())
                                .child(div().text_color(c.text_link).child(link)),
                        ))
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(px(4.))
                                        .bg(c.bg_input)
                                        .text_color(c.text_muted)
                                        .child(Text::new(Key::ThemeSampleBox).resolve()),
                                )
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(4.))
                                        .bg(c.accent)
                                        .text_color(c.on_accent)
                                        .child(Text::new(Key::ThemeSampleButton).resolve()),
                                ),
                        ),
                ),
        )
        .into_any_element()
}
