//! The pop-outs of the main pane's channel (UI-80): a card at the right that
//! floats over the chat and the member list, under the channel's header with
//! the button that opens it. One is open at a time. A press beside it, Escape, its close button or
//! leaving the channel closes it.
//!
//! The size and the behaviour are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/ui/sidePanel.ts` and `Client/src/styles/app/media-gallery.css`.

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement as _, List, ListState, MouseDownEvent, ParentElement as _, Pixels, ScrollHandle,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon, menu_focused};
use owncord_ui::scroll_bar::{Bar, WithBar as _, barred_list};
use owncord_ui::{Button, CappedRows, Key, RowFocus, Text, Theme};
use owncord_viewmodel::Popout;

use super::call_card::on_card;
use super::pins::PinLine;
use super::shell::ServerShell;
use super::thread_list::ThreadLine;

pub(super) const WIDTH: f32 = 560.;
/// The most height: this share of the window, and never more than `HEIGHT`.
const SHARE: f32 = 0.8;
const HEIGHT: f32 = 720.;

/// The rows of the pop-outs, and of the pinned messages of a thread.
pub(crate) struct PopoutRows {
    /// The keyboard on the rows of the open one.
    pub(super) keys: RowFocus,
    pub(super) pins: CappedRows<PinLine>,
    pub(super) threads: CappedRows<ThreadLine>,
    pub(super) thread_pins: CappedRows<PinLine>,
    pub(super) thread_pins_scroll: ScrollHandle,
}

impl PopoutRows {
    pub(super) fn new(home: FocusHandle) -> Self {
        Self {
            keys: RowFocus::within(home),
            pins: CappedRows::default(),
            threads: CappedRows::default(),
            thread_pins: CappedRows::default(),
            thread_pins_scroll: ScrollHandle::new(),
        }
    }
}

/// What a pop-out holds.
pub(super) enum Body {
    /// All of its rows: it is as high as they are.
    Whole(Vec<AnyElement>),
    /// More rows than fit, built while they are in view.
    InView(Box<Div>),
}

impl Body {
    /// `rows`, whose place is `state`.
    pub(super) fn in_view(rows: List, state: &ListState) -> Self {
        Self::InView(Box::new(barred_list(rows, state, Bar::List)))
    }
}

/// Row `ix` of a virtual list, with the `edge` around the rows and the `gap`
/// that a box with all of them keeps below each.
pub(super) fn spaced(ix: usize, last: bool, edge: Pixels, gap: Pixels, row: AnyElement) -> Div {
    div()
        .w_full()
        .px(edge)
        .when(ix == 0, |d| d.pt(edge))
        .pb(if last { edge } else { gap })
        .child(row)
}

/// The most a pop-out takes in `window`.
pub(super) fn most_height(window: &Window, cx: &App) -> Pixels {
    let (size, l) = (window.viewport_size(), Theme::of(cx).layout);
    let between_bars = size.height - l.above_panels(size) - l.below_panels();
    (size.height * SHARE)
        .min(px(HEIGHT))
        .min(between_bars - l.header_height)
}

/// Where the header of the channel ends, below the bars: lower while a line
/// stands over it.
fn under_header(shell: &ServerShell, window: &Window, cx: &App) -> Pixels {
    let l = Theme::of(cx).layout;
    let buttons = shell.popout_buttons.get();
    let end = buttons.center().y + l.header_height / 2.;
    let top = l.above_panels(window.viewport_size()) - l.frame_gap;
    (end - top).max(l.frame_gap + l.header_height)
}

/// What a pop-out's frame says.
pub(super) struct Frame {
    /// The card's id; its parts are named after it.
    pub id: &'static str,
    pub icon: IconName,
    pub title: Key,
    pub close: Key,
    /// How many entries it holds, once known.
    pub count: Option<usize>,
}

/// The card a pop-out lies on, at the top right under the channel's header.
pub(super) fn card(
    shell: &ServerShell,
    id: &'static str,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Stateful<Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let size = window.viewport_size();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .track_focus(&shell.popout_focus)
        .absolute()
        .top(under_header(shell, window, cx))
        .right(t.layout.frame_gap + px(1.))
        .w(px(WIDTH).min(size.width - t.layout.frame_gap * 2.))
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(t.radius.md)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .text_color(c.text_normal)
        .shadow_lg()
        .on_mouse_down_out(cx.listener(|s, ev, window, cx| {
            s.press_outside_popout(ev, window, cx);
        }))
}

/// The card with its header around `body`, which scrolls.
pub(super) fn popout(
    shell: &ServerShell,
    frame: Frame,
    body: Body,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let Frame { id, title, .. } = frame;
    let height = most_height(window, cx);
    let me = cx.entity().downgrade();
    let close = div().debug_selector(move || format!("{id}-close")).child(
        Button::icon((id, 0_u64), IconName::X, Text::new(frame.close))
            .small()
            .on_click(move |_, cx| {
                drop(me.update(cx, |s, cx| s.close_popout(cx)));
            }),
    );
    card(shell, id, window, cx)
        .map(|d| match body {
            Body::Whole(_) => d.max_h(height),
            Body::InView(_) => d.h(height),
        })
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.space.s2)
                .px(t.space.s4)
                .py(px(12.))
                .border_b_1()
                .border_color(c.border)
                .text_size(t.text.lg)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_normal)
                .child(icon(frame.icon).text_color(c.text_muted))
                .child(Text::new(title).resolve())
                .when_some(frame.count, |d, count| {
                    d.child(
                        div()
                            .debug_selector(move || format!("{id}-count"))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_full()
                            .bg(c.bg_active)
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c.text_muted)
                            .child(count.to_string()),
                    )
                })
                .child(div().flex_1())
                .child(close),
        )
        .child(
            div()
                .id((id, 1_u64))
                .debug_selector(move || format!("{id}-list"))
                .min_h_0()
                .on_key_down(cx.listener(|this, ev, window, cx| {
                    if this.popout_rows.keys.on_key(ev, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .map(|d| match body {
                    Body::Whole(rows) => d
                        .overflow_y_scroll()
                        .p(t.space.s2)
                        .flex()
                        .flex_col()
                        .gap(t.space.s2)
                        .children(rows)
                        .with_bar_of(shell.popout_rows.keys.scroll(), Bar::List)
                        .into_any_element(),
                    Body::InView(list) => d
                        .flex_1()
                        .child(*list)
                        .child(shell.popout_rows.keys.entry())
                        .into_any_element(),
                }),
        )
        .into_any_element()
}

impl ServerShell {
    /// Opens or closes `popout` (its button in the header). Open, it has the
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
            || self.open_media().is_some_and(|m| m.read(cx).choosing(cx))
        {
            return;
        }
        self.close_popout(cx);
    }
}
