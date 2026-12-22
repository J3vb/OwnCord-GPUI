//! Rows the server writes from a kind alone (D-133): a one-line record with
//! an icon, a sentence and a time, drawn instead of a message. The group DM
//! events, the "pinned a message" rows, a DM's call log and the "joined"
//! rows use it. The sentence is built from the row's `kind` and its data,
//! never from its `content` (the server's English fallback), and it is set
//! as plain text, so a group's name is never read as markup or mentions.
//! Only a kind this build does not know shows the fallback.
//!
//! Words and looks as J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/renderRowKinds.ts` and
//! `welcomeRows.ts`.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, HighlightStyle, InteractiveElement as _, InteractiveText,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, UnderlineStyle, Window, div, px,
};
use owncord_client::types::{ChatMessageKind, GroupEvent, MessageKind, MessageRow, UserId};
use owncord_ui::components::{Avatar, under_dividers};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::parse_rfc3339;

/// What a kind row says: its icon and its sentence, and the part of the
/// sentence that opens the pins panel (a pin row's "pinned messages").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KindLine {
    pub(crate) icon: IconName,
    pub(crate) text: SharedString,
    pub(crate) pins_link: Option<Range<usize>>,
    pub(crate) look: Look,
    pub(crate) offer: Option<Offer>,
}

/// How a kind row is coloured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    /// All muted: a group event or a pin.
    Quiet,
    /// A green icon: a call, or a kind this build does not know.
    Green,
    /// All red: a missed call.
    Missed,
    /// The joiner's avatar instead of an icon, and normal text.
    Welcome(SharedString),
}

/// The button a kind row may show, where the viewer can use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Join the live call.
    Join,
    /// Wave at the new member.
    Wave,
}

/// Stands in for a link while the sentence is worded, so a translation
/// keeps its own word order.
const LINK_MARK: char = '\u{E000}';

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
        pins_link: None,
        look: Look::Quiet,
        offer: None,
    })
}

/// The line of a DM's call log row, `None` for any other row and for one
/// without its call. An ended call reads "lasted ..." to its starter and to
/// everyone who was in it, and "You missed a call" to the others.
pub(crate) fn call_line(row: &MessageRow, who: &Who<'_>) -> Option<KindLine> {
    if row.kind != Some(MessageKind::Known(ChatMessageKind::Call)) {
        return None;
    }
    let call = row.call.as_deref()?;
    let was_in = |me: UserId| me == row.author || call.participants.contains(&me);
    let name = who.author.to_owned();
    let Some(ended) = &call.ended_at else {
        return Some(KindLine {
            icon: IconName::Phone,
            text: Text::new(Key::CallRowLive).arg("name", name).resolve(),
            pins_link: None,
            look: Look::Green,
            offer: Some(Offer::Join),
        });
    };
    let missed = !who.me.is_some_and(was_in);
    let seconds = parse_rfc3339(ended)
        .zip(parse_rfc3339(&call.started_at))
        .map_or(0, |(end, start)| end.saturating_sub(start));
    let key = match (seconds / 60, missed) {
        (..1, false) => Key::CallRowSeconds,
        (1, false) => Key::CallRowMinute,
        (_, false) => Key::CallRowMinutes,
        (..1, true) => Key::CallRowMissedSeconds,
        (1, true) => Key::CallRowMissedMinute,
        (_, true) => Key::CallRowMissedMinutes,
    };
    Some(KindLine {
        icon: if missed {
            IconName::PhoneOff
        } else {
            IconName::Phone
        },
        text: Text::new(key)
            .arg("name", name)
            .arg("count", (seconds / 60).to_string())
            .resolve(),
        pins_link: None,
        look: if missed { Look::Missed } else { Look::Green },
        offer: None,
    })
}

/// The line of a "joined the server" row, `None` for any other row. The
/// greeting follows the row's id, so every client shows the same one.
pub(crate) fn welcome_line(row: &MessageRow, who: &Who<'_>) -> Option<KindLine> {
    if row.kind != Some(MessageKind::Known(ChatMessageKind::MemberJoin)) {
        return None;
    }
    let greeting = match row.server_id()?.get().unsigned_abs() % 5 {
        0 => Key::Welcome0,
        1 => Key::Welcome1,
        2 => Key::Welcome2,
        3 => Key::Welcome3,
        _ => Key::Welcome4,
    };
    let name = who.author.to_owned();
    Some(KindLine {
        icon: IconName::ArrowRight,
        text: Text::new(greeting).arg("name", name.clone()).resolve(),
        pins_link: None,
        look: Look::Welcome(name.into()),
        offer: (who.me != Some(row.author)).then_some(Offer::Wave),
    })
}

/// The line of a server row this build has no words for: the server's own
/// sentence, as plain text.
pub(crate) fn fallback_line(row: &MessageRow) -> KindLine {
    KindLine {
        icon: IconName::ArrowRight,
        text: row.content.to_string().into(),
        pins_link: None,
        look: Look::Green,
        offer: None,
    }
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
        who.author.replace(LINK_MARK, "")
    };
    let sentence = Text::new(Key::PinRow)
        .arg("author", author)
        .arg("message", Text::new(Key::PinRowMessage).resolve())
        .arg("pins", LINK_MARK.to_string())
        .resolve();
    let label = Text::new(Key::PinRowPins).resolve();
    let at = sentence.find(LINK_MARK);
    let text = sentence.replacen(LINK_MARK, &label, 1);
    Some(KindLine {
        icon: IconName::Pin,
        text: text.into(),
        pins_link: at.map(|at| at..at + label.len()),
        look: Look::Quiet,
        offer: None,
    })
}

/// Opens the pins panel from a kind row's link.
pub(crate) type OpenPins = OnClick;

/// What a kind row's button or link does.
pub(crate) type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// A kind row's sentence; its pins link is a link only when `open_pins`
/// is given (the main chat), else plain text.
fn sentence(ix: usize, line: KindLine, open_pins: Option<OpenPins>, cx: &App) -> AnyElement {
    let (Some(range), Some(open)) = (line.pins_link.clone(), open_pins) else {
        return line.text.into_any_element();
    };
    let link = Theme::of(cx).colors.text_link;
    let text = StyledText::new(line.text).with_highlights([(
        range.clone(),
        HighlightStyle {
            color: Some(link),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(link),
                wavy: false,
            }),
            ..HighlightStyle::default()
        },
    )]);
    // Sized to its text, so the link sits at its end.
    div()
        .flex()
        .min_w_0()
        .debug_selector(move || format!("kind-row-pins-{ix}"))
        .child(
            InteractiveText::new(ElementId::NamedInteger("kind-text".into(), ix as u64), text)
                .on_click(vec![range], move |_, window, cx| open(window, cx)),
        )
        .into_any_element()
}

/// The small button of a kind row; without `on_click` it is switched off.
/// `name` is what tests find it by.
pub(crate) fn offer_button(
    ix: usize,
    name: &'static str,
    offer: Offer,
    label: Text,
    on_click: Option<OnClick>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let button = div()
        .id((name, ix))
        .debug_selector(move || format!("{name}-{ix}"))
        .flex_none()
        .py(px(2.))
        .rounded(px(4.))
        .text_size(t.text.xs)
        .child(label.resolve());
    let button = match offer {
        Offer::Join => button.px(px(10.)).bg(c.success_fill).text_color(c.on_fill),
        Offer::Wave => button
            .px(px(8.))
            .border_1()
            .border_color(c.border)
            .bg(c.bg_secondary)
            .text_color(if on_click.is_some() {
                c.text_normal
            } else {
                c.text_muted
            }),
    };
    match on_click {
        Some(f) => button
            .cursor_pointer()
            .hover(move |s| match offer {
                Offer::Join => s,
                Offer::Wave => s.bg(c.bg_hover),
            })
            .on_click(move |_, window, cx| f(window, cx))
            .into_any_element(),
        None => button.into_any_element(),
    }
}

/// Draws one kind row `ix` of a list: an optional day divider, then the
/// icon, the sentence, its `button` and the time.
pub(crate) fn kind_row(
    ix: usize,
    line: KindLine,
    time: SharedString,
    (day, new_line): (Option<SharedString>, bool),
    open_pins: Option<OpenPins>,
    button: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let (lead, text) = match &line.look {
        Look::Quiet => (c.text_muted, c.text_muted),
        Look::Green => (c.green, c.text_muted),
        Look::Missed => (c.text_danger, c.text_danger),
        Look::Welcome(_) => (c.text_normal, c.text_normal),
    };
    let lead = match &line.look {
        Look::Welcome(name) => Avatar::new(name.clone(), px(24.)).into_any_element(),
        _ => icon(line.icon)
            .size(px(16.))
            .text_color(lead)
            .into_any_element(),
    };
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
        .child(div().flex_none().child(lead))
        .child(
            div()
                .min_w_0()
                .flex()
                .text_size(t.text.md)
                .text_color(text)
                .child(sentence(ix, line, open_pins, cx)),
        )
        .children(button)
        .child(div().flex_1())
        .child(div().flex_none().text_size(t.text.xs).child(time));
    under_dividers(row, day, new_line, t)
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
        use owncord_client::types::CallRow;
        use std::sync::Arc;
        let call = |ended: Option<&str>, participants: &[i64]| {
            let mut r = row(ChatMessageKind::Call, 2, GroupEvent::default());
            r.call = Some(Arc::new(CallRow {
                started_at: Arc::from("2026-12-22T10:00:00Z"),
                ended_at: ended.map(Arc::from),
                participants: participants.iter().map(|n| u(*n)).collect(),
            }));
            r
        };
        let line = |r: &MessageRow, me: i64| {
            let who = Who {
                me: Some(u(me)),
                author: "fox",
                name_of: &|_| None,
            };
            let l = call_line(r, &who).unwrap();
            (l.text.to_string(), l.look, l.offer)
        };
        let live = call(None, &[2]);
        assert_eq!(
            line(&live, 1),
            (
                "fox started a call".to_owned(),
                Look::Green,
                Some(Offer::Join)
            )
        );
        let five = call(Some("2026-12-22T10:05:59Z"), &[2, 3]);
        let lasted = "fox started a call that lasted 5 minutes";
        // The starter and whoever was in it.
        assert_eq!(line(&five, 2), (lasted.to_owned(), Look::Green, None));
        assert_eq!(line(&five, 3).0, lasted);
        assert_eq!(
            line(&five, 1),
            (
                "You missed a call from fox that lasted 5 minutes".to_owned(),
                Look::Missed,
                None
            )
        );
        let one = call(Some("2026-12-22T10:01:00Z"), &[2]);
        assert!(line(&one, 2).0.ends_with("lasted 1 minute"));
        assert!(line(&one, 1).0.ends_with("lasted 1 minute"));
        // Shorter than a minute, and a clock that went back.
        for end in ["2026-12-22T10:00:59Z", "2026-12-22T09:00:00Z"] {
            let short = call(Some(end), &[2]);
            assert!(line(&short, 2).0.ends_with("lasted a few seconds"));
        }
    }

    #[test]
    fn a_welcome_row_keeps_its_greeting_and_offers_no_wave_to_the_joiner() {
        let who = |me: i64| Who {
            me: Some(u(me)),
            author: "fox",
            name_of: &|_| None,
        };
        let join = row(ChatMessageKind::MemberJoin, 2, GroupEvent::default());
        // The fixture's message is id 1.
        let line = welcome_line(&join, &who(1)).unwrap();
        assert_eq!(&*line.text, "Welcome, fox. We hope you brought snacks.");
        assert_eq!(line.offer, Some(Offer::Wave));
        assert_eq!(welcome_line(&join, &who(2)).unwrap().offer, None);
    }

    #[test]
    fn other_rows_are_not_kind_rows() {
        let mut plain = row(ChatMessageKind::GroupLeave, 2, GroupEvent::default());
        plain.kind = None;
        assert_eq!(say(&plain, 1), None);
    }
}
