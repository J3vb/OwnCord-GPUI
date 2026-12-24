//! The hover bar, reactions, the emoji picker and reply.

use super::*;

/// The hover bar's quick reaction reacts; Reply on someone else's message
/// opens the reply bar, and Enter sends the reply with its target and
/// closes the bar (UI-25, UI-26).
#[gpui::test]
fn the_hover_bar_reacts_and_replies(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-quick-0-9");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(9),
            MessageAction::React {
                emoji: "\u{1F44D}".into(),
                action: owncord_client::types::ReactionAction::Add,
            },
        )]
    );
    assert!(vcx.debug_bounds("reply-bar").is_none());
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    assert!(vcx.debug_bounds("reply-bar").is_some());
    // The ping toggle turns the mention off.
    click(&mut vcx, "reply-ping");
    vcx.simulate_input("sure");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        *sent.replies.borrow(),
        [(
            ch(fixtures::GENERAL),
            "sure".to_owned(),
            ReplyTo {
                id: row_id(9),
                ping: false,
            },
        )]
    );
    assert!(sent.sends.borrow().is_empty(), "sent as a reply only");
    assert!(vcx.debug_bounds("reply-bar").is_none());
}

/// Only the row under the pointer has a bar (a bar per row made every frame
/// of a scroll slower), and its More menu stays open and works when the
/// pointer leaves the row.
#[gpui::test]
fn only_the_hovered_row_builds_a_bar_and_its_menu_keeps_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let drawn = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).is_some();
    hover(&mut vcx, "composer");
    assert!(!drawn(&mut vcx, "hover-bar"), "no row under the pointer");

    hover(&mut vcx, "message-row-9");
    assert!(drawn(&mut vcx, "hover-reply-9"));
    assert!(!drawn(&mut vcx, "hover-reply-7"));
    hover(&mut vcx, "message-row-7");
    assert!(drawn(&mut vcx, "hover-reply-7"));
    assert!(!drawn(&mut vcx, "hover-reply-9"), "the bar moved along");

    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-more");
    hover(&mut vcx, "composer");
    // The pointer is off the row, and the menu still works: Reply comes
    // after the reactions and Add Reaction.
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    let replying = vcx.read_entity(&shell, |s, cx| s.replying(cx).map(|r| r.message));
    assert_eq!(replying, Some(row_id(9)));
    assert!(!drawn(&mut vcx, "hover-bar"), "the menu closed");
}

/// The message list is drawn again only when it is told, so the pointer
/// alone must do that on rows that start a group too (fixture rows come in
/// turns of two: the even ones start one).
#[gpui::test]
fn the_bar_follows_the_pointer_over_rows_that_start_a_group(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let drawn = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).is_some();
    hover(&mut vcx, "composer");
    hover(&mut vcx, "message-row-8");
    assert!(drawn(&mut vcx, "hover-reply-8"));
    hover(&mut vcx, "message-row-6");
    assert!(drawn(&mut vcx, "hover-reply-6"));
    assert!(!drawn(&mut vcx, "hover-reply-8"), "the bar moved along");
    hover(&mut vcx, "composer");
    assert!(
        !drawn(&mut vcx, "hover-bar"),
        "the bar left with the pointer"
    );
}

/// React opens the picker (every category, no Recent yet); a search finds
/// the emoji by name, a click reacts and closes the picker, and the pick
/// then leads the Recent row and the quick reactions (UI-27).
#[gpui::test]
fn the_picker_reacts_and_remembers_the_pick(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.message()),
        Some(row_id(9))
    );
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings()),
        [
            "smileys",
            "people",
            "nature",
            "food",
            "travel",
            "activities",
            "objects",
            "symbols",
            "flags"
        ]
    );
    assert!(vcx.debug_bounds("emoji-0").is_some());

    vcx.simulate_input("eyes");
    vcx.run_until_parked();
    let shown = vcx.read_entity(&picker, |p, _| p.shown());
    assert_eq!(&*shown[0], "\u{1F440}");
    assert!(
        vcx.read_entity(&picker, |p, _| p.headings()).is_empty(),
        "hits only"
    );
    click(&mut vcx, "emoji-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react("\u{1F440}", Add))]
    );
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    assert!(vcx.debug_bounds("emoji-picker").is_none());

    // The pick is first in Recent and among the quick reactions.
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(
        sent.actions.borrow()[1],
        (ch(fixtures::GENERAL), row_id(7), react("\u{1F440}", Add))
    );
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-react-7");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(vcx.read_entity(&picker, |p, _| p.headings())[0], "recent");
    assert_eq!(&*vcx.read_entity(&picker, |p, _| p.shown())[0], "\u{1F440}");
}

/// Escape closes the picker before anything else; Shift keeps it open for
/// several picks, and Enter picks the first emoji shown.
#[gpui::test]
fn the_picker_closes_on_escape_and_shift_keeps_it_open(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    assert!(
        vcx.debug_bounds("reply-bar").is_some(),
        "only the picker closed"
    );
    // The composer has the keys again: typing lands there, and a second
    // Escape drops the reply.
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "x");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());

    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let b = bounds(&mut vcx, "emoji-1");
    vcx.simulate_click(b.center(), gpui::Modifiers::shift());
    vcx.run_until_parked();
    assert!(
        vcx.read_entity(&shell, |s, _| s.reaction_picker().is_some()),
        "kept open"
    );
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings())[0],
        "recent",
        "the pick joins Recent at once"
    );
    vcx.simulate_input("thumbsup");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    let got: Vec<_> = sent.actions.borrow().iter().map(|a| a.2.clone()).collect();
    assert_eq!(got, [react("\u{1F603}", Add), react("\u{1F44D}", Add)]);
}

/// The + chip after a message's reactions opens the picker; on a message
/// at the server's 20-emoji cap a new emoji sends nothing, while one it
/// already has still toggles.
/// Hovering a chip names who reacted, the viewer first; the names are read
/// once per count, and again when the count changes (UI-27).
#[gpui::test]
fn a_chip_tooltip_names_who_reacted(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, ReactionUser, Rev, UserId};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let who = |id: i64, name: &str| ReactionUser {
        id: UserId::new(id).unwrap(),
        username: name.to_owned(),
    };
    *sent.reaction_users.borrow_mut() =
        vec![who(2, "fox-handle"), who(1, "owl-handle"), who(99, "gone")];
    let set_count = |vcx: &mut VisualTestContext, count: u32, rev: u64| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
        row.reactions = Arc::from(vec![Reaction {
            emoji: Arc::from("👍"),
            count,
            me: true,
        }]);
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::MessageReplaced {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            row: Arc::new(row),
                        }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    let show_tip = |vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(gpui::point(px(5.), px(5.)), None, gpui::Modifiers::none());
        vcx.run_until_parked();
        hover(vcx, "reaction-chip-0");
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
    };
    set_count(&mut vcx, 3, 2);
    show_tip(&mut vcx);
    assert!(vcx.debug_bounds("reaction-tooltip").is_some());
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.reaction_tooltip(cx))
            .as_deref(),
        Some("owl (you), fox and gone reacted with :+1:")
    );
    assert_eq!(
        *sent.reaction_reads.borrow(),
        [(row_id(9), "👍".to_owned())]
    );

    // The same count is not read again; a new one is.
    show_tip(&mut vcx);
    assert_eq!(sent.reaction_reads.borrow().len(), 1);
    set_count(&mut vcx, 4, 3);
    show_tip(&mut vcx);
    assert_eq!(sent.reaction_reads.borrow().len(), 2);
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.reaction_tooltip(cx))
            .as_deref(),
        Some("owl (you), fox, gone and 1 other reacted with :+1:")
    );
}

#[gpui::test]
fn the_plus_chip_opens_the_picker_and_the_cap_holds(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Remove;
    use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, Rev, WindowKey};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let face = |n: u32| char::from_u32(0x1F600 + n).unwrap().to_string();
    let mut rev = 1;
    let mut with = |vcx: &mut VisualTestContext, reactions: u32| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
        row.reactions = (0..reactions)
            .map(|n| Reaction {
                emoji: Arc::from(face(n)),
                count: 1,
                me: n == 0,
            })
            .collect();
        rev += 1;
        let replaced = DeltaKind::MessageReplaced {
            window: WindowKey(ch(fixtures::GENERAL)),
            row: Arc::new(row),
        };
        let group = DeltaGroup::new(session(), Rev(rev), vec![replaced]);
        vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        vcx.run_until_parked();
    };
    let picking =
        |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.reaction_picker().is_some());
    with(&mut vcx, 20);
    click(&mut vcx, "reaction-add");
    assert!(!picking(&mut vcx), "greyed out at the cap");

    // The 20th arrives while the picker is open: a new emoji is not sent.
    with(&mut vcx, 19);
    click(&mut vcx, "reaction-add");
    assert!(picking(&mut vcx));
    with(&mut vcx, 20);
    vcx.simulate_input("eyes");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(sent.actions.borrow().is_empty(), "a 21st emoji is not sent");
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(
        said[0].message,
        "This message has reached the reaction limit (20)."
    );

    with(&mut vcx, 19);
    click(&mut vcx, "reaction-add");
    with(&mut vcx, 20);
    vcx.simulate_input(&face(0));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react(&face(0), Remove))]
    );
}

/// Escape drops the reply; the viewer's own message offers no Reply in
/// the bar, and its Delete asks first, then deletes (UI-28).
#[gpui::test]
fn escape_drops_a_reply_and_delete_asks_first(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());

    hover(&mut vcx, "message-row-11");
    assert!(vcx.debug_bounds("hover-reply-11").is_none(), "own message");
    click(&mut vcx, "hover-delete-11");
    assert!(
        sent.actions.borrow().is_empty(),
        "nothing before the confirm"
    );
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(fixtures::GENERAL), row_id(11), MessageAction::Delete)]
    );
}

/// The question about a message goes with its server: it closes when
/// another one is shown, and deletes nothing there.
#[gpui::test]
fn a_server_switch_closes_the_delete_question(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-delete-11");
    assert!(vcx.debug_bounds("delete-message-confirm").is_some());
    let other = owncord_client::types::SessionId::new(4).unwrap();
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_server(other);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("delete-message-confirm").is_none());
    assert!(sent.actions.borrow().is_empty());
}
