//! What a conversation shows over its messages: the unread bar and the ways
//! down.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, time_text};
use owncord_viewmodel::UnreadBar;

use super::Conversation;

/// The server caps an unread count here; it shows as "99+".
const COUNT_CAP: u32 = 100;

fn count_text(count: u32) -> String {
    if count >= COUNT_CAP {
        "99+".into()
    } else {
        count.to_string()
    }
}

impl Conversation {
    pub(super) fn bar_label(&self, bar: UnreadBar, cx: &App) -> SharedString {
        let count = count_text(bar.count);
        let Some(since) = bar.since else {
            return Text::new(Key::UnreadMany).arg("count", count).resolve();
        };
        let today = self.parts.today.get();
        let times = self.parts.models.read(cx).times.read(cx);
        // The clock alone reads best for today.
        let time = if since.date() == today {
            times.clock(since).into()
        } else {
            time_text(times.time_label(since, today))
        };
        let key = if bar.count == 1 {
            Key::UnreadSinceOne
        } else {
            Key::UnreadSince
        };
        Text::new(key)
            .arg("count", count)
            .arg("time", time)
            .resolve()
    }

    pub(super) fn unread_bar(&self, bar: UnreadBar, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .debug_selector(|| "unread-bar".into())
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s1)
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s2)
            .bg(t.colors.accent)
            .text_color(t.colors.on_accent)
            .text_size(t.text.sm)
            .child(div().min_w_0().truncate().child(self.bar_label(bar, cx)))
            .child(
                owncord_ui::pressable_on(div().id("unread-mark-read"), t.colors.on_accent)
                    .debug_selector(|| "unread-mark-read".into())
                    .flex_none()
                    .cursor_pointer()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new(Key::UnreadMarkRead).resolve())
                    .on_click(cx.listener(|this, _, _, cx| this.mark_read(cx))),
            )
            .into_any_element()
    }

    pub(super) fn newest_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let below = self.visit.below();
        // Red when one of them mentions the viewer.
        let (fill, text, name) = if self.mentioned_below(cx) {
            (c.danger_fill, c.on_fill, "to-newest-mentions")
        } else {
            (c.accent, c.on_accent, "to-newest-count")
        };
        owncord_ui::pressable(div().id("to-newest"), cx)
            .debug_selector(|| "to-newest".into())
            .absolute()
            .bottom(t.space.s2)
            .right(t.space.s4)
            .size(px(40.))
            .rounded_full()
            .bg(c.bg_tertiary)
            .text_color(c.text_muted)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .tooltip(tooltip(Text::new(Key::ToNewest).resolve()))
            .on_click(cx.listener(|this, _, _, cx| this.show_newest(cx)))
            .child(owncord_ui::edge(c.border, px(20.)))
            .child(icon(IconName::ArrowDown).size(px(18.)))
            .when(below > 0, |d| {
                d.child(
                    div()
                        .debug_selector(move || name.into())
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .min_w(px(18.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded_full()
                        .bg(fill)
                        .text_color(text)
                        .text_size(t.text.xxs)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(count_text(below)),
                )
            })
            .into_any_element()
    }

    pub(super) fn present_pill(cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .absolute()
            .bottom(t.space.s2)
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                owncord_ui::pressable_on(div().id("jump-present"), c.on_accent)
                    .debug_selector(|| "jump-present".into())
                    .px(px(14.))
                    .py(px(6.))
                    .rounded_full()
                    .bg(c.accent)
                    .hover(move |s| s.bg(c.accent_hover))
                    .text_color(c.on_accent)
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .gap(t.space.s1)
                    .cursor_pointer()
                    .occlude()
                    .child(Text::new(Key::JumpToPresent).resolve())
                    .child(icon(IconName::ArrowDown).size(px(14.)))
                    .on_click(cx.listener(|this, _, _, cx| this.show_newest(cx))),
            )
            .into_any_element()
    }
}
