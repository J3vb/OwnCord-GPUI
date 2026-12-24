//! The Direct panel (design UI-12): its frame and its three tabs, whose
//! bodies are in `super::dm_rows`, `super::dm_people` and
//! `super::dm_requests`.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
    px,
};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::DirectTab;

use super::direct::DirectDock;
use super::dm_bar::{count_pill, probe};
use super::dm_data::PANEL_W;
use super::dm_data::Pill;
use super::dm_people::Person;
use super::dm_requests::RequestLine;
use super::dm_rows::Chats;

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
        owncord_ui::pressable(div().id(id), cx)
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
                            Pill::Unread,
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

    /// The Direct panel with the body of its tab, `height` high and with its
    /// lower edge at `bottom`.
    #[expect(
        clippy::too_many_arguments,
        reason = "one call site: the dock's render"
    )]
    pub(super) fn panel(
        &self,
        chats: &Chats,
        people: &[Person],
        requests: &[RequestLine],
        waiting: usize,
        tab: DirectTab,
        (bottom, height): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .id("direct-panel")
            .debug_selector(|| "direct-panel".into())
            .occlude()
            .absolute()
            .bottom(bottom)
            .right_0()
            .w(px(PANEL_W))
            .h(height)
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, ev, window, cx| {
                this.press_outside_panel(ev, window, cx);
            }))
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
                    d.child(self.people_body(people, window, cx))
                } else if tab == DirectTab::Requests {
                    d.child(self.requests_body(requests, cx))
                } else {
                    d.child(self.chats_body(chats, cx))
                }
            })
            .into_any_element()
    }
}
