//! The DM dock's elements: a tab, the "+N" button and its menu, the Direct
//! button and the Direct panel (UI-12). Layout and data are in `super::dm_data`;
//! the dock's state and actions in `super::direct`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, canvas,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::ChannelId;
use owncord_ui::components::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};

use super::direct::DirectDock;
use super::dm_data::{
    ChatLine, DIRECT_W, MORE_MENU_W, MORE_W, PANEL_H, PANEL_W, TAB_W, more_right,
};

/// The pill of an unread count; "99+" over 99. Red for mentions.
pub(super) fn count_pill(count: u32, mention: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .min_w(px(18.))
        .h(px(18.))
        .px(px(5.))
        .rounded_full()
        .bg(if mention {
            t.colors.red
        } else {
            t.colors.accent
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(if mention {
            t.colors.on_fill
        } else {
            t.colors.on_accent
        })
        .child(if count > 99 {
            Text::new(Key::CountOver99).resolve()
        } else {
            SharedString::from(count.to_string())
        })
}

impl DirectDock {
    pub(super) fn tab(
        &self,
        ix: usize,
        line: &ChatLine,
        shown: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let group = SharedString::from(format!("dm-tab-{ix}"));
        div()
            .id(("dm-tab", ix))
            .group(group.clone())
            .debug_selector(move || format!("dm-tab-{ix}"))
            .relative()
            .flex_none()
            .w(px(TAB_W))
            .h_full()
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.click_tab(id, cx)))
            .child(
                Avatar::new(line.avatar_name.clone(), px(28.)).status(line.status, c.bg_secondary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(line.title.clone()),
                    )
                    .child(sub_line(line, cx)),
            )
            .when(line.count > 0, |d| {
                d.child(count_pill(line.count, line.mentions > 0, cx))
            })
            .when(shown, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("dm-tab-shown-{ix}"))
                        .absolute()
                        .left(t.space.s2)
                        .right(t.space.s2)
                        .bottom_0()
                        .h(px(2.))
                        .bg(c.accent),
                )
            })
            .child(
                div()
                    .id(("dm-tab-close", ix))
                    .debug_selector(move || format!("dm-tab-close-{ix}"))
                    .absolute()
                    .top(px(-6.))
                    .right(px(-6.))
                    .size(px(18.))
                    .rounded_full()
                    .bg(c.bg_active)
                    .border_1()
                    .border_color(c.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(c.text_normal)
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover(group, |s| s.opacity(1.))
                    .tooltip(owncord_ui::kit::tooltip(
                        Text::new(Key::DmCloseTab).resolve(),
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_tab(id, cx);
                    }))
                    .child(icon(IconName::X).size(px(10.))),
            )
            .into_any_element()
    }

    /// The "+N" button and, when open, its menu.
    pub(super) fn more(&self, hidden: &[ChatLine], cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let any_unread = hidden.iter().any(|l| l.count > 0);
        let bounds = Rc::clone(&self.more_bounds);
        div()
            .id("dm-tabs-more")
            .debug_selector(|| "dm-tabs-more".into())
            .relative()
            .flex_none()
            .w(px(MORE_W))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .text_size(t.text.md)
            .text_color(c.text_normal)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .tooltip(owncord_ui::kit::tooltip(
                Text::new(Key::DmHiddenTabs).resolve(),
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.more_open = !this.more_open;
                if this.more_open {
                    this.nav_update(cx, |n| {
                        let was = n.direct_open();
                        if was {
                            n.toggle_direct();
                        }
                        was
                    });
                }
                cx.notify();
            }))
            .child(probe(bounds))
            .child(
                Text::new(Key::TabsMore)
                    .arg("count", hidden.len().to_string())
                    .resolve(),
            )
            .when(any_unread, |d| {
                d.child(
                    div()
                        .debug_selector(|| "dm-tabs-more-dot".into())
                        .absolute()
                        .top(px(-3.))
                        .right(px(-3.))
                        .size(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(c.bg_tertiary)
                        .bg(c.red),
                )
            })
            .into_any_element()
    }

    pub(super) fn more_menu(
        &self,
        hidden: &[ChatLine],
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let ids: Vec<ChannelId> = hidden.iter().map(|l| l.id).collect();
        let rows = hidden.iter().enumerate().map(|(i, line)| {
            let id = line.id;
            let group = SharedString::from(format!("dm-more-row-{i}"));
            div()
                .id(("dm-more-row", i))
                .group(group.clone())
                .debug_selector(move || format!("dm-more-row-{i}"))
                .flex_none()
                .h(px(48.))
                .px(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.sm)
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_hidden(id, cx)))
                .child(
                    Avatar::new(line.avatar_name.clone(), px(28.))
                        .status(line.status, c.bg_secondary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(t.text.sm)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.header_primary)
                                .child(line.title.clone()),
                        )
                        .child(sub_line(line, cx)),
                )
                .when(line.count > 0, |d| {
                    d.child(count_pill(line.count, line.mentions > 0, cx))
                })
                .child(
                    div()
                        .id(("dm-more-close", i))
                        .debug_selector(move || format!("dm-more-close-{i}"))
                        .flex_none()
                        .size(px(20.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(c.text_muted)
                        .hover(move |s| s.bg(c.bg_active).text_color(c.text_normal))
                        .tooltip(owncord_ui::kit::tooltip(
                            Text::new(Key::DmCloseTab).resolve(),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(id, cx);
                        }))
                        .child(icon(IconName::X).size(px(12.))),
                )
        });
        div()
            .id("dm-more-menu")
            .debug_selector(|| "dm-more-menu".into())
            .occlude()
            .absolute()
            .bottom(bottom)
            .right(px(more_right()))
            .w(px(MORE_MENU_W))
            .p(t.space.s2)
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, ev, _, cx| this.press_outside_more(ev, cx)))
            .child(
                div()
                    .id("dm-more-list")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .child(div().h(px(1.)).my(t.space.s1).bg(c.border))
            .child(
                div()
                    .id("dm-more-close-all")
                    .debug_selector(|| "dm-more-close-all".into())
                    .h(px(32.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .rounded(t.radius.sm)
                    .text_size(t.text.sm)
                    .text_color(c.text_danger)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.close_hidden(&ids, cx)))
                    .child(Text::new(Key::DmCloseThese).resolve()),
            )
            .into_any_element()
    }

    pub(super) fn direct_button(
        &self,
        open: bool,
        any_unread: bool,
        mentions: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let bounds = Rc::clone(&self.direct_bounds);
        div()
            .id("direct-button")
            .debug_selector(|| "direct-button".into())
            .relative()
            .flex_none()
            .w(px(DIRECT_W))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .rounded(t.radius.lg)
            .bg(if open { c.bg_active } else { c.bg_secondary })
            .border_1()
            .border_color(c.border)
            .text_size(t.text.md)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.header_primary)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_direct(cx)))
            .child(probe(bounds))
            .child(icon(IconName::MessageSquare).size(px(16.)))
            .child(Text::new(Key::Direct).resolve())
            .when(mentions > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "direct-badge".into())
                        .absolute()
                        .top(px(-6.))
                        .right(px(-6.))
                        .child(count_pill(mentions, true, cx)),
                )
            })
            .when(mentions == 0 && any_unread, |d| {
                d.child(
                    div()
                        .debug_selector(|| "direct-dot".into())
                        .absolute()
                        .top(px(-3.))
                        .right(px(-3.))
                        .size(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(c.bg_tertiary)
                        .bg(c.red),
                )
            })
            .into_any_element()
    }

    /// The Direct panel: the session's chats, most recent first.
    pub(super) fn panel(
        &self,
        lines: &[ChatLine],
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let rows = lines.iter().enumerate().map(|(i, line)| {
            let id = line.id;
            div()
                .id(("direct-row", i))
                .debug_selector(move || format!("direct-row-{i}"))
                .flex_none()
                .h(px(56.))
                .px(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s3)
                .rounded(t.radius.sm)
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_chat(id, Self::narrow(window), cx);
                }))
                .child(
                    Avatar::new(line.avatar_name.clone(), px(36.))
                        .status(line.status, c.bg_secondary),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.space.s2)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(t.text.md)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c.header_primary)
                                        .child(line.title.clone()),
                                )
                                .when_some(line.time.clone(), |d, time| {
                                    d.child(
                                        div()
                                            .flex_none()
                                            .text_size(t.text.xs)
                                            .text_color(c.text_muted)
                                            .child(time),
                                    )
                                }),
                        )
                        .child(sub_line(line, cx)),
                )
                .when(line.count > 0, |d| {
                    d.child(count_pill(line.count, line.mentions > 0, cx))
                })
        });
        div()
            .id("direct-panel")
            .debug_selector(|| "direct-panel".into())
            .occlude()
            .absolute()
            .bottom(bottom)
            .right_0()
            .w(px(PANEL_W))
            .h(px(PANEL_H))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, ev, _, cx| this.press_outside_panel(ev, cx)))
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px(t.space.s4)
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(c.border)
                    .text_size(t.text.md)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::DmChats).resolve()),
            )
            .map(|d| {
                if lines.is_empty() {
                    d.child(
                        div()
                            .debug_selector(|| "direct-empty".into())
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(t.text.md)
                            .text_color(c.text_muted)
                            .child(Text::new(Key::DmEmpty).resolve()),
                    )
                } else {
                    d.child(
                        div()
                            .id("direct-list")
                            .flex_1()
                            .min_h_0()
                            .p(t.space.s2)
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                }
            })
            .into_any_element()
    }
}

/// The second line of a tab, a row or a menu entry: "typing…" while
/// someone types, else the last line.
pub(super) fn sub_line(line: &ChatLine, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let typing = line.typing;
    div()
        .truncate()
        .text_size(t.text.xs)
        .text_color(if typing {
            t.colors.text_link
        } else {
            t.colors.text_muted
        })
        .child(if typing {
            Text::new(Key::DmTyping).resolve()
        } else {
            line.preview.clone()
        })
}

/// An invisible element that records its bounds in `cell` each frame.
pub(super) fn probe(cell: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(bounds), |_, (), _, _| {})
        .absolute()
        .size_full()
}
