//! The category headings and the line under the grid, as the current
//! client's `emojiPickerDeck.ts`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use owncord_ui::components::key_chip;
use owncord_ui::{Key, Text, Theme, ThemeTokens};
use owncord_viewmodel::EmojiCatalog;

use super::{CELL, Grid, GridRow, Section, cell};
use crate::views::rich::NameIndex;

/// A category's name, with `count` at the right on the one on show.
pub(super) fn heading(section: Section, count: Option<String>, t: &ThemeTokens) -> AnyElement {
    div()
        .w_full()
        .h(px(CELL))
        .px(t.space.s1)
        .flex()
        .items_end()
        .justify_between()
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child(Text::new(section.key()).resolve().to_uppercase()),
        )
        .children(count)
        .into_any_element()
}

/// The emoji under the pointer or the arrows with its name, and what Shift
/// and Enter do.
pub(super) fn footer(
    emoji: Option<SharedString>,
    names: &NameIndex,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let name = emoji.as_ref().map(|e| match EmojiCatalog::get().find(e) {
        Some(entry) => SharedString::from(format!(":{}:", entry.name())),
        None => e.clone(),
    });
    let picture = emoji.map(|e| cell(&e, px(26.), names, scale, cx));
    div()
        .debug_selector(|| "emoji-preview".into())
        .flex_none()
        .min_h(px(46.))
        .px(px(10.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_t_1()
        .border_color(c.border)
        .bg(c.bg_secondary)
        .child(
            div()
                .flex_none()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(24.))
                .children(picture),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .when_some(name, |d, name| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(name),
                    )
                })
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(Key::EmojiAddSeveral).resolve()),
                ),
        )
        .child(
            key_chip(Text::new(Key::ComposerKeyEnter).resolve(), cx)
                .px(px(6.))
                .py(px(2.))
                .border_color(c.border_control)
                .text_color(c.text_muted),
        )
        .into_any_element()
}

impl Grid {
    /// The count a category's heading shows: how many for the viewer's own
    /// ones, else its place among the standard categories.
    pub(super) fn counter(&self, section: Section) -> String {
        let groups = self.rows.rows.iter().filter_map(|r| match r {
            GridRow::Heading(s @ Section::Group(_)) => Some(*s),
            _ => None,
        });
        if matches!(section, Section::Group(_)) {
            let (mut at, mut all) = (0, 0);
            for s in groups {
                all += 1;
                if s == section {
                    at = all;
                }
            }
            return format!("{at} / {all}");
        }
        let after = self.heading_row(section).map_or(0, |at| at + 1);
        let cells = self.rows.rows.iter().skip(after).map_while(|r| match r {
            GridRow::Cells(r) => Some(r.len()),
            GridRow::Heading(_) => None,
        });
        cells.sum::<usize>().to_string()
    }

    /// The category whose emoji stand at the top when row `top` does.
    pub(super) fn section_at(&self, top: usize) -> Option<Section> {
        (self.rows.rows.iter().take(top + 1).rev()).find_map(|r| match r {
            GridRow::Heading(s) => Some(*s),
            GridRow::Cells(_) => None,
        })
    }
}
