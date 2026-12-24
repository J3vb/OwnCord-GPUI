//! What stands beside and under the names in the channel list (UI-182).

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use super::{ChannelRowView, VoiceParticipantRow};
use crate::kit::{IconName, icon};
use crate::{ThemeTokens, UserText};

impl ChannelRowView {
    /// Something small right behind the name.
    #[must_use]
    pub fn after_name(mut self, e: AnyElement) -> Self {
        self.after_name = Some(e);
        self
    }
}

impl VoiceParticipantRow {
    /// A small line under the name.
    #[must_use]
    pub fn line(mut self, glyph: IconName, text: UserText) -> Self {
        self.line = Some((glyph, text.0));
        self
    }

    /// Adds something at the far right, after the icons.
    #[must_use]
    pub fn end(mut self, end: AnyElement) -> Self {
        self.end.push(end);
        self
    }
}

/// A channel's name, with `after` right behind it.
pub(super) fn channel_name(
    name: SharedString,
    after: Option<AnyElement>,
    t: &ThemeTokens,
) -> impl IntoElement + use<> {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(div().min_w_0().truncate().child(name))
        .children(after)
}

/// Somebody's name, with a small `line` under it: what they play or listen to.
pub(super) fn person_name(
    name: SharedString,
    line: Option<(IconName, SharedString)>,
    t: &ThemeTokens,
) -> impl IntoElement + use<> {
    let line = line.map(|(glyph, text)| {
        div()
            .debug_selector(|| "participant-line".into())
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(icon(glyph).size(px(12.)).flex_none())
            .child(div().min_w_0().truncate().child(text))
    });
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().child(name))
        .children(line)
}
