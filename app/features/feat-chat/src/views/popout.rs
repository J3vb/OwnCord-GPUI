//! The pop-outs of the main pane's channel (UI-80): a card at the top right
//! that floats over the chat and the member list, under the button that opens
//! it. One is open at a time. A press beside it, Escape, its close button or
//! leaving the channel closes it.
//!
//! The size and the behaviour are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/ui/sidePanel.ts` and `Client/src/styles/app/media-gallery.css`.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, MouseDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon, menu_focused};
use owncord_ui::{Button, Key, Text, Theme};
use owncord_viewmodel::Popout;

use super::call_card::on_card;
use super::shell::ServerShell;

const WIDTH: f32 = 560.;
/// The most height: this share of the window, and never more than `HEIGHT`.
const SHARE: f32 = 0.8;
const HEIGHT: f32 = 720.;

/// What a pop-out's frame says.
pub(super) struct Frame {
    /// The card's id; its parts are named after it.
    pub id: &'static str,
    pub icon: IconName,
    pub title: Key,
    pub close: Key,
    /// How many entries it holds, once known.
    pub count: Option<usize>,
    /// What it is about, after the title.
    pub about: Option<SharedString>,
}

/// The card with its header around `body`, which scrolls.
pub(super) fn popout(
    shell: &ServerShell,
    frame: Frame,
    body: Vec<AnyElement>,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let id = frame.id;
    let list = div()
        .id((id, 1_u64))
        .debug_selector(move || format!("{id}-list"))
        .min_h_0()
        .overflow_y_scroll()
        .p(t.space.s2)
        .flex()
        .flex_col()
        .gap(t.space.s2)
        .children(body);
    card(shell, frame, list.into_any_element(), false, window, cx)
}

/// The card with its header over `body`, as high as it needs or, when `tall`,
/// as high as it may be.
pub(super) fn card(
    shell: &ServerShell,
    frame: Frame,
    body: AnyElement,
    tall: bool,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let Frame { id, title, .. } = frame;
    let size = window.viewport_size();
    let between_bars = size.height - t.layout.top_bar_height - t.layout.bottom_bar_height;
    let height = (size.height * SHARE).min(px(HEIGHT)).min(between_bars);
    let me = cx.entity().downgrade();
    let close = div().debug_selector(move || format!("{id}-close")).child(
        Button::icon((id, 0_u64), IconName::X, Text::new(frame.close))
            .small()
            .on_click(move |_, cx| {
                drop(me.update(cx, |s, cx| s.close_popout(cx)));
            }),
    );
    div()
        .id(id)
        .debug_selector(move || id.into())
        .track_focus(&shell.popout_focus)
        .absolute()
        .top_0()
        .right(t.space.s2)
        .w(px(WIDTH).min(size.width - t.space.s2 * 2.))
        .map(|d| if tall { d.h(height) } else { d.max_h(height) })
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(t.radius.lg)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border_strong)
        .shadow_lg()
        .on_mouse_down_out(cx.listener(|s, ev, window, cx| {
            s.press_outside_popout(ev, window, cx);
        }))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.space.s2)
                .h(t.layout.header_height)
                .px(t.space.s4)
                .border_b_1()
                .border_color(c.border)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(icon(frame.icon).text_color(c.text_muted))
                .child(Text::new(title).resolve())
                .when_some(frame.count, |d, count| {
                    d.child(
                        div()
                            .debug_selector(move || format!("{id}-count"))
                            .text_color(c.text_muted)
                            .child(format!("\u{00B7} {count}")),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(t.text.sm)
                        .font_weight(FontWeight::NORMAL)
                        .text_color(t.colors.text_muted)
                        .children(frame.about),
                )
                .child(close),
        )
        .child(if tall {
            div().flex_1().min_h_0().child(body).into_any_element()
        } else {
            body
        })
        .into_any_element()
}

impl ServerShell {
    /// Opens or closes `popout` (its button in the top bar). Open, it has the
    /// focus, so Escape is for it.
    pub(crate) fn toggle_popout(
        &mut self,
        popout: Popout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One floating panel at a time.
        self.members_overlay = false;
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.toggle_popout(popout) {
                cx.notify();
            }
        });
        if navigator.read(cx).popout_channel(popout).is_some() {
            window.focus(&self.popout_focus, cx);
        }
        cx.notify();
    }

    /// Closes the open pop-out. Returns whether one was open.
    pub(crate) fn close_popout(&mut self, cx: &mut Context<Self>) -> bool {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let closed = n.close_popout();
            if closed {
                cx.notify();
            }
            closed
        })
    }

    /// A press beside the pop-out closes it, unless it landed on the buttons
    /// that open one (their clicks act on their own, G-402) or on what lies
    /// over the window: a dialog, a menu, the call card.
    fn press_outside_popout(
        &mut self,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.popout_buttons.get().contains(&ev.position)
            || self.overlay.read(cx).depth() > 0
            || menu_focused(window, cx)
            || on_card(ev.position, cx)
        {
            return;
        }
        self.close_popout(cx);
    }
}
