//! The channel list with the new channel in place. The dialog is drawn again
//! for each key, so the rows are built only while they are in view.

use std::sync::Arc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    div, px,
};
use owncord_client::types::{ChannelId, ChannelRow};
use owncord_ui::components::{ChannelRowView, in_group};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::{ChannelGroup, GroupKey};

use super::{CreateChannel, draft_row, group_header};
use crate::views::channel_fields::label;
use crate::views::panels::glyph;

/// What makes a row the same one.
#[derive(PartialEq, Eq, Hash)]
pub(super) enum RowId {
    Header(GroupKey),
    Channel(ChannelId),
    New,
}

enum Line {
    /// The header of a group, by its place.
    Header(usize),
    Channel(Arc<ChannelRow>),
    New,
}

/// The rows of `groups`, with the new channel at (group, place) `new`.
fn lines(groups: &[ChannelGroup], new: (usize, usize)) -> Vec<Line> {
    let mut lines = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        if group_header(group).is_some() {
            lines.push(Line::Header(g));
        }
        let first = lines.len();
        let channels = group.channels.iter();
        lines.extend(channels.map(|c| Line::Channel(Arc::clone(c))));
        if g == new.0 {
            lines.insert((first + new.1).min(lines.len()), Line::New);
        }
    }
    lines
}

impl CreateChannel {
    /// The channel list with the new row in place.
    pub(super) fn preview(
        &self,
        groups: Vec<ChannelGroup>,
        new: (usize, usize),
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let draft = self.draft(cx);
        let lines = lines(&groups, new);
        let ids = lines.iter().filter_map(|line| {
            Some(match line {
                Line::Header(g) => RowId::Header(groups.get(*g)?.key.clone()),
                Line::Channel(c) => RowId::Channel(c.id),
                Line::New => RowId::New,
            })
        });
        self.rows.sync(ids.collect());
        let line_color = t.colors.border_strong;
        let rows = self.rows.element(move |ix, _, cx| {
            let row = lines.get(ix).and_then(|line| match line {
                Line::Header(g) => {
                    let header = group_header(groups.get(*g)?)?;
                    Some(header.into_any_element())
                }
                Line::Channel(c) => {
                    let id = ("preview-channel", c.id.get().unsigned_abs());
                    let name = UserText::new(c.name.to_string());
                    let ground = Theme::of(cx).colors.bg_primary;
                    let row = ChannelRowView::new(id, name, glyph(c)).ground(ground);
                    let id = c.id;
                    let row = div()
                        .debug_selector(move || format!("preview-channel-{id}"))
                        .child(row);
                    Some(in_group(row.into_any_element(), line_color).into_any_element())
                }
                Line::New => Some(draft_row(&draft, cx)),
            });
            div().w_full().children(row).into_any_element()
        });
        div()
            .debug_selector(|| "channel-preview".into())
            .w(px(236.))
            .flex_none()
            .py(t.space.s4)
            .px(t.space.s2)
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .px(t.space.s2)
                    .child(label(&t, Key::ChannelPreview, None)),
            )
            .child(
                div()
                    .h(px(300.))
                    .child(barred_list(rows, &self.rows.list(), Bar::List)),
            )
            .child(
                div()
                    .p(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::ChannelPreviewLands).resolve()),
            )
            .child(
                div()
                    .mt_auto()
                    .mx(t.space.s2)
                    .pt(t.space.s2)
                    .border_t_1()
                    .border_color(t.colors.border)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::ChannelSlowLater).resolve()),
            )
            .into_any_element()
    }
}
