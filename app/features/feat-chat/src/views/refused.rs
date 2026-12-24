//! What the dialogs about channels and invites share: the words for a change
//! the server refused, staying open once something was typed, and closing when
//! the viewer may not make the change any more.

use gpui::{App, Context, Entity, Subscription, WeakEntity};
use owncord_client::ChannelError;
use owncord_client::moderation::ModerationError;
use owncord_client::types::SessionId;
use owncord_ui::{Key, OverlayHost};
use owncord_viewmodel::{Right, ViewModels};

/// Why a change of a channel or a category did not work; `failed` when the
/// server gave no reason that has words.
pub(super) fn channel_change(error: ChannelError, failed: Key) -> Key {
    match error {
        ChannelError::NameTaken => Key::ChannelNameTaken,
        ChannelError::Stale => Key::CategoryListChanged,
        ChannelError::RateLimited => Key::ErrorRateLimited,
        ChannelError::Forbidden => Key::VoiceActionForbidden,
        ChannelError::Gone => Key::ChangeGone,
        ChannelError::Client(_) | ChannelError::Failed => Key::ThreadCreateUnconfirmed,
        _ => failed,
    }
}

/// Why a change of the invites did not work, as [`channel_change`].
pub(super) fn invite_change(error: ModerationError, failed: Key) -> Key {
    match error {
        ModerationError::RateLimited => Key::ErrorRateLimited,
        ModerationError::Forbidden => Key::VoiceActionForbidden,
        ModerationError::Failed | ModerationError::Unconfirmed => Key::ThreadCreateUnconfirmed,
        _ => failed,
    }
}

/// Leaves the dialog on top open on a click beside it once the user `changed`
/// something in it.
pub(super) fn keep_changed(host: &WeakEntity<OverlayHost>, changed: bool, cx: &mut App) {
    if changed {
        host.update(cx, |o, _| o.keep_on_scrim()).ok();
    }
}

/// Runs `close` once `session` ended or its user lost `right`.
pub(super) fn close_without<D: 'static>(
    models: &Entity<ViewModels>,
    session: SessionId,
    right: Right,
    close: fn(&D, &mut Context<D>),
    cx: &mut Context<D>,
) -> [Subscription; 2] {
    let m = models.read(cx);
    let (servers, members) = (m.servers.clone(), m.shown_members().clone());
    let models = models.clone();
    let check = move |dialog: &D, cx: &mut Context<D>| {
        let m = models.read(cx);
        let entry = m.servers.read(cx).entry(session);
        if entry.is_none_or(|e| e.ended.is_some()) || !m.rights(session, cx).has(right) {
            close(dialog, cx);
        }
    };
    let again = check.clone();
    [
        cx.observe(&servers, move |d, _, cx| check(d, cx)),
        cx.observe(&members, move |d, _, cx| again(d, cx)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal says what to do about it, not only that it did not work.
    #[test]
    fn a_refusal_says_why() {
        let words = |e| channel_change(e, Key::ChannelUpdateFailed);
        assert_eq!(words(ChannelError::Forbidden), Key::VoiceActionForbidden);
        assert_eq!(words(ChannelError::Gone), Key::ChangeGone);
        assert_eq!(words(ChannelError::Failed), Key::ThreadCreateUnconfirmed);
        let words = |e| invite_change(e, Key::InviteCreateFailed);
        assert_eq!(words(ModerationError::Forbidden), Key::VoiceActionForbidden);
        assert_eq!(words(ModerationError::Gone), Key::InviteCreateFailed);
    }
}
