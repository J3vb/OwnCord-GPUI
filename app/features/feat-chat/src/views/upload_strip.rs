//! The files of a message that is not stored yet (UI-23, D-214): their
//! progress and "Cancel upload" while they go up, and why a failed one was not
//! sent. Ported from the current client
//! (J3vb/OwnCord, `Client/src/features/messaging/sendQueue.ts`,
//! `renderUploadStrip`).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, div, px,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{FailReason, MessageRow, RowState, SessionId};
use owncord_client::uploads::{UploadFailure, UploadState};
use owncord_ui::kit::ButtonKind;
use owncord_ui::{Button, Key, Text, Theme, UserText};
use owncord_viewmodel::{DraftKey, ViewModels};

use super::upload_tray::{gate, percent, progress_bar};
use owncord_services::attach::failure_text;
use owncord_services::uploads::UploadDesk;

/// Why the failed `row` with files was not sent, and whether trying again can
/// help; `None` when its files have no part in it.
pub(super) fn files_failure(
    row: &MessageRow,
    why: FailReason,
    session: SessionId,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<(Text, bool)> {
    let (message, desk) = row.client_message_id.zip(UploadDesk::get(cx))?;
    let at = DraftKey {
        session,
        channel: row.channel,
    };
    let gate = gate(models, at, cx);
    if let Some(refused) = gate.refused {
        return Some((Text::new(refused), false));
    }
    if why != FailReason::UploadFailed {
        return None;
    }
    let files = desk.actions.sending(session, message);
    let (file, why) = files.iter().find_map(|f| match &f.state {
        // Those stopped along with the one that failed.
        UploadState::Failed(UploadFailure::Cancelled) => None,
        UploadState::Failed(why) => Some((f, why)),
        _ => None,
    })?;
    let again = files.iter().all(|f| match &f.state {
        UploadState::Failed(why) => why.can_retry(),
        _ => true,
    });
    Some((failure_text(&file.name, why, &gate.policy), again))
}

/// The strip under `row`, in place of its pictures and file cards; `None`
/// for every row but one with files that is not stored yet.
pub(crate) fn strip(
    row: &MessageRow,
    ix: usize,
    session: SessionId,
    cx: &App,
) -> Option<AnyElement> {
    if row.state == RowState::Delivered || row.attachments.is_empty() {
        return None;
    }
    let message = row.client_message_id?;
    let desk = UploadDesk::get(cx)?;
    let files = desk.actions.sending(session, message);
    let t = *Theme::of(cx);
    let c = t.colors;
    let mut chips = div().flex().flex_wrap().gap(t.space.s2);
    for (n, a) in row.attachments.iter().enumerate() {
        let state = files.get(n).map(|f| &f.state);
        let failed =
            matches!(state, Some(UploadState::Failed(why)) if *why != UploadFailure::Cancelled);
        let pct = state.and_then(percent).unwrap_or(100);
        chips = chips.child(
            div()
                .debug_selector(move || format!("upload-chip-{ix}-{n}"))
                .w(px(180.))
                .px(t.space.s2)
                .py(t.space.s1)
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .rounded(t.radius.sm)
                .border_1()
                .border_color(if failed { c.danger_fill } else { c.border })
                .bg(c.bg_secondary)
                .text_size(t.text.sm)
                .child(
                    div()
                        .truncate()
                        .text_ellipsis_middle()
                        .child(UserText::new(shown_file_name(&a.filename)).0),
                )
                .when(row.state == RowState::Pending, |d| {
                    d.child(progress_bar(pct, cx))
                }),
        );
    }
    // Empty once the message itself is on its way; one line high all the
    // same, so the row keeps its height. A failed one has its reason and
    // buttons below (`super::failed_send`).
    let line = (row.state == RowState::Pending).then(|| {
        let text = match files.len() {
            1 => Text::new(Key::UploadingOne),
            n => Text::new(Key::UploadingMany).arg("count", n.to_string()),
        };
        let cancel = Arc::clone(&desk.actions);
        let id = ElementId::NamedInteger("upload-cancel".into(), ix as u64);
        div()
            .h(px(28.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.sm)
            .when(!files.is_empty(), |d| {
                d.child(div().text_color(c.text_muted).child(text.resolve()))
                    .child(
                        div()
                            .debug_selector(move || format!("upload-cancel-{ix}"))
                            .flex_none()
                            .child(
                                Button::new(
                                    id,
                                    ButtonKind::Secondary,
                                    Text::new(Key::UploadCancel),
                                )
                                .small()
                                .on_click(move |_, _| cancel.cancel_send(session, message)),
                            ),
                    )
            })
    });
    Some(
        div()
            .debug_selector(move || format!("upload-strip-{ix}"))
            .mt(t.space.s1)
            .flex()
            .flex_col()
            .gap(t.space.s1)
            .child(chips)
            .children(line)
            .into_any_element(),
    )
}
