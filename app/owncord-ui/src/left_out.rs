//! The line that says how much of blocked people a list leaves out, with
//! Show (UI-190), and the word that acts on such a line, there and in the
//! chat (UI-85).

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use crate::kit::{IconName, icon};
use crate::{Key, Text, Theme, pressable};

/// What a list leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    /// Messages, said on a line under the list.
    Messages,
    /// A forum's posts, said the same way.
    Posts,
    /// Files, said in a few words in the header.
    Files,
}

/// Says that `count` are left out; `None` when none are. `on_show` brings
/// them back.
pub fn left_out(
    what: LeftOut,
    count: usize,
    on_show: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Option<AnyElement> {
    let text = says(what, count)?;
    let t = Theme::of(cx);
    let muted = t.colors.text_muted;
    let mark = (what != LeftOut::Files).then(|| {
        let mark = icon(IconName::Ban).flex_none().size(px(16.));
        mark.text_color(muted)
    });
    let show = word_button("left-out-show", Key::BlockedRunShow, cx)
        .debug_selector(|| "left-out-show".into())
        .on_click(move |_, window, cx| on_show(window, cx));
    Some(
        div()
            .debug_selector(|| "left-out".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.sm)
            .text_color(muted)
            .children(mark)
            .child(div().min_w_0().truncate().child(text))
            .child(show)
            .into_any_element(),
    )
}

fn says(what: LeftOut, count: usize) -> Option<SharedString> {
    let text = Text::new(match (what, count) {
        (_, 0) => return None,
        (LeftOut::Messages, 1) => Key::LeftOutMessage,
        (LeftOut::Messages, _) => Key::LeftOutMessages,
        (LeftOut::Posts, 1) => Key::LeftOutPost,
        (LeftOut::Posts, _) => Key::LeftOutPosts,
        (LeftOut::Files, _) => Key::LeftOutFiles,
    });
    Some(text.arg("count", count.to_string()).resolve())
}

/// A button that reads as a link in its line: Show, Hide.
pub fn word_button(id: impl Into<ElementId>, word: Key, cx: &App) -> Stateful<Div> {
    let t = Theme::of(cx);
    pressable(div().id(id), cx)
        .flex_none()
        .rounded(t.radius.sm)
        .cursor_pointer()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_link)
        .hover(|s| s.underline())
        .child(Text::new(word).resolve())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_counts_what_is_left_out() {
        let line = |what, count| says(what, count).map(|s| s.to_string());
        for what in [LeftOut::Messages, LeftOut::Posts, LeftOut::Files] {
            assert_eq!(line(what, 0), None);
        }
        let said = [
            line(LeftOut::Messages, 1),
            line(LeftOut::Messages, 3),
            line(LeftOut::Posts, 1),
            line(LeftOut::Posts, 3),
            line(LeftOut::Files, 1),
        ];
        assert_eq!(
            said.map(Option::unwrap),
            [
                "1 blocked message left out",
                "3 blocked messages left out",
                "1 blocked post left out",
                "3 blocked posts left out",
                "1 blocked"
            ]
        );
    }
}
