//! What a game's row turns into while its name is changed.

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, div, px};
use owncord_ui::{Key, Text, TextField, Theme};

use super::named;

pub(super) fn rename_form(field: &TextField, problem: Option<Key>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let problem = problem.map(|key| {
        let line = div().text_size(t.text.xs).text_color(c.text_danger);
        named("game-problem", line.child(Text::new(key).resolve()))
    });
    div()
        .py(px(8.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(named("game-rename", field.render("game-rename".into())))
        .children(problem)
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(Key::GameNameHint).resolve()),
        )
        .into_any_element()
}
