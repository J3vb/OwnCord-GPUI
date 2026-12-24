//! The buttons over the grid that jump to a category.

use gpui::{
    ClickEvent, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_ui::kit::{icon, tooltip};
use owncord_ui::{Text, Theme};
use owncord_viewmodel::EmojiCatalog;

use super::{GridRow, ReactionPicker, Section};
use crate::views::rich::NameIndex;

impl ReactionPicker {
    pub(super) fn category_bar(
        &self,
        names: &NameIndex,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let has_recent = !self.recent(names, cx).is_empty();
        let has_server = !self.server(names).is_empty();
        let sections = has_recent
            .then_some(Section::Recent)
            .into_iter()
            .chain(has_server.then_some(Section::Server))
            .chain(EmojiCatalog::get().groups().map(|(g, _)| Section::Group(g)));
        self.bar.begin();
        let sections: Vec<_> = sections
            .map(|s| {
                let name = Text::new(s.key()).resolve();
                let id = ElementId::Name(format!("emoji-cat-{}", s.id()).into());
                (self.bar.row(id.clone(), cx))
                    .on(div().id(id), cx)
                    .debug_selector(move || format!("emoji-cat-{}", s.id()))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .text_color(c.text_muted)
                    .hover(move |d| d.bg(c.bg_hover).text_color(c.text_normal))
                    .tooltip(tooltip(name))
                    .child(icon(s.icon()).size(px(18.)))
                    .on_click(cx.listener(move |this, ev, window, cx| {
                        let with_key = matches!(ev, ClickEvent::Keyboard(_));
                        this.jump(s, with_key, window, cx);
                    }))
            })
            .collect();
        self.bar.end(None);
        div()
            .flex()
            .gap(px(2.))
            .px(t.space.s2)
            .py(t.space.s1)
            .border_b_1()
            .border_color(c.border)
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.bar.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(sections)
    }

    /// A category button: back to the whole set, at that heading. From the
    /// keyboard the arrows go on from the first emoji under it.
    fn jump(
        &mut self,
        section: Section,
        with_key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search.value(cx).is_empty() {
            // Clearing the field rebuilds the grid through its change event.
            self.search.set_value("", window, cx);
            self.rebuild(true, cx);
        }
        if let Some(row) = self.grid.heading_row(section) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
            if let Some(GridRow::Cells(first)) =
                self.grid.rows.rows.get(row + 1).filter(|_| with_key)
            {
                self.active = Some(first.start);
                self.hovered = None;
                self.search.focus(window, cx);
            }
        }
        cx.notify();
    }
}
