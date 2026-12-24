//! The running programs that "Add a game" offers, those that match the
//! filter. A long list is built only as far as it is in view.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::games::ListedProgram;
use owncord_ui::scroll_bar::{Bar, WithBar as _, barred_list};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};

use super::{Open, YourGames, named, note, small_path};

/// The height of the box.
const MAX_HEIGHT: f32 = 260.;
/// Less than a row is high.
const LEAST_ROW: f32 = 28.;

impl YourGames {
    /// The list, while it is open.
    pub(super) fn programs(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Open::Pick {
            programs,
            filter,
            drawn,
            scroll,
            ..
        }) = &self.open
        else {
            return None;
        };
        let Some(programs) = programs else {
            return Some(note(Text::new(Key::GameLooking), cx));
        };
        if programs.is_empty() {
            return Some(note(Text::new(Key::GameNoPrograms), cx));
        }
        let words = filter.value(cx).trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&words);
        let shown: Vec<usize> = (programs.iter().enumerate())
            .filter(|(_, p)| has(&p.name) || has(&p.path))
            .map(|(at, _)| at)
            .collect();
        if shown.is_empty() {
            drawn.none(scroll, cx);
            return Some(note(Text::new(Key::GameNoMatch), cx));
        }
        let fill = px(LEAST_ROW) * shown.len() >= px(MAX_HEIGHT);
        let t = *Theme::of(cx);
        let list = div()
            .id("game-programs")
            .border_1()
            .border_color(t.colors.border)
            .rounded(t.radius.sm);
        let in_view = drawn.in_view(fill, || shown.clone(), scroll, window, cx);
        let list = if let Some(rows) = in_view {
            let state = rows.list();
            let me = cx.weak_entity();
            let rows = rows.element(move |i, _, cx| {
                let row = me.update(cx, |me, cx| me.program(i, *shown.get(i)?, cx));
                let row = row.ok().flatten();
                div().w_full().children(row).into_any_element()
            });
            (list.h(px(MAX_HEIGHT)))
                .child(barred_list(rows, &state, Bar::List))
                .into_any_element()
        } else {
            let rows = shown.iter().enumerate();
            list.max_h(px(MAX_HEIGHT))
                .overflow_y_scroll()
                .children(rows.filter_map(|(i, at)| self.program(i, *at, cx)))
                .with_bar_of(scroll, Bar::List)
                .into_any_element()
        };
        Some(list)
    }

    /// Row `i` of the list: the program `at` of those that run.
    fn program(&self, i: usize, at: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let Some(Open::Pick {
            programs: Some(programs),
            ..
        }) = &self.open
        else {
            return None;
        };
        let program: &ListedProgram = programs.get(at)?;
        let me = cx.weak_entity();
        let id = SharedString::from(format!("game-program-{i}"));
        let of = program.clone();
        let pick = Button::user(
            id.clone(),
            ButtonKind::Secondary,
            UserText::new(program.name.clone()),
        )
        .small()
        .on_click(move |window, cx| {
            let program = of.clone();
            me.update(cx, |me, cx| me.name(program, window, cx)).ok();
        });
        let row = div()
            .px(px(8.))
            .py(px(4.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(named(id, pick).flex_none().max_w(px(220.)))
            .child(small_path(&program.path, cx));
        Some(row.into_any_element())
    }
}
