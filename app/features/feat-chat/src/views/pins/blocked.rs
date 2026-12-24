//! The pins of blocked people: left out, with a line that says so (UI-190).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div,
};
use owncord_client::types::MessageRow;
use owncord_ui::{LeftOut, Theme, left_out};
use owncord_viewmodel::Blocks;

use super::super::shell::ServerShell;
use super::{PinsList, Slot};

/// What a list shows.
pub(super) struct Shown {
    pub(super) rows: Rc<[Arc<MessageRow>]>,
    /// How many messages of blocked people are left out.
    pub(super) left_out: usize,
}

impl PinsList {
    pub(super) fn shown(&self, blocks: &Blocks) -> Shown {
        let without = self.shown_again.left_out(blocks, self.session);
        let all = self.rows.clone().unwrap_or_default();
        let blocked = |r: &&Arc<MessageRow>| without.contains(&r.author);
        let left_out = all.iter().filter(blocked).count();
        let rows = if left_out == 0 {
            all
        } else {
            all.iter().filter(|r| !blocked(r)).cloned().collect()
        };
        Shown { rows, left_out }
    }
}

impl ServerShell {
    /// Somebody was blocked or unblocked.
    pub(crate) fn follow_blocks_in_pins(&mut self, cx: &App) {
        let blocks = self.models.read(cx).blocks.read(cx);
        for list in [&mut self.pins, &mut self.thread_pins]
            .into_iter()
            .flatten()
        {
            list.shown_again.follow(blocks, list.session);
        }
    }

    /// Shows the messages of blocked people in the list too.
    fn show_blocked_pins(&mut self, slot: Slot, cx: &mut Context<Self>) {
        let blocks = self.models.read(cx).blocks.clone();
        if let Some(list) = self.slot(slot) {
            list.shown_again.show(blocks.read(cx), list.session);
            cx.notify();
        }
    }
}

/// The line under the cards, when `count` are left out.
pub(super) fn line(slot: Slot, count: usize, cx: &Context<ServerShell>) -> Option<AnyElement> {
    let me = cx.entity().downgrade();
    let show = move |window: &mut Window, cx: &mut App| {
        let shown = me.update(cx, |s, cx| {
            s.show_blocked_pins(slot, cx);
            s.popout_focus.clone()
        });
        // Show goes: the pop-out keeps the keyboard.
        if let (Ok(focus), Slot::Channel) = (shown, slot) {
            window.focus(&focus, cx);
        }
    };
    let line = left_out(LeftOut::Messages, count, show, cx)?;
    let room = Theme::of(cx).space.s2;
    Some(div().px(room).child(line).into_any_element())
}
