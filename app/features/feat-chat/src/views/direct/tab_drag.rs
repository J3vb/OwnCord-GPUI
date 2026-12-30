//! Dragging a DM tab along the row (UI-12). The held tab floats under the
//! pointer; the row is drawn in the order a release would keep, with a dashed
//! place where the tab lands. The new order is kept on release, wherever the
//! pointer is then. Escape, a lost release or another server puts the tabs
//! back.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, DragMoveEvent, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::Theme;
use owncord_viewmodel::moved_to;

use super::DirectDock;
use crate::views::dm_bar::{DmPictures, tab_content};
use crate::views::dm_data::{ChatLine, GAP, TAB_H, TAB_W};
use crate::views::dm_resize::follow_pointer;
use crate::views::probes::tab_probe;

/// Pixels the pointer travels before a release is a drop: a click that
/// wobbles is still a click.
const CLICK_WOBBLE: f64 = 5.;

/// The conversation whose tab is dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
struct HeldTab {
    session: SessionId,
    channel: ChannelId,
}

/// A tab's drag in progress.
pub(super) struct TabDrag {
    held: HeldTab,
    /// From the tab's left edge to the pointer.
    grab: Pixels,
    /// Its place among the tabs that show.
    slot: usize,
    /// Whether the pointer has left the place of the press.
    away: bool,
}

/// The tab under the pointer, as it looked when it was picked up.
struct Floating {
    line: ChatLine,
    /// How far the pointer went before the drag began.
    ahead: Pixels,
}

impl Render for Floating {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let pictures = DmPictures::of(&self.line, ["dm-tab-drag", "dm-tab-drag-2"]);
        let tab = div()
            .debug_selector(|| "dm-tab-drag".into())
            .relative()
            .left(self.ahead)
            .w(px(TAB_W))
            .h(px(TAB_H))
            .pl(px(6.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.md)
            .bg(t.colors.bg_active)
            .border_1()
            .border_color(t.colors.border_strong)
            .shadow_md();
        tab_content(tab, &self.line, pictures, cx)
    }
}

/// The place for a tab whose left edge is at `left`, among `count` tabs from
/// `row` on: the nearest one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "rounded and never below zero"
)]
fn slot_at(left: Pixels, row: Pixels, count: usize) -> usize {
    let step = ((left - row) / px(TAB_W + GAP)).round().max(0.);
    (step as usize).min(count.saturating_sub(1))
}

fn is_away(at: Point<Pixels>, press: Point<Pixels>) -> bool {
    (at - press).magnitude() >= CLICK_WOBBLE
}

impl DirectDock {
    /// Lets the user drag `tab`, which shows `line` at the place `slot`.
    pub(in crate::views) fn draggable_tab(
        tab: Stateful<gpui::Div>,
        slot: usize,
        line: &ChatLine,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        let held = HeldTab {
            session: line.session,
            channel: line.id,
        };
        let (me, line) = (cx.entity().downgrade(), line.clone());
        let press = cx.listener(|this, ev: &MouseDownEvent, _, _| this.tab_press = ev.position);
        tab.on_mouse_down(MouseButton::Left, press).on_drag(
            held,
            move |held, offset, window, cx| {
                // gpui starts the drag, and measures `offset`, a move late.
                let at = window.mouse_position();
                let ahead = me.update(cx, |dock, cx| {
                    let ahead = at.x - dock.tab_press.x;
                    let (tab, step) = (at.x - offset.x, px(TAB_W + GAP));
                    dock.tab_drag = Some(TabDrag {
                        held: *held,
                        grab: offset.x - ahead,
                        slot: slot_at(tab + ahead, tab - step * slot, usize::MAX),
                        away: is_away(at, dock.tab_press),
                    });
                    cx.notify();
                    ahead
                });
                let (line, ahead) = (line.clone(), ahead.unwrap_or_default());
                cx.new(|_| Floating { line, ahead })
            },
        )
    }

    /// The tabs `ids` in the order to draw, of which the first `fit` show:
    /// the held one at its place. Ends a drag that is over: Escape stopped
    /// it, its tab closed, or another server is shown.
    pub(super) fn arranged_tabs(
        &mut self,
        session: Option<SessionId>,
        ids: Vec<ChannelId>,
        fit: usize,
        window: &Window,
        cx: &mut App,
    ) -> Vec<ChannelId> {
        let Some(drag) = &mut self.tab_drag else {
            return ids;
        };
        let last = fit.min(ids.len()).checked_sub(1);
        let goes_on = cx.has_active_drag()
            && session == Some(drag.held.session)
            && ids.contains(&drag.held.channel);
        let Some(last) = last.filter(|_| goes_on) else {
            self.tab_drag = None;
            // Else the floating tab stays under the pointer until the release.
            window.defer(cx, |window, cx| {
                cx.stop_active_drag(window);
            });
            return ids;
        };
        drag.slot = drag.slot.min(last);
        moved_to(&ids, drag.held.channel, ids[drag.slot]).unwrap_or(ids)
    }

    /// Whether `line`'s tab is the held one.
    pub(super) fn holds(&self, line: &ChatLine) -> bool {
        (self.tab_drag.as_ref())
            .is_some_and(|d| d.held.channel == line.id && d.held.session == line.session)
    }

    /// Follows the pointer over `row`, the drawn row of `count` tabs.
    pub(super) fn follows_drag(
        row: Stateful<gpui::Div>,
        count: usize,
        cx: &Context<Self>,
    ) -> Stateful<gpui::Div> {
        row.on_drag_move::<HeldTab>(
            cx.listener(move |this, ev: &DragMoveEvent<HeldTab>, _, cx| {
                let Some(drag) = &mut this.tab_drag else {
                    return;
                };
                drag.away |= is_away(ev.event.position, this.tab_press);
                let left = ev.event.position.x - drag.grab;
                let slot = slot_at(left, ev.bounds.left(), count);
                if drag.slot != slot {
                    drag.slot = slot;
                    cx.notify();
                }
            }),
        )
    }

    /// Keeps the order the row shows; a release where the press was is a click.
    fn drop_tab(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.take().filter(|_| cx.has_active_drag()) else {
            return;
        };
        let TabDrag { held, slot, .. } = drag;
        if !drag.away {
            self.click_tab(held.channel, cx);
            return;
        }
        self.nav_update(cx, |n| {
            n.session() == Some(held.session) && n.move_dm_tab(held.channel, slot)
        });
        cx.notify();
    }

    /// While a tab is held: hears its release anywhere in the window.
    pub(super) fn tab_release(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.tab_drag.as_ref()?;
        let me = cx.entity().downgrade();
        Some(follow_pointer(
            |_, held, window, cx| {
                if !held {
                    // The release never reached the window.
                    cx.stop_active_drag(window);
                }
            },
            move |cx| {
                me.update(cx, Self::drop_tab).ok();
            },
        ))
    }
}

/// Where the held tab lands: its place in the row, dashed.
pub(super) fn landing(cell: Rc<Cell<Option<Bounds<Pixels>>>>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "dm-tab-landing".into())
        .relative()
        .flex_none()
        .w(px(TAB_W))
        .h(px(TAB_H))
        .rounded(t.radius.md)
        .border_1()
        .border_dashed()
        .border_color(t.colors.border_strong)
        .child(tab_probe(cell))
        .into_any_element()
}
