//! The text of a pin card, with its spoilers and links, and its date.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Context, ElementId};
use owncord_client::types::MessageRow;
use owncord_ui::{RichAction, RichTextView};
use owncord_viewmodel::{ViewModels, local_time, now_unix, parse_rfc3339};

use super::PinsList;
use crate::views::messages::{EMOJI_DECODE, follow};
use crate::views::rich::{ChatResolve, physical};
use crate::views::shell::ServerShell;

pub(super) fn card_text(
    shell: &ServerShell,
    list: &PinsList,
    row: &Arc<MessageRow>,
    ix: usize,
    scale: f32,
    cx: &mut Context<ServerShell>,
) -> RichTextView {
    let m = shell.models.read(cx);
    let index = Rc::clone(&shell.names.borrow());
    let resolve = ChatResolve {
        index: &index,
        tz: m.tz(),
        times: m.times.read(cx),
        now: now_unix(),
        emoji: Some((cx, physical(EMOJI_DECODE, scale))),
        streaming: owncord_ui::streamer::on(cx),
        soonest: std::cell::Cell::default(),
    };
    let text = RichTextView::new(
        ElementId::NamedInteger("pin-text".into(), ix as u64),
        &row.rich,
        &row.mentions,
        &resolve,
    );
    let open = (list.revealed.borrow().get(&row.key))
        .map(|o| o.in_text(&row.rich))
        .unwrap_or_default();
    let (key, revealed, rich) = (row.key, Rc::clone(&list.revealed), Arc::clone(&row.rich));
    let (me, models) = (cx.entity().downgrade(), shell.models.clone());
    text.revealed(open)
        .on_action(move |action, window, cx| match action {
            RichAction::Spoiler(id) => {
                let mut all = revealed.borrow_mut();
                all.entry(key).or_default().open_spoiler(&rich, id);
                window.refresh();
            }
            action => {
                // The lists lie over the place it leads to.
                if matches!(action, RichAction::Message { .. } | RichAction::Channel(_)) {
                    drop(me.update(cx, |s, cx| {
                        s.close_popout(cx);
                        s.close_thread_pins(cx);
                    }));
                }
                follow(&me, &models, &rich, action, window, cx);
            }
        })
}

/// The day the message was written.
pub(super) fn written_on(row: &MessageRow, m: &ViewModels, cx: &App) -> String {
    parse_rfc3339(&row.timestamp)
        .and_then(|unix| local_time(unix, m.tz()))
        .map(|local| m.times.read(cx).medium_date(local.date()))
        .unwrap_or_default()
}
