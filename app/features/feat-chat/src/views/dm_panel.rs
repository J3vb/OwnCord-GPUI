//! The Direct panel (design UI-12): its Chats, People and Requests tabs and
//! the Chats list. The People tab is in `super::dm_people`, the Requests tab
//! in `super::dm_requests`.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::components::Avatar;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::DirectTab;

use super::direct::DirectDock;
use super::dm_bar::{count_pill, probe, sub_line};
use super::dm_data::{ChatLine, PANEL_H, PANEL_W};
use super::dm_people::Person;
use super::dm_requests::RequestLine;

impl DirectDock {
    /// One of the panel's two tabs, underlined while it is the one shown.
    fn panel_tab(
        &self,
        id: &'static str,
        label: Key,
        tab: DirectTab,
        shown: DirectTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = tab == shown;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .h_full()
            .px(t.space.s3)
            .flex()
            .items_center()
            .border_b_2()
            .border_color(if on {
                c.accent
            } else {
                gpui::transparent_black()
            })
            .text_size(t.text.md)
            .font_weight(FontWeight::BOLD)
            .text_color(if on { c.header_primary } else { c.text_muted })
            .cursor_pointer()
            .hover(move |s| s.text_color(c.header_primary))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.nav_update(cx, |n| n.set_direct_tab(tab));
                cx.notify();
            }))
            .child(Text::new(label).resolve())
            .into_any_element()
    }

    /// The "Requests" tab: its label and the number of requests waiting.
    fn requests_tab(&self, shown: DirectTab, waiting: usize, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.panel_tab(
            "dm-tab-requests",
            Key::DmRequestsTab,
            DirectTab::Requests,
            shown,
            cx,
        );
        div()
            .h_full()
            .flex()
            .items_center()
            .child(tab)
            .when(waiting > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "dm-tab-requests-count".into())
                        .ml(px(-6.))
                        .child(count_pill(
                            u32::try_from(waiting).unwrap_or(u32::MAX),
                            false,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// The header's "+": the new message picker (UI-12, D-134).
    fn new_message_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let (dock, shell) = (cx.entity().downgrade(), self.shell.clone());
        div()
            .debug_selector(|| "dm-new".into())
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .child(
                Button::icon("dm-new", IconName::Plus, Text::new(Key::DmNew)).on_click(
                    move |window, cx| {
                        // The picker is a dialog of the shell: the panel steps aside.
                        drop(dock.update(cx, |d, cx| d.close_panel(cx)));
                        drop(shell.update(cx, |s, cx| s.open_new_message(window, cx)));
                    },
                ),
            )
            .into_any_element()
    }

    /// The Direct panel: the session's chats, most recent first, or its
    /// people.
    #[allow(
        clippy::too_many_arguments,
        reason = "one call site: the dock's render"
    )]
    pub(super) fn panel(
        &self,
        lines: &[ChatLine],
        people: &[Person],
        requests: &[RequestLine],
        waiting: usize,
        tab: DirectTab,
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let rows = lines.iter().enumerate().map(|(i, line)| {
            let id = line.id;
            let row = div()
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
                });
            // A right click on a row: its DM's menu (D-133).
            let (models, shell) = (self.models.clone(), self.shell.clone());
            owncord_ui::kit::context_menu(row, move |cx| {
                super::group_dm::dm_menu_items(&models, &shell, id, cx)
            })
            .into_any_element()
        });
        let rows: Vec<_> = rows.collect();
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
            .child(probe(Rc::clone(&self.panel_bounds)))
            .child(
                div()
                    .flex_none()
                    .h(px(44.))
                    .px(t.space.s2)
                    .flex()
                    .items_end()
                    .gap(t.space.s2)
                    .border_b_1()
                    .border_color(c.border)
                    .child(self.panel_tab("dm-tab-chats", Key::DmChats, DirectTab::Chats, tab, cx))
                    .child(self.panel_tab(
                        "dm-tab-people",
                        Key::DmPeople,
                        DirectTab::People,
                        tab,
                        cx,
                    ))
                    .child(self.requests_tab(tab, waiting, cx))
                    .child(div().flex_1())
                    .child(self.new_message_button(cx)),
            )
            .map(|d| {
                if tab == DirectTab::People {
                    d.child(self.people_body(people, cx))
                } else if tab == DirectTab::Requests {
                    d.child(self.requests_body(requests, cx))
                } else if lines.is_empty() {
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
