//! What the windows say in which a moderator acts on a member or a channel:
//! the title, what it does, and the button.

use gpui::SharedString;
use owncord_client::member_actions::MAX_PURGE;
use owncord_client::moderation::ActionKind;
use owncord_ui::{ButtonKind, Key, Question, Text};

/// The window for `kind` about `name`, and how its button looks; `None` for
/// a kind this build does not know.
pub(crate) fn act(kind: ActionKind, name: SharedString) -> Option<(Question, ButtonKind)> {
    use ButtonKind::{Danger, Primary};
    let (title, body, send, look) = match kind {
        ActionKind::Warning => (
            Key::ModWarnTitle,
            Key::ModWarnBody,
            Key::ModWarnSend,
            Primary,
        ),
        ActionKind::Timeout => (
            Key::ModTimeOutTitle,
            Key::ModTimeOutBody,
            Key::ModTimeOut,
            Primary,
        ),
        ActionKind::Removal => (
            Key::ModRemoveTitle,
            Key::ModRemoveBody,
            Key::ModRemoveSend,
            Danger,
        ),
        ActionKind::Kick => (
            Key::ModKickTitle,
            Key::ModKickBody,
            Key::ModKickSend,
            Danger,
        ),
        ActionKind::Ban => (Key::ModBanTitle, Key::ModBanBody, Key::ModBan, Danger),
        ActionKind::Unknown => return None,
    };
    let title = Text::new(title).arg("name", name);
    Some((Question::new(title, Text::new(body), send), look))
}

/// Whether to sign `name` out on every device.
pub(crate) fn sign_out(name: SharedString) -> Question {
    Question::new(
        Text::new(Key::ModKickTitle).arg("name", name),
        Text::new(Key::ModKickBody),
        Key::ModKickSend,
    )
}

/// Whether to ban `name`; `again` after the server stopped halfway.
pub(crate) fn ban(name: SharedString, again: bool) -> Question {
    Question::new(
        Text::new(Key::ModBanTitle).arg("name", name),
        Text::new(Key::ModBanMemberBody),
        if again { Key::ModBanRetry } else { Key::ModBan },
    )
}

/// Whether to delete the newest messages of `channel`.
pub(crate) fn purge(channel: SharedString) -> Question {
    Question::new(
        Text::new(Key::ModPurgeTitle).arg("channel", channel),
        Text::new(Key::ModPurgeBody)
            .arg("min", "1")
            .arg("max", MAX_PURGE.to_string()),
        Key::ModPurgeSend,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_window_has_its_own_words() {
        let kai = || SharedString::from("Kai");
        for (question, title, body, send) in [
            (
                sign_out(kai()),
                Key::ModKickTitle,
                Key::ModKickBody,
                Key::ModKickSend,
            ),
            (
                ban(kai(), false),
                Key::ModBanTitle,
                Key::ModBanMemberBody,
                Key::ModBan,
            ),
            (
                ban(kai(), true),
                Key::ModBanTitle,
                Key::ModBanMemberBody,
                Key::ModBanRetry,
            ),
        ] {
            let title = Text::new(title).arg("name", "Kai");
            assert_eq!(question, Question::new(title, Text::new(body), send));
        }
        let title = Text::new(Key::ModPurgeTitle).arg("channel", "#general");
        assert_eq!(
            purge("#general".into()),
            Question::new(
                title,
                Text::new(Key::ModPurgeBody)
                    .arg("min", "1")
                    .arg("max", "100"),
                Key::ModPurgeSend
            )
        );
    }

    #[test]
    fn each_action_on_a_report_has_its_own_words() {
        use ButtonKind::{Danger, Primary};
        for (kind, title, body, send, look) in [
            (
                ActionKind::Warning,
                Key::ModWarnTitle,
                Key::ModWarnBody,
                Key::ModWarnSend,
                Primary,
            ),
            (
                ActionKind::Timeout,
                Key::ModTimeOutTitle,
                Key::ModTimeOutBody,
                Key::ModTimeOut,
                Primary,
            ),
            (
                ActionKind::Removal,
                Key::ModRemoveTitle,
                Key::ModRemoveBody,
                Key::ModRemoveSend,
                Danger,
            ),
            (
                ActionKind::Kick,
                Key::ModKickTitle,
                Key::ModKickBody,
                Key::ModKickSend,
                Danger,
            ),
            (
                ActionKind::Ban,
                Key::ModBanTitle,
                Key::ModBanBody,
                Key::ModBan,
                Danger,
            ),
        ] {
            let title = Text::new(title).arg("name", "Kai");
            let question = Question::new(title, Text::new(body), send);
            assert_eq!(act(kind, "Kai".into()), Some((question, look)));
        }
        assert_eq!(act(ActionKind::Unknown, "Kai".into()), None);
    }
}
