//! What the dialogs say before something is deleted, left or given away.

use gpui::SharedString;
use owncord_ui::{Key, Question, Quote, Text};

/// How many characters of the message its delete question quotes.
const QUOTED: usize = 200;

/// Whether to delete a message, with its author and text where it has any.
pub(super) fn delete_message(shown: Option<(String, String)>) -> Question {
    let title = Text::new(Key::DeleteTitle);
    let body = Text::new(Key::DeleteBody);
    let mut question = Question::new(title, body, Key::ActionDelete);
    question.quote = shown.map(|(author, mut text)| {
        if let Some((end, _)) = text.char_indices().nth(QUOTED) {
            text.truncate(end);
            text.push('\u{2026}');
        }
        Quote {
            author: author.into(),
            text: text.into(),
        }
    });
    question.tip = Some(Text::new(Key::DeleteShiftTip));
    question
}

/// Whether to delete the channel `name`, which is a `voice` channel or has
/// a "#" before it.
pub(super) fn delete_channel(name: &str, voice: bool) -> Question {
    let name = if voice {
        name.to_owned()
    } else {
        format!("#{name}")
    };
    Question::new(
        Text::new(Key::ChannelDelete),
        Text::new(Key::ChannelDeleteWarning).arg("channel", name.clone()),
        Key::ChannelDelete,
    )
    .about(name.into())
}

/// Whether to delete the category `name`.
pub(super) fn delete_category(name: String) -> Question {
    Question::new(
        Text::new(Key::CategoryDelete),
        Text::new(Key::CategoryDeleteWarning).arg("category", name.clone()),
        Key::CategoryDelete,
    )
    .about(name.into())
}

/// Whether to delete the thread `name` and its messages.
pub(super) fn delete_thread(name: String) -> Question {
    Question::new(
        Text::new(Key::ThreadDeleteTitle),
        Text::new(Key::ThreadDeleteBody).arg("name", name),
        Key::ThreadDeleteConfirm,
    )
}

/// Whether to end a poll for everyone.
pub(super) fn end_poll() -> Question {
    Question::new(
        Text::new(Key::PollEndTitle),
        Text::new(Key::PollEndBody),
        Key::PollEnd,
    )
}

/// Whether to delete the message request of `name`, or also to `block` them.
pub(super) fn refuse_request(name: SharedString, block: bool) -> Question {
    let (title, body, confirm) = if block {
        (
            Key::RequestBlockTitle,
            Key::RequestBlockBody,
            Key::RequestBlockConfirm,
        )
    } else {
        (
            Key::RequestDeleteTitle,
            Key::RequestDeleteBody,
            Key::RequestDeleteConfirm,
        )
    };
    Question::new(
        Text::new(title).arg("name", name.clone()),
        Text::new(body).arg("name", name),
        confirm,
    )
}

/// Whether to take `name` out of `group`.
pub(super) fn remove_from_group(name: SharedString, group: SharedString) -> Question {
    Question::new(
        Text::new(Key::GroupRemoveTitle).arg("name", name.clone()),
        Text::new(Key::GroupRemoveBody)
            .arg("name", name)
            .arg("group", group),
        Key::GroupRemoveConfirm,
    )
}

/// Whether to make `name` the owner of a group.
pub(super) fn make_owner(name: SharedString) -> Question {
    Question::new(
        Text::new(Key::GroupOwnerTitle).arg("name", name.clone()),
        Text::new(Key::GroupOwnerBody).arg("name", name),
        Key::GroupOwnerConfirm,
    )
}

/// Whether to leave `group`; its owner, if it has one, can let the user
/// back in.
pub(super) fn leave_group(group: SharedString, has_owner: bool) -> Question {
    let body = if has_owner {
        Key::DmLeaveBodyRejoin
    } else {
        Key::DmLeaveBody
    };
    Question::new(
        Text::new(Key::DmLeaveTitle),
        Text::new(body).arg("name", group),
        Key::DmLeaveGroup,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_question_has_its_own_words() {
        let t = Text::new;
        let of = |key, name| Text::new(key).arg("name", name);
        for (question, title, line, confirm) in [
            (
                delete_channel("general", false),
                t(Key::ChannelDelete),
                t(Key::ChannelDeleteWarning).arg("channel", "#general"),
                Key::ChannelDelete,
            ),
            (
                delete_channel("Lounge", true),
                t(Key::ChannelDelete),
                t(Key::ChannelDeleteWarning).arg("channel", "Lounge"),
                Key::ChannelDelete,
            ),
            (
                delete_category("Games".into()),
                t(Key::CategoryDelete),
                t(Key::CategoryDeleteWarning).arg("category", "Games"),
                Key::CategoryDelete,
            ),
            (
                delete_thread("Maps".into()),
                t(Key::ThreadDeleteTitle),
                of(Key::ThreadDeleteBody, "Maps"),
                Key::ThreadDeleteConfirm,
            ),
            (
                end_poll(),
                t(Key::PollEndTitle),
                t(Key::PollEndBody),
                Key::PollEnd,
            ),
            (
                refuse_request("Kai".into(), false),
                of(Key::RequestDeleteTitle, "Kai"),
                of(Key::RequestDeleteBody, "Kai"),
                Key::RequestDeleteConfirm,
            ),
            (
                refuse_request("Kai".into(), true),
                of(Key::RequestBlockTitle, "Kai"),
                of(Key::RequestBlockBody, "Kai"),
                Key::RequestBlockConfirm,
            ),
            (
                remove_from_group("Kai".into(), "Chess".into()),
                of(Key::GroupRemoveTitle, "Kai"),
                of(Key::GroupRemoveBody, "Kai").arg("group", "Chess"),
                Key::GroupRemoveConfirm,
            ),
            (
                make_owner("Kai".into()),
                of(Key::GroupOwnerTitle, "Kai"),
                of(Key::GroupOwnerBody, "Kai"),
                Key::GroupOwnerConfirm,
            ),
            (
                leave_group("Chess".into(), true),
                t(Key::DmLeaveTitle),
                of(Key::DmLeaveBodyRejoin, "Chess"),
                Key::DmLeaveGroup,
            ),
            (
                leave_group("Chess".into(), false),
                t(Key::DmLeaveTitle),
                of(Key::DmLeaveBody, "Chess"),
                Key::DmLeaveGroup,
            ),
        ] {
            let mut want = Question::new(title, line, confirm);
            // What goes for everybody is named in bold.
            want.strong.clone_from(&question.strong);
            want.closable = question.closable;
            assert_eq!(question, want);
        }
        let named = |q: Question| (q.strong.map(|s| s.to_string()), q.closable);
        assert_eq!(
            [
                delete_channel("general", false),
                delete_channel("Lounge", true),
                delete_category("Games".into()),
                delete_thread("Maps".into()),
            ]
            .map(named),
            [
                (Some("#general".into()), true),
                (Some("Lounge".into()), true),
                (Some("Games".into()), true),
                (None, false),
            ]
        );
    }

    /// The quote is left out where there is none, and a long one is cut.
    #[test]
    fn a_message_is_shown_before_it_is_deleted() {
        let long: String = "\u{e9}".repeat(QUOTED + 1);
        let cut = format!("{}\u{2026}", "\u{e9}".repeat(QUOTED));
        for (said, quoted) in [
            (None, None),
            (Some("hello".to_owned()), Some("hello".to_owned())),
            (Some(long), Some(cut)),
        ] {
            let mut question = Question::new(
                Text::new(Key::DeleteTitle),
                Text::new(Key::DeleteBody),
                Key::ActionDelete,
            );
            question.tip = Some(Text::new(Key::DeleteShiftTip));
            question.quote = quoted.map(|text| Quote {
                author: "Kai".into(),
                text: text.into(),
            });
            assert_eq!(delete_message(said.map(|s| ("Kai".into(), s))), question);
        }
    }
}
