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
    AnyElement, App, ElementId, FontWeight, HighlightStyle, InteractiveElement as _,
    InteractiveText, IntoElement, MouseMoveEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, UnderlineStyle, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChatMessageKind, GroupEvent, MessageKind, MessageRow, UserId};
use owncord_services::Spot;
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::message_row::{RowLook, under_dividers};
use owncord_ui::{Key, PressLink, Text, Theme, link_stops};
use owncord_viewmodel::call_minutes;

use super::rich::NameIndex;

/// The height of a call's row, live or ended: with its button or without, so
/// the chat does not move when the call ends.
const CALL_ROW_HEIGHT: f32 = 32.;

/// What a kind row says: its icon and its sentence, and the parts of a pin
/// row's sentence that show the pinned message ("a message") and open the
/// pins panel ("pinned messages").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KindLine {
    pub(crate) icon: IconName,
    pub(crate) text: SharedString,
    pub(crate) message_link: Option<Range<usize>>,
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
    Welcome(UserId, SharedString),
}

/// The button a kind row may show, where the viewer can use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Join the live call.
    Join,
    /// Wave at the new member.
    Wave,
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
    let Some(minutes) = call_minutes(call) else {
        return Some(KindLine {
            icon: IconName::Phone,
            text: Text::new(Key::CallRowLive).arg("name", name).resolve(),
            message_link: None,
            pins_link: None,
            look: Look::Green,
            offer: Some(Offer::Join),
        });
    };
    let missed = !who.me.is_some_and(was_in);
    let key = match (minutes, missed) {
        (0, false) => Key::CallRowSeconds,
        (1, false) => Key::CallRowMinute,
        (_, false) => Key::CallRowMinutes,
        (0, true) => Key::CallRowMissedSeconds,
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
            .arg("count", minutes.to_string())
            .resolve(),
        message_link: None,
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
        message_link: None,
        pins_link: None,
        look: Look::Welcome(row.author, name.into()),
        offer: (who.me != Some(row.author)).then_some(Offer::Wave),
    })
}

/// The line of a server row this build has no words for: the server's own
/// sentence, as plain text.
pub(crate) fn fallback_line(row: &MessageRow) -> KindLine {
    KindLine {
        icon: IconName::ArrowRight,
        text: row.content.to_string().into(),
        message_link: None,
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
        icon: IconName::MapPin,
        text: text.into(),
        message_link,
        pins_link,
        look: Look::Quiet,
        offer: None,
    })
}

/// What a click on a kind row's link or button runs.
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
fn sentence(
    ix: usize,
    line: KindLine,
    opens: Opens,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // In text order, as the highlights need them.
    let mut links: Vec<(Range<usize>, Open)> = line
        .message_link
        .zip(opens.message)
        .into_iter()
        .chain(line.pins_link.zip(opens.pins))
        .collect();
    if links.is_empty() {
        return div().min_w_0().child(line.text).into_any_element();
    }
    links.sort_by_key(|(range, _)| range.start);
    let (ranges, opens): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    // Bold in the text's colour, underlined under the mouse, as the current
    // client's `.pr-link`.
    let over = window.use_keyed_state(
        ElementId::NamedInteger("kind-over".into(), ix as u64),
        cx,
        |_, _| None::<usize>,
    );
    let color = Theme::of(cx).colors.text_normal;
    let on = *over.read(cx);
    let underline = UnderlineStyle {
        thickness: px(1.),
        color: Some(color),
        wavy: false,
    };
    let styles = ranges.iter().enumerate().map(|(n, range)| {
        let style = HighlightStyle {
            color: Some(color),
            font_weight: Some(FontWeight::SEMIBOLD),
            underline: (on == Some(n)).then_some(underline),
            ..HighlightStyle::default()
        };
        (range.clone(), style)
    });
    let text = StyledText::new(line.text).with_highlights(styles);
    let under = ranges.clone();
    let follow = move |at: Option<usize>, _: MouseMoveEvent, _: &mut Window, cx: &mut App| {
        let on = at.and_then(|at| under.iter().position(|r| r.contains(&at)));
        if *over.read(cx) != on {
            over.update(cx, |o, cx| {
                *o = on;
                cx.notify();
            });
        }
    };
    let press: PressLink = Rc::new(move |at, window, cx| {
        if let Some(open) = opens.get(at) {
            open(window, cx);
        }
    });
    let id = ElementId::NamedInteger("kind-text".into(), ix as u64);
    let stops = link_stops(&id, &ranges, text.layout(), &press, window, cx);
    // Sized to its text, so a link sits where its words are.
    div()
        .relative()
        .min_w_0()
        .debug_selector(move || format!("kind-row-pins-{ix}"))
        .child(
            div().min_w_0().child(
                InteractiveText::new(id, text)
                    .on_hover(follow)
                    .on_click(ranges, move |at, window, cx| press(at, window, cx)),
            ),
        )
        .children(stops)
        .into_any_element()
}

/// The small button of a kind row; without `on_click` it is switched off.
/// `name` is what tests find it by.
pub(crate) fn offer_button(
    ix: usize,
    name: &'static str,
    offer: Offer,
    label: Text,
    on_click: Option<Open>,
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
        Some(f) => owncord_ui::pressable(button, cx)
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

/// Draws one kind row `ix` of a list: an optional day divider in the
/// list's look, then the icon, the sentence, its `button` and the time
/// (the same in every look).
pub(crate) fn kind_row(
    (ix, names): (usize, &NameIndex),
    (line, opens): (KindLine, Opens),
    (time, full): (SharedString, Option<SharedString>),
    (day, new_line, look): (Option<SharedString>, Option<SharedString>, RowLook),
    button: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let (lead, text) = match &line.look {
        Look::Quiet => (c.text_muted, c.text_muted),
        Look::Green => (c.text_positive, c.text_muted),
        Look::Missed => (c.text_danger, c.text_danger),
        Look::Welcome(..) => (c.text_normal, c.text_normal),
    };
    let lead = match &line.look {
        Look::Welcome(user, name) => Avatar::new(name.clone(), px(24.))
            .picture(names.picture(*user, Spot("welcome", ix as i64)))
            .into_any_element(),
        _ => icon(line.icon)
            .size(px(16.))
            .text_color(lead)
            .into_any_element(),
    };
    let is_call = matches!(line.look, Look::Green | Look::Missed);
    let row = div()
        .id(ElementId::NamedInteger("kind-row".into(), ix as u64))
        .debug_selector(move || format!("kind-row-{ix}"))
        .w_full()
        .pl(t.space.s4)
        .pr(t.layout.message_content_right)
        // Not a margin: the list does not count an item's own (G-671).
        .pt(t.layout.message_group_spacing + px(4.))
        .pb(px(4.))
        .flex()
        .items_center()
        .gap(t.space.s3)
        .when(is_call, |r| {
            r.min_h(t.layout.message_group_spacing + px(CALL_ROW_HEIGHT))
        })
        .text_color(c.text_muted)
        .child(div().flex_none().child(lead))
        .child(
            // No flex row: its text would keep to one line.
            div()
                .debug_selector(move || format!("kind-text-{ix}"))
                .min_w_0()
                // A call's row keeps the larger text: smaller, a narrow list
                // wraps it into another height when the call ends.
                .text_size(if is_call { t.text.md } else { t.text.sm })
                .text_color(text)
                .child(sentence(ix, line, opens, window, cx)),
        )
        .children(button)
        .child(div().flex_1())
        .child(
            div()
                .id(ElementId::NamedInteger("kind-time".into(), ix as u64))
                .debug_selector(move || format!("kind-time-{ix}"))
                .flex_none()
                .text_size(t.text.xs)
                .when_some(full, |d, full| d.tooltip(owncord_ui::kit::tooltip(full)))
                .child(time),
        );
    under_dividers(row, day, new_line.as_deref(), look, cx)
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
        assert_eq!(line.icon, IconName::MapPin);
        assert_eq!(
            &*line.text,
            "fox pinned a message to this channel. See all pinned messages."
        );
        assert_eq!(line.text.get(line.message_link.unwrap()), Some("a message"));
        assert_eq!(
            line.text.get(line.pins_link.unwrap()),
            Some("pinned messages")
        );
        let mine = pin_line(&pin, &who(2)).unwrap();
        assert!(mine.text.starts_with("You pinned"));
        // A name holding the link's stand-in cannot move the link into it.
        let odd = Who {
            author: "f\u{E000}ox",
            ..who(1)
        };
        let line = pin_line(&pin, &odd).unwrap();
        assert!(line.text.starts_with("fox pinned"));
        assert_eq!(
            line.text.get(line.pins_link.unwrap()),
            Some("pinned messages")
        );
        // Not a group row, and a group row is not a pin row.
        assert_eq!(say(&pin, 1), None);
        let leave = row(ChatMessageKind::GroupLeave, 2, GroupEvent::default());
        assert_eq!(pin_line(&leave, &who(1)), None);
    }

    #[test]
    fn a_call_row_says_how_long_it_lasted_or_that_it_was_missed() {
        use owncord_client::types::{CallLog, Timestamp};
        use std::sync::Arc;
        let call = |ended: Option<&str>, participants: &[i64]| {
            let mut r = row(ChatMessageKind::Call, 2, GroupEvent::default());
            r.call = Some(Arc::new(CallLog {
                started_at: Timestamp("2026-12-22T10:00:00Z".into()),
                ended_at: ended.map(|e| Timestamp(e.into())),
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
