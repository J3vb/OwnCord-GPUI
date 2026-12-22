//! Rows the server writes from a kind alone (D-133): a one-line record with
//! an icon, a sentence and a time, drawn instead of a message. The group DM
//! events, the "pinned a message" rows and the DM call log use it. The
//! sentence is built from the row's `kind` and its data, never from its
//! `content` (the server's English fallback), and it is set as plain text,
//! so a group's name is never read as markup or mentions.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, HighlightStyle, InteractiveElement as _, InteractiveText,
    IntoElement, ParentElement as _, SharedString, Styled as _, StyledText, UnderlineStyle, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChatMessageKind, GroupEvent, MessageKind, MessageRow, UserId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::message_row::{RowLook, day_divider};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::call_minutes;

/// A call row's height: its small button and the row's padding.
const CALL_ROW_HEIGHT: f32 = 32.;

/// Where a call log row's call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallPhase {
    /// It still runs: the row can offer Join.
    Live,
    /// Everybody left.
    Ended,
}

/// What a kind row says: its icon and its sentence, and the parts of a pin
/// row's sentence that show the pinned message ("a message") and open the
/// pins panel ("pinned messages").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KindLine {
    pub(crate) icon: IconName,
    pub(crate) text: SharedString,
    pub(crate) message_link: Option<Range<usize>>,
    pub(crate) pins_link: Option<Range<usize>>,
    /// Set on a call log row.
    pub(crate) call: Option<CallPhase>,
}

/// Stand in for the links while the sentence is worded, so a translation
/// keeps its own word order.
const MESSAGE_MARK: char = '\u{E001}';
const PINS_MARK: char = '\u{E000}';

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
        message_link: None,
        pins_link: None,
        call: None,
    })
}

/// The line of a DM call log row, `None` for any other row. A call the
/// viewer was not in, once it ended, is one they missed. Words as the
/// current client's `renderRowKinds.ts`.
pub(crate) fn call_line(row: &MessageRow, who: &Who<'_>) -> Option<KindLine> {
    if row.kind != Some(MessageKind::Known(ChatMessageKind::Call)) {
        return None;
    }
    let call = row.call.as_ref()?;
    let minutes = call_minutes(call);
    let there = |me| row.author == me || call.participants.contains(&me);
    let missed = minutes.is_some() && who.me.is_some_and(|me| !there(me));
    let key = match (minutes, missed) {
        (None, _) => Key::CallRowLive,
        (Some(0), false) => Key::CallRowSeconds,
        (Some(1), false) => Key::CallRowMinute,
        (Some(_), false) => Key::CallRowMinutes,
        (Some(0), true) => Key::CallRowMissedSeconds,
        (Some(1), true) => Key::CallRowMissedMinute,
        (Some(_), true) => Key::CallRowMissedMinutes,
    };
    Some(KindLine {
        icon: if missed {
            IconName::PhoneOff
        } else {
            IconName::Phone
        },
        text: Text::new(key)
            .arg("name", who.author.to_owned())
            .arg("count", minutes.unwrap_or_default().to_string())
            .resolve(),
        message_link: None,
        pins_link: None,
        call: Some(if minutes.is_none() {
            CallPhase::Live
        } else {
            CallPhase::Ended
        }),
    })
}

/// The line of a "pinned a message" row, `None` for any other row. Words
/// as the current client's `pinRows.ts`; the author's name loses any link
/// marker so the link cannot move into it.
pub(crate) fn pin_line(row: &MessageRow, who: &Who<'_>) -> Option<KindLine> {
    if row.kind != Some(MessageKind::Known(ChatMessageKind::PinAdd)) {
        return None;
    }
    let author: String = if Some(row.author) == who.me {
        Text::new(Key::GroupYou).resolve().to_string()
    } else {
        who.author.replace([MESSAGE_MARK, PINS_MARK], "")
    };
    let sentence = Text::new(Key::PinRow)
        .arg("author", author)
        .arg("message", MESSAGE_MARK.to_string())
        .arg("pins", PINS_MARK.to_string())
        .resolve();
    let (mut text, mut message_link, mut pins_link) = (String::new(), None, None);
    for part in sentence.split_inclusive([MESSAGE_MARK, PINS_MARK]) {
        let (words, key, link) = if let Some(words) = part.strip_suffix(MESSAGE_MARK) {
            (words, Key::PinRowMessage, &mut message_link)
        } else if let Some(words) = part.strip_suffix(PINS_MARK) {
            (words, Key::PinRowPins, &mut pins_link)
        } else {
            text.push_str(part);
            continue;
        };
        text.push_str(words);
        let start = text.len();
        text.push_str(&Text::new(key).resolve());
        *link = Some(start..text.len());
    }
    Some(KindLine {
        icon: IconName::Pin,
        text: text.into(),
        message_link,
        pins_link,
        call: None,
    })
}

/// What a click on a kind row's link runs.
pub(crate) type Open = Rc<dyn Fn(&mut Window, &mut App)>;

/// The links of a kind row that work where it is drawn; the others are
/// plain text.
#[derive(Default)]
pub(crate) struct Opens {
    /// Shows the pinned message.
    pub(crate) message: Option<Open>,
    /// Opens the pins panel (the main chat).
    pub(crate) pins: Option<Open>,
}

/// A kind row's sentence with its links.
fn sentence(ix: usize, line: KindLine, opens: Opens, cx: &App) -> AnyElement {
    // In text order, as the highlights need them.
    let mut links: Vec<(Range<usize>, Open)> = line
        .message_link
        .zip(opens.message)
        .into_iter()
        .chain(line.pins_link.zip(opens.pins))
        .collect();
    if links.is_empty() {
        return line.text.into_any_element();
    }
    links.sort_by_key(|(range, _)| range.start);
    let color = Theme::of(cx).colors.text_link;
    let style = HighlightStyle {
        color: Some(color),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    let (ranges, opens): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    let text =
        StyledText::new(line.text).with_highlights(ranges.iter().map(|r| (r.clone(), style)));
    // Sized to its text, so a link sits where its words are.
    div()
        .flex()
        .min_w_0()
        .debug_selector(move || format!("kind-row-pins-{ix}"))
        .child(
            InteractiveText::new(ElementId::NamedInteger("kind-text".into(), ix as u64), text)
                .on_click(ranges, move |at, window, cx| {
                    if let Some(open) = opens.get(at) {
                        open(window, cx);
                    }
                }),
        )
        .into_any_element()
}

/// Draws one kind row `ix` of a list: an optional day divider in the
/// list's look, then the icon, the sentence, the time (the same in every
/// look) and `button` (a running call's Join).
pub(crate) fn kind_row(
    ix: usize,
    line: KindLine,
    time: SharedString,
    (day, look): (Option<SharedString>, RowLook),
    opens: Opens,
    button: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let is_call = line.call.is_some();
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
        // A call row keeps the height of its Join button, so the chat does
        // not move when the call ends.
        .when(is_call, |r| r.min_h(px(CALL_ROW_HEIGHT)))
        .text_color(c.text_muted)
        .child(div().flex_none().child(icon(line.icon).size(px(16.))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .text_size(t.text.md)
                .child(sentence(ix, line, opens, cx)),
        )
        .child(div().flex_none().text_size(t.text.xs).child(time))
        .children(button.map(|b| div().flex_none().child(b)));
    match day {
        Some(label) => div()
            .child(day_divider(label, look, t))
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
    fn a_pin_row_has_the_current_clients_words_and_its_pins_link() {
        let pin = row(ChatMessageKind::PinAdd, 2, GroupEvent::default());
        let who = |me: i64| Who {
            me: Some(u(me)),
            author: "fox",
            name_of: &|_| None,
        };
        let line = pin_line(&pin, &who(1)).unwrap();
        assert_eq!(line.icon, IconName::Pin);
        assert_eq!(
            &*line.text,
            "fox pinned a message to this channel. See all pinned messages."
        );
        assert_eq!(&line.text[line.message_link.unwrap()], "a message");
        assert_eq!(&line.text[line.pins_link.unwrap()], "pinned messages");
        let mine = pin_line(&pin, &who(2)).unwrap();
        assert!(mine.text.starts_with("You pinned"));
        // A name holding the link's stand-in cannot move the link into it.
        let odd = Who {
            author: "f\u{E000}ox",
            ..who(1)
        };
        let line = pin_line(&pin, &odd).unwrap();
        assert!(line.text.starts_with("fox pinned"));
        assert_eq!(&line.text[line.pins_link.unwrap()], "pinned messages");
        // Not a group row, and a group row is not a pin row.
        assert_eq!(say(&pin, 1), None);
        let leave = row(ChatMessageKind::GroupLeave, 2, GroupEvent::default());
        assert_eq!(pin_line(&leave, &who(1)), None);
    }

    #[test]
    fn a_call_row_says_how_long_it_lasted_or_that_it_was_missed() {
        use owncord_client::types::{CallLog, Timestamp};
        use std::sync::Arc;

        let line = |author: i64, me: i64, end: Option<&str>| {
            let mut r = row(ChatMessageKind::Call, author, GroupEvent::default());
            r.call = Some(Arc::new(CallLog {
                started_at: Timestamp("2026-12-22T10:00:00Z".into()),
                ended_at: end.map(|e| Timestamp(format!("2026-12-22T10:{e}Z"))),
                participants: vec![u(author), u(4)],
            }));
            let who = Who {
                me: Some(u(me)),
                author: "fox",
                name_of: &|_| None,
            };
            let l = call_line(&r, &who).unwrap();
            (
                l.text.to_string(),
                l.icon == IconName::PhoneOff,
                l.call == Some(CallPhase::Live),
            )
        };
        let said = |text: &str, missed, live| (text.to_owned(), missed, live);
        assert_eq!(line(2, 1, None), said("fox started a call", false, true));
        assert_eq!(
            line(2, 4, Some("01:10")),
            said("fox started a call that lasted 1 minute", false, false)
        );
        assert_eq!(
            line(2, 2, Some("05:00")),
            said("fox started a call that lasted 5 minutes", false, false)
        );
        assert_eq!(
            line(2, 1, Some("00:07")),
            said(
                "You missed a call from fox that lasted a few seconds",
                true,
                false
            )
        );
        // No data, no call row: the server's own text shows as a message.
        let bare = row(ChatMessageKind::Call, 2, GroupEvent::default());
        assert!(
            call_line(
                &bare,
                &Who {
                    me: None,
                    author: "fox",
                    name_of: &|_| None
                }
            )
            .is_none()
        );
    }

    #[test]
    fn other_rows_are_not_kind_rows() {
        let mut plain = row(ChatMessageKind::GroupLeave, 2, GroupEvent::default());
        plain.kind = None;
        assert_eq!(say(&plain, 1), None);
    }
}
