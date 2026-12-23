//! The line that stands for the messages of blocked people in a row (UI-85):
//! how many there are, and Show or Hide.
//!
//! Words and place as J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/renderers.ts`
//! (`renderBlockedRun`).

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::MessageKey;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::message_row::{RowLook, under_dividers};
use owncord_ui::{Key, Text, Theme};

use super::messages::RowContext;

/// The line of a run of `count` messages that starts at row `ix`.
pub(super) fn blocked_line(
    (ix, head): (usize, MessageKey),
    (count, open): (usize, bool),
    (day, new_line, look): (Option<SharedString>, bool, RowLook),
    ctx: &Rc<RowContext>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let text = match count {
        1 => Text::new(Key::BlockedRunOne),
        n => Text::new(Key::BlockedRunMany).arg("count", n.to_string()),
    };
    // Under the avatars where the look has them.
    let lead = div().flex_none().flex().justify_center();
    let lead = match look {
        RowLook::Cosy => lead.w(px(40.)),
        _ => lead.w(px(16.)),
    };
    let window = ctx.window.clone();
    let line = div()
        .debug_selector(move || format!("blocked-run-{ix}"))
        .w_full()
        .pl(t.space.s4)
        .pr(t.layout.message_content_right)
        // Not a margin: the list does not count an item's own (G-671).
        .pt(t.layout.message_group_spacing + px(4.))
        .pb(px(4.))
        .flex()
        .items_center()
        .gap(t.space.s2)
        .text_size(t.text.md)
        .text_color(c.text_muted)
        .child(lead.child(icon(IconName::Ban).size(px(16.)).text_color(c.text_muted)))
        .child(div().min_w_0().truncate().child(text.resolve()))
        .child(
            div()
                .id(ElementId::NamedInteger("blocked-run".into(), ix as u64))
                .debug_selector(move || format!("blocked-toggle-{ix}"))
                .flex_none()
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_link)
                .hover(|s| s.underline())
                .child(
                    Text::new(if open {
                        Key::BlockedRunHide
                    } else {
                        Key::BlockedRunShow
                    })
                    .resolve(),
                )
                .on_click(move |_, _, cx| {
                    window.update(cx, |w, cx| {
                        if w.toggle_run(head) {
                            cx.notify();
                        }
                    });
                }),
        );
    under_dividers(line, day, new_line, look, t)
}
