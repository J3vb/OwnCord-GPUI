//! The line under a message that was not sent (UI-50): why, Retry, Delete.

use gpui::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px,
};
use owncord_client::types::{
    ClientMessageId, FailReason, MessageKey, MessageRow, RowState, SessionId, WsErrorCode,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};

use super::shell::ServerShell;

/// Why the message was not sent, in the reader's words.
fn why(reason: FailReason) -> Key {
    match reason {
        FailReason::Timeout => Key::SendFailUnconfirmed,
        FailReason::Recovered => Key::SendFailRecovered,
        FailReason::Expired => Key::SendFailExpired,
        FailReason::UploadFailed => Key::UploadFailed,
        FailReason::UploadCancelled => Key::UploadCancelled,
        FailReason::Refused(code) => match code {
            Some(WsErrorCode::SlowMode) => Key::SendFailSlowMode,
            Some(WsErrorCode::RateLimited) => Key::SendFailRateLimited,
            Some(WsErrorCode::Forbidden) => Key::SendFailForbidden,
            Some(WsErrorCode::TimedOut) => Key::SendFailTimedOut,
            Some(WsErrorCode::NewMemberWait) => Key::SendFailNewMember,
            Some(WsErrorCode::MentionLimit) => Key::SendFailMentions,
            _ => Key::SendFailRejected,
        },
    }
}

/// Whether sending the same message again can work.
fn can_retry(reason: FailReason) -> bool {
    reason != FailReason::Expired
}

/// The line of `row`, the list's row `ix`; `None` unless it failed.
pub(crate) fn failed_line(
    row: &MessageRow,
    ix: usize,
    session: SessionId,
    shell: &WeakEntity<ServerShell>,
    cx: &App,
) -> Option<AnyElement> {
    let (RowState::Failed(reason), MessageKey::Local(id)) = (row.state, row.key) else {
        return None;
    };
    let t = Theme::of(cx);
    let c = t.colors;
    let link = |name: &'static str, key: Key, act: fn(&mut ServerShell, _, _, &mut App)| {
        let shell = shell.clone();
        div()
            .id((name, ix))
            .debug_selector(move || format!("{name}-{ix}"))
            .flex_none()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .underline()
            .child(Text::new(key).resolve())
            .on_click(move |_, _, cx| {
                drop(shell.update(cx, |s, cx| act(s, session, id, cx)));
            })
    };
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
                    .flex_none()
                    .text_color(c.text_danger)
                    .child(icon(IconName::CircleAlert).size(px(14.))),
            )
            .child(
                Text::new(Key::SendNotSent)
                    .arg("why", Text::new(why(reason)).resolve())
                    .resolve(),
            )
            .children(can_retry(reason).then(|| {
                link("send-retry", Key::SendRetry, ServerShell::retry_message)
                    .text_color(c.accent_text)
            }))
            .child(link(
                "send-delete",
                Key::SendDelete,
                ServerShell::discard_message,
            ))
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
    fn every_refusal_says_why_and_only_an_expired_one_cannot_be_retried() {
        let refused = |c| FailReason::Refused(Some(c));
        assert_eq!(why(refused(WsErrorCode::SlowMode)), Key::SendFailSlowMode);
        assert_eq!(why(refused(WsErrorCode::Internal)), Key::SendFailRejected);
        assert_eq!(why(FailReason::Refused(None)), Key::SendFailRejected);
        assert!(can_retry(FailReason::Timeout));
        assert!(can_retry(refused(WsErrorCode::Forbidden)));
        assert!(!can_retry(FailReason::Expired));
    }
}
