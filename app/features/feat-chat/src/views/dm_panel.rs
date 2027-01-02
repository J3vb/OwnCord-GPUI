//! The Direct panel (design UI-12): its head and its three tabs, whose
//! bodies are in `super::dm_rows`, `super::dm_people` and
//! `super::dm_requests`.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Styled as _, Window, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::SessionId;
use owncord_ui::components::Segments;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::DirectTab;

use super::direct::DirectDock;
use super::dm_data::PANEL_W;
use super::probes::probe;

/// The panel's tabs in their order.
const TABS: [(DirectTab, &str, Key); 3] = [
    (DirectTab::Chats, "chats", Key::DmChats),
    (DirectTab::People, "people", Key::DmPeople),
    (DirectTab::Requests, "requests", Key::DmRequestsTab),
];

impl DirectDock {
    /// The three tabs, with the number of requests waiting on the last.
    fn panel_tabs(&self, shown: DirectTab, waiting: usize, cx: &mut Context<Self>) -> AnyElement {
        let chosen = TABS.iter().position(|(tab, ..)| *tab == shown);
        let mut tabs = Segments::new("dm-tab", chosen.unwrap_or(0));
        for (_, suffix, label) in TABS {
            tabs = tabs.segment(suffix, Text::new(label).resolve());
        }
        let dock = cx.entity().downgrade();
        let tabs = tabs
            .count(u32::try_from(waiting).unwrap_or(u32::MAX))
            .raised()
            .on_pick(move |i, _, cx| {
                let Some(&(tab, ..)) = TABS.get(i) else {
                    return;
                };
                drop(dock.update(cx, |d, cx| {
                    d.nav_update(cx, |n| n.set_direct_tab(tab));
                    cx.notify();
                }));
            });
        div()
            .relative()
            .flex_none()
            .child(tabs)
            .when(waiting > 0, |d| {
                // Says in the tests that the count is there.
                let name = || "dm-tab-requests-count".into();
                d.child(div().debug_selector(name).absolute())
            })
            .into_any_element()
    }

    /// "Direct" and the "+" beside it.
    fn panel_head(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .flex_none()
            .px(px(4.))
            .pb(px(4.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::Direct).resolve()),
            )
            .child(self.new_message_button(cx))
            .into_any_element()
    }

    /// The header's "+": the new message picker (UI-12, D-134).
    fn new_message_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let (dock, shell) = (cx.entity().downgrade(), self.shell.clone());
        div()
            .debug_selector(|| "dm-new".into())
            .flex_none()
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

    /// The Direct panel with the body of its tab: as tall as that, at most
    /// `room`, and with its lower edge at `bottom`.
    pub(super) fn panel(
        &self,
        session: SessionId,
        now: i64,
        waiting: usize,
        (bottom, room): (Pixels, Pixels),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tab = self.models.read(cx).navigator.read(cx).direct_tab();
        div()
            .id("direct-panel")
            .debug_selector(|| "direct-panel".into())
            .occlude()
            .absolute()
            .bottom(bottom)
            .right_0()
            .w(px(PANEL_W).min(window.viewport_size().width - t.layout.frame_gap * 2.))
            .max_h(room)
            .line_height(relative(1.2))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(10.))
            .rounded(px(10.))
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, ev, window, cx| {
                this.press_outside_panel(ev, window, cx);
            }))
            .child(probe(Rc::clone(&self.panel_bounds)))
            .child(self.panel_head(cx))
            .child(self.panel_tabs(tab, waiting, cx))
            .map(|d| match tab {
                DirectTab::People => d.child(self.people_body(session, window, cx)),
                DirectTab::Requests => d.child(self.requests_body(session, now, window, cx)),
                DirectTab::Chats => d.child(self.chats_body(session, now, cx)),
            })
            .into_any_element()
    }
}
