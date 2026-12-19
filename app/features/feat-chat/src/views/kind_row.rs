//! Rows the server writes from a kind alone (D-133): a one-line record with
//! an icon, a sentence and a time, drawn instead of a message. The group DM
//! events are the first users; the pin rows plug into [`line_of`] the same
//! way. The sentence is built from the row's `kind` and its data, never from
//! its `content` (the server's English fallback), and it is set as plain
//! text, so a group's name is never read as markup or mentions.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use owncord_client::types::{ChatMessageKind, GroupEvent, MessageKind, MessageRow, UserId};
use owncord_ui::components::day_divider;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};

/// What a kind row says: its icon and its sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KindLine {
    pub(crate) icon: IconName,
    pub(crate) text: SharedString,
}

/// The names a kind row's sentence needs.
pub(crate) struct Who<'a> {
    /// The viewer, whom a sentence calls "You".
    pub(crate) me: Option<UserId>,
    /// The row's author as the list names them.
    pub(crate) author: &'a str,
    /// A user's name from the DM's own people, then the member list;
    /// `None` when nobody knows them.
    pub(crate) name_of: &'a dyn Fn(UserId) -> Option<SharedString>,
}

/// The line of a kind row of a group DM, `None` for any other row (which is
/// then drawn as a message). Words as the current client's `groupRows.ts`.
pub(crate) fn group_line(row: &MessageRow, who: &Who<'_>) -> Option<KindLine> {
    let Some(MessageKind::Known(kind)) = row.kind else {
        return None;
    };
    let event = row.group_event.as_ref();
    let author: SharedString = if Some(row.author) == who.me {
        Text::new(Key::GroupYou).resolve()
    } else {
        SharedString::from(who.author.to_owned())
    };
    let target = |event: Option<&GroupEvent>| -> SharedString {
        match event.and_then(|e| e.target_user_id) {
            None => Text::new(Key::GroupUnknownUser).resolve(),
            Some(user) if Some(user) == who.me => Text::new(Key::GroupYou).resolve(),
            Some(user) => {
                (who.name_of)(user).unwrap_or_else(|| Text::new(Key::GroupUnknownUser).resolve())
            }
        }
    };
    let (icon, text) = match kind {
        ChatMessageKind::GroupAdd => (
            IconName::UserPlus,
            Text::new(Key::GroupAdd)
                .arg("author", author)
                .arg("target", target(event)),
        ),
        ChatMessageKind::GroupRemove => (
            IconName::X,
            Text::new(Key::GroupRemove)
                .arg("author", author)
                .arg("target", target(event)),
        ),
        ChatMessageKind::GroupLeave => (
            IconName::LogOut,
            Text::new(Key::GroupLeave).arg("author", author),
        ),
        ChatMessageKind::GroupRename => {
            let name = event.and_then(|e| e.name.as_deref()).unwrap_or_default();
            let text = if name.is_empty() {
                Text::new(Key::GroupRenameCleared).arg("author", author)
            } else {
                Text::new(Key::GroupRename)
                    .arg("author", author)
                    .arg("name", name.to_owned())
            };
            (IconName::Pencil, text)
        }
        ChatMessageKind::GroupIcon => {
            let removed = event.and_then(|e| e.icon_removed) == Some(true);
            (
                IconName::Image,
                Text::new(if removed {
                    Key::GroupIconRemoved
                } else {
                    Key::GroupIcon
                })
                .arg("author", author),
            )
        }
        _ => return None,
    };
    Some(KindLine {
        icon,
        text: text.resolve(),
    })
}

/// Draws one kind row `ix` of a list: an optional day divider, then the
/// icon, the sentence and the time.
pub(crate) fn kind_row(
    ix: usize,
    line: KindLine,
    time: SharedString,
    day: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let row = div()
        .id(ElementId::NamedInteger("kind-row".into(), ix as u64))
        .debug_selector(move || format!("kind-row-{ix}"))
        .w_full()
        .pl(t.space.s4)
        .pr(t.layout.message_content_right)
        .py(px(4.))
        .mt(t.layout.message_group_spacing)
        .flex()
        .items_center()
        .gap(t.space.s3)
        .text_color(c.text_muted)
        .child(div().flex_none().child(icon(line.icon).size(px(16.))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(t.text.md)
                .child(line.text),
        )
        .child(div().flex_none().text_size(t.text.xs).child(time));
    match day {
        Some(label) => div()
            .child(day_divider(label, t))
            .child(row)
            .into_any_element(),
        None => row.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use owncord_viewmodel::fixtures;

    use super::*;

    fn u(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn row(kind: ChatMessageKind, author: i64, event: GroupEvent) -> MessageRow {
        (*fixtures::group_row(7, 1, author, kind, event)).clone()
    }

    fn say(row: &MessageRow, me: i64) -> Option<String> {
        let names = |user: UserId| match user.get() {
            3 => Some(SharedString::from("heron")),
            _ => None,
        };
        let author = &*row.author_name;
        group_line(
            row,
            &Who {
                me: Some(u(me)),
                author,
                name_of: &names,
            },
        )
        .map(|l| l.text.to_string())
    }

    fn target(n: i64) -> GroupEvent {
        GroupEvent {
            target_user_id: Some(u(n)),
            ..GroupEvent::default()
        }
    }

    #[test]
    fn each_group_kind_has_the_current_clients_words() {
        let add = row(ChatMessageKind::GroupAdd, 2, target(3));
        assert_eq!(
            say(&add, 1).as_deref(),
            Some("fox added heron to the group")
        );
        // The viewer is "You", as the author and as the target.
        assert_eq!(
            say(&add, 2).as_deref(),
            Some("You added heron to the group")
        );
        let me = row(ChatMessageKind::GroupAdd, 2, target(1));
        assert_eq!(say(&me, 1).as_deref(), Some("fox added You to the group"));
        // Someone nobody knows, and a row without its event data.
        let stranger = row(ChatMessageKind::GroupRemove, 2, target(9));
        assert_eq!(
            say(&stranger, 1).as_deref(),
            Some("fox removed Unknown user from the group")
        );
        let bare = row(ChatMessageKind::GroupRemove, 2, GroupEvent::default());
        assert_eq!(
            say(&bare, 1).as_deref(),
            Some("fox removed Unknown user from the group")
        );
        let leave = row(ChatMessageKind::GroupLeave, 3, GroupEvent::default());
        assert_eq!(say(&leave, 1).as_deref(), Some("heron left the group"));
        let icon = |removed: Option<bool>| {
            row(
                ChatMessageKind::GroupIcon,
                2,
                GroupEvent {
                    icon_removed: removed,
                    ..GroupEvent::default()
                },
            )
        };
        assert_eq!(
            say(&icon(Some(true)), 1).as_deref(),
            Some("fox removed the group icon")
        );
        assert_eq!(
            say(&icon(Some(false)), 1).as_deref(),
            Some("fox changed the group icon")
        );
        assert_eq!(
            say(&icon(None), 1).as_deref(),
            Some("fox changed the group icon")
        );
    }

    #[test]
    fn a_rename_says_the_name_or_that_it_was_removed_and_never_parses_it() {
        let rename = |name: Option<&str>| {
            row(
                ChatMessageKind::GroupRename,
                2,
                GroupEvent {
                    name: name.map(str::to_owned),
                    ..GroupEvent::default()
                },
            )
        };
        assert_eq!(
            say(&rename(Some("Trip *2026* <@3> @everyone")), 1).as_deref(),
            Some("fox changed the group name: Trip *2026* <@3> @everyone")
        );
        assert_eq!(
            say(&rename(Some("")), 1).as_deref(),
            Some("fox removed the group name"),
            "a cleared name"
        );
        assert_eq!(
            say(&rename(None), 1).as_deref(),
            Some("fox removed the group name")
        );
    }

    #[test]
    fn other_rows_are_not_kind_rows() {
        let mut plain = row(ChatMessageKind::GroupLeave, 2, GroupEvent::default());
        plain.kind = None;
        assert_eq!(say(&plain, 1), None);
        // A kind this line does not word (a pin) is left to its own lane.
        let pin = row(ChatMessageKind::PinAdd, 2, GroupEvent::default());
        assert_eq!(say(&pin, 1), None);
    }
}
