//! The GIF picked for the message, over the box.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, over_picture, pressable, pressable_on};

use super::{MessageBox, OpenGifs};
use crate::views::gif_thumb::thumb;

/// The picked GIF above the composer: a click opens the picker to change
/// it, the cross takes it out.
pub(super) fn gif_chip(
    of: &MessageBox,
    window: &mut Window,
    cx: &mut Context<MessageBox>,
) -> Option<AnyElement> {
    let gif = of.gif.as_ref()?;
    let (session, _) = of.at?;
    let key = of.models.read(cx).server_key(session, cx).cloned()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let (w, h) = (120., 90.);
    let picture = thumb(session, &key, &gif.preview, (w, h), "gif-chip", window, cx);
    let change = of.composer.clone();
    let tag = over_picture(div(), cx)
        .absolute()
        .left(px(6.))
        .bottom(px(6.))
        .px(px(5.))
        .rounded(t.radius.sm)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .child(Text::new(Key::ComposerGif).resolve());
    let remove = pressable_on(div().id("gif-chip-remove"), c.on_fill)
        .debug_selector(|| "gif-chip-remove".into())
        .absolute()
        .top(px(-8.))
        .right(px(-8.))
        .size(px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(c.danger_fill)
        .hover(move |s| s.bg(c.danger_fill_hover))
        .text_color(c.on_fill)
        .cursor_pointer()
        .tooltip(tooltip(Text::new(Key::ComposerGifRemove).resolve()))
        .on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.set_gif(None, cx);
            this.composer.focus(window, cx);
        }))
        .child(icon(IconName::X).size(px(12.)));
    let chip = pressable(div().id("gif-chip"), cx)
        .debug_selector(|| "gif-chip".into())
        .relative()
        .rounded(t.radius.md)
        .w(px(w))
        .h(px(h))
        .cursor_pointer()
        .tooltip(tooltip(Text::new(Key::ComposerGifChange).resolve()))
        .on_click(move |_, window, cx| {
            change.focus(window, cx);
            window.dispatch_action(Box::new(OpenGifs), cx);
        })
        .child(
            div()
                .size_full()
                .rounded(t.radius.md)
                .overflow_hidden()
                .child(picture),
        )
        .child(tag)
        .child(remove);
    Some(
        div()
            .px(t.space.s3)
            .pt(t.space.s3)
            .pb(t.space.s2)
            .rounded_t(t.radius.md)
            .border_1()
            .border_b_0()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(chip)
            .into_any_element(),
    )
}
