//! What the dialogs say before something is deleted or lost.

use gpui::SharedString;
use owncord_ui::{Key, Question, Text};

/// Whether to delete the user's own theme `name`.
pub(crate) fn delete_theme(name: String) -> Question {
    Question::new(
        Text::new(Key::ThemeDeleteTitle).arg("name", name),
        Text::new(Key::ThemeDeleteBody),
        Key::ThemeDelete,
    )
}

/// Whether to remove the uploaded file `name` of `size` from the server.
pub(crate) fn remove_upload(name: SharedString, size: String) -> Question {
    Question::new(
        Text::new(Key::UploadsRemoveTitle),
        Text::new(Key::UploadsRemoveBody)
            .arg("name", name)
            .arg("size", size),
        Key::UploadsRemove,
    )
}

/// Whether to take back the appeal against the `kind` of `date`.
pub(crate) fn withdraw_appeal(kind: SharedString, date: SharedString) -> Question {
    Question::new(
        Text::new(Key::StandWithdrawTitle)
            .arg("kind", kind)
            .arg("date", date),
        Text::new(Key::StandWithdrawBody),
        Key::StandWithdrawSend,
    )
}

/// Whether to leave the authenticator app half set up.
pub(crate) fn drop_setup() -> Question {
    Question::new(
        Text::new(Key::AccountSetupTitle),
        Text::new(Key::AccountSetupBody),
        Key::AccountSecretClose,
    )
}

/// Whether to go without having saved a secret shown once.
pub(crate) fn drop_secret() -> Question {
    Question::new(
        Text::new(Key::AccountSecretTitle),
        Text::new(Key::AccountSecretBody),
        Key::AccountSecretClose,
    )
}

/// Whether the edits that `what` is about may go.
pub(crate) fn discard_edits(what: Key) -> Question {
    Question::new(Text::new(Key::UnsavedTitle), Text::new(what), Key::Discard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_has_its_own_words() {
        let t = Text::new;
        for (question, title, line, confirm) in [
            (
                delete_theme("Dusk".into()),
                t(Key::ThemeDeleteTitle).arg("name", "Dusk"),
                t(Key::ThemeDeleteBody),
                Key::ThemeDelete,
            ),
            (
                remove_upload("map.png".into(), "2 MB".into()),
                t(Key::UploadsRemoveTitle),
                t(Key::UploadsRemoveBody)
                    .arg("name", "map.png")
                    .arg("size", "2 MB"),
                Key::UploadsRemove,
            ),
            (
                withdraw_appeal("Timeout".into(), "today".into()),
                t(Key::StandWithdrawTitle)
                    .arg("kind", "Timeout")
                    .arg("date", "today"),
                t(Key::StandWithdrawBody),
                Key::StandWithdrawSend,
            ),
            (
                drop_secret(),
                t(Key::AccountSecretTitle),
                t(Key::AccountSecretBody),
                Key::AccountSecretClose,
            ),
            (
                discard_edits(Key::UnsavedBody),
                t(Key::UnsavedTitle),
                t(Key::UnsavedBody),
                Key::Discard,
            ),
        ] {
            assert_eq!(question, Question::new(title, line, confirm));
        }
    }
}
