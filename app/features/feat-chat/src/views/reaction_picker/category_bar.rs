//! The rail of buttons left of the grid that jump to a category.

use std::sync::Arc;

use gpui::{
    ClickEvent, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Text, Theme};
use owncord_viewmodel::EmojiCatalog;

use super::{CELL, GridRow, ReactionPicker, Section, cell};
use crate::views::rich::NameIndex;

/// The width of the category rail.
const RAIL: f32 = 40.;

impl ReactionPicker {
    /// The category at the top of the grid; a jump that is still on its way
    /// counts already.
    pub(super) fn current_section(&self) -> Option<Section> {
        let state = self.scroll.0.borrow();
        let top = state.deferred_scroll_to_item.as_ref().map_or_else(
            || {
                let down = -f32::from(state.base_handle.offset().y);
                (down / CELL).max(0.) as usize
            },
            |jump| jump.item_index,
        );
        self.grid.section_at(top)
    }

    pub(super) fn category_bar(
        &self,
        names: &NameIndex,
        current: Option<Section>,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let has_recent = !self.recent(names, cx).is_empty();
        let first = self.server(names).first().cloned();
        let has_server = first.is_some();
        let sections = has_recent
            .then_some(Section::Recent)
            .into_iter()
            .chain(has_server.then_some(Section::Server))
            .chain(EmojiCatalog::get().groups().map(|(g, _)| Section::Group(g)));
        self.bar.begin();
        let sections: Vec<_> = sections
            .map(|s| {
                let name = Text::new(s.key()).resolve();
                let on = current == Some(s);
                let id = ElementId::Name(format!("emoji-cat-{}", s.id()).into());
                let glyph = match (s, &first) {
                    (Section::Server, Some(first)) => SharedString::from(Arc::clone(first)),
                    _ => s.glyph().into(),
                };
                let picture = cell(&glyph, px(20.), names, scale, cx);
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
                    // The bar at the rail's edge marks the one on show.
                    .relative()
                    .when(on, |d| {
                        d.bg(c.bg_active).text_color(c.text_normal).child(
                            div()
                                .absolute()
                                .left(px(-4.))
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .bg(c.accent),
                        )
                    })
                    .text_size(px(18.))
                    .child(picture)
                    .on_click(cx.listener(move |this, ev, window, cx| {
                        let with_key = matches!(ev, ClickEvent::Keyboard(_));
                        this.jump(s, with_key, window, cx);
                    }))
            })
            .collect();
        self.bar.end(None);
        div()
            .id("emoji-rail")
            .flex_none()
            .w(px(RAIL))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.))
            .py(px(6.))
            .border_r_1()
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
