//! The line under a message that was not sent (UI-50): why, Retry, Delete.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px,
};
use owncord_client::types::{
    ClientMessageId, FailReason, MessageKey, MessageRow, RowState, SessionId, WsErrorCode,
};
use owncord_ui::errors::refusal;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, pressable};
use owncord_viewmodel::ViewModels;

use super::shell::ServerShell;
use super::upload_strip::files_failure;
use owncord_services::uploads::UploadDesk;

/// Why the message was not sent, in the reader's words.
fn why(reason: FailReason) -> Key {
    match reason {
        FailReason::Timeout => Key::SendFailUnconfirmed,
        FailReason::Recovered => Key::SendFailRecovered,
        FailReason::Expired => Key::SendFailExpired,
        FailReason::UploadFailed => Key::UploadFailed,
        FailReason::UploadCancelled => Key::UploadCancelled,
        FailReason::Refused(code) => refusal(
            code,
            &[
                (WsErrorCode::SlowMode, Key::SendFailSlowMode),
                (WsErrorCode::RateLimited, Key::SendFailRateLimited),
                (WsErrorCode::RequestTimeout, Key::SendFailServerBusy),
                (WsErrorCode::Forbidden, Key::SendFailForbidden),
                (WsErrorCode::TimedOut, Key::SendFailTimedOut),
                (WsErrorCode::NewMemberWait, Key::SendFailNewMember),
                (WsErrorCode::MentionLimit, Key::SendFailMentions),
                (WsErrorCode::StickerNotFound, Key::SendFailSticker),
            ],
            Key::SendFailRejected,
        ),
    }
}

/// Whether sending the same message again can work.
fn can_retry(reason: FailReason) -> bool {
    !matches!(
        reason,
        FailReason::Expired
            | FailReason::Refused(Some(
                WsErrorCode::AlreadyDeleted | WsErrorCode::StickerNotFound
            ))
    )
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Retry,
    Delete,
}

/// The line of `row`, the list's row `ix`; `None` unless it failed.
pub(crate) fn failed_line(
    row: &MessageRow,
    ix: usize,
    session: SessionId,
    shell: &WeakEntity<ServerShell>,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<AnyElement> {
    let (RowState::Failed(reason), MessageKey::Local(id)) = (row.state, row.key) else {
        return None;
    };
    let t = Theme::of(cx);
    let c = t.colors;
    // A message with files is sent again and dropped with them.
    let desk = (!row.attachments.is_empty())
        .then(|| UploadDesk::get(cx))
        .flatten();
    let (text, again) = desk
        .is_some()
        .then(|| files_failure(row, reason, session, models, cx))
        .flatten()
        .unwrap_or_else(|| {
            let why = match reason {
                FailReason::Refused(Some(WsErrorCode::Forbidden))
                    if !row.attachments.is_empty() =>
                {
                    Key::SendFailFilesForbidden
                }
                reason => why(reason),
            };
            (Text::new(why), can_retry(reason))
        });
    let link = |name: &'static str, key: Key, act: Act| {
        let (shell, desk) = (shell.clone(), desk.as_ref().map(|d| Arc::clone(&d.actions)));
        pressable(div().id((name, ix)), cx)
            .debug_selector(move || format!("{name}-{ix}"))
            .flex_none()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .underline()
            .child(Text::new(key).resolve())
            .on_click(move |_, _, cx| match (&desk, act) {
                (Some(files), Act::Retry) => files.resend(session, id),
                (Some(files), Act::Delete) => files.discard_send(session, id),
                (None, Act::Retry) => {
                    drop(shell.update(cx, |s, cx| s.retry_message(session, id, cx)));
                }
                (None, Act::Delete) => {
                    drop(shell.update(cx, |s, cx| s.discard_message(session, id, cx)));
                }
            })
    };
    let said = Text::new(Key::SendNotSent)
        .arg("why", text.resolve())
        .resolve();
    Some(
        div()
            .debug_selector(move || format!("send-failed-{ix}"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(7.))
            .text_size(t.text.xs)
            .line_height(px(18.))
            .text_color(c.text_muted)
            .child(
                div()
                    .max_w_full()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(c.text_danger)
                            .child(icon(IconName::CircleAlert).size(px(14.))),
                    )
                    // Words directly in a flex row do not wrap.
                    .child(
                        div()
                            .debug_selector(move || format!("send-failed-why-{ix}"))
                            .min_w_0()
                            .child(said),
                    ),
            )
            .children(
                again.then(|| {
                    link("send-retry", Key::SendRetry, Act::Retry).text_color(c.accent_text)
                }),
            )
            .child(link("send-delete", Key::SendDelete, Act::Delete))
            .into_any_element(),
    )
}

impl ServerShell {
    /// Sends the failed message `id` again, under the same id.
    pub fn retry_message(&mut self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        self.chat.retry_message(session, id, cx);
    }

    /// Drops the failed message `id`: it never reached the server.
    pub fn discard_message(&mut self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        self.chat.discard_message(session, id, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_says_why_and_what_cannot_work_has_no_retry() {
        let refused = |c| FailReason::Refused(Some(c));
        assert_eq!(why(refused(WsErrorCode::SlowMode)), Key::SendFailSlowMode);
        assert_eq!(why(refused(WsErrorCode::Internal)), Key::SendFailRejected);
        assert_eq!(why(FailReason::Refused(None)), Key::SendFailRejected);
        assert!(can_retry(FailReason::Timeout));
        assert!(can_retry(refused(WsErrorCode::Forbidden)));
        assert!(!can_retry(FailReason::Expired));
        // It was stored and then deleted: the server keeps saying so.
        assert!(!can_retry(refused(WsErrorCode::AlreadyDeleted)));
        let sticker = refused(WsErrorCode::StickerNotFound);
        assert_eq!(why(sticker), Key::SendFailSticker);
        assert!(!can_retry(sticker));
    }
}
