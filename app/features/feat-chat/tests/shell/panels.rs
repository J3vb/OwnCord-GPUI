//! The pins panel, message links and the side panels.

use super::*;

/// The pin button opens the channel's pins in place of the member list;
/// Unpin sends the unpin and the card stays until the server's pin change
/// arrives (a refused unpin leaves it); Escape closes the panel and the
/// members come back (UI-29).
#[gpui::test]
fn the_pin_button_opens_the_pins_in_place_of_the_members(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    assert!(vcx.debug_bounds("member-list").is_some());
    click(&mut vcx, "toggle-pins");
    assert!(vcx.debug_bounds("pins-panel").is_some());
    assert!(vcx.debug_bounds("member-list").is_none(), "in its place");
    assert!(vcx.debug_bounds("pin-card-0").is_some());
    assert_eq!(sent.pin_reads.get(), 1, "read once");

    let (panel, unpin) = (
        bounds(&mut vcx, "pins-panel"),
        bounds(&mut vcx, "pin-unpin-0"),
    );
    assert!(
        unpin.right() <= panel.right(),
        "the card fits the panel: {unpin:?} {panel:?}"
    );
    click(&mut vcx, "pin-unpin-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(3),
            MessageAction::Pin { pinned: false },
        )]
    );
    assert!(
        vcx.debug_bounds("pin-card-0").is_some(),
        "kept until the server says"
    );
    sent.pins.borrow_mut().clear();
    pins_changed(&models, &mut vcx, fixtures::GENERAL, 2);
    assert!(vcx.debug_bounds("pin-card-0").is_none());
    assert!(vcx.debug_bounds("pins-empty").is_some());

    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    assert!(
        vcx.debug_bounds("member-list").is_some(),
        "the members are back"
    );
    assert_eq!(vcx.read_entity(&shell, |s, _| s.pins()), None);
}

/// A "pinned a message" row is one line with the pin icon, never the
/// server's fallback text; its "pinned messages" opens the pins panel.
#[gpui::test]
fn a_pin_row_says_who_pinned_and_opens_the_pins(cx: &mut TestAppContext) {
    use owncord_client::types::{
        ChatMessageKind, DeltaGroup, DeltaKind, GroupEvent, Rev, WindowKey,
    };
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    let mut row = (*fixtures::group_row(
        fixtures::GENERAL,
        500,
        2,
        ChatMessageKind::PinAdd,
        GroupEvent::default(),
    ))
    .clone();
    row.reply = Some(Arc::new(owncord_client::types::ReplyRef {
        id: row_id(3),
        snippet: None,
    }));
    let row = Arc::new(row);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![row],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let link = bounds(&mut vcx, "kind-row-pins-12");
    // "Name pinned a message to": the first link shows that message.
    vcx.simulate_click(
        gpui::point(link.left() + link.size.width * 0.27, link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), row_id(3))]);
    assert!(vcx.debug_bounds("pins-panel").is_none());
    vcx.simulate_click(
        gpui::point(link.right() - px(20.), link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-panel").is_some());
    assert_eq!(sent.pin_reads.get(), 1, "read once");
    // A second click leaves it open.
    vcx.simulate_click(
        gpui::point(link.right() - px(20.), link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-panel").is_some());
}

/// The quote of a deleted original is not a link: there is nothing to show.
#[gpui::test]
fn a_deleted_originals_quote_does_not_jump(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{ReplyRef, ReplySnippet};

    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut reply = (*fixtures::messages(fixtures::GENERAL, 13)[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: row_id(11),
        snippet: Some(ReplySnippet::Deleted),
    }));
    append(&models, &mut vcx, 2, Arc::new(reply));
    click(&mut vcx, "reply-line");
    assert!(jumps(&sent).is_empty());
}

/// Jump on a pin card shows the message; the panel stays beside the chat,
/// and closes when it covers the chat (a folded window).
#[gpui::test]
fn a_pin_card_jumps_to_its_message(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    click(&mut vcx, "toggle-pins");
    click(&mut vcx, "pin-jump-0");
    let asked = (ch(fixtures::GENERAL), row_id(3));
    assert_eq!(jumps(&sent), [asked]);
    assert!(vcx.debug_bounds("pins-panel").is_some());

    vcx.simulate_resize(size(px(640.), px(480.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-overlay").is_some());
    click(&mut vcx, "pin-jump-0");
    assert_eq!(jumps(&sent), [asked, asked]);
    assert!(vcx.debug_bounds("pins-overlay").is_none());
}

/// A message link opens its channel and jumps; one to a channel the viewer
/// does not see changes nothing; one into a thread opens the thread beside
/// its parent channel.
#[gpui::test]
fn a_message_link_opens_the_conversation_it_names(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let place = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let n = models.read(cx).navigator.read(cx);
            (n.main_channel(), n.thread_panel())
        })
    };
    let jump = |vcx: &mut VisualTestContext, channel: i64| {
        shell.update(vcx, |s, cx| s.jump_to(ch(channel), row_id(3), cx));
        vcx.run_until_parked();
    };
    jump(&mut vcx, 9_999);
    assert_eq!(place(&mut vcx), (Some(ch(fixtures::GENERAL)), None));
    assert!(jumps(&sent).is_empty(), "nothing to show");

    jump(&mut vcx, 2);
    assert_eq!(place(&mut vcx), (Some(ch(2)), None));
    assert_eq!(jumps(&sent), [(ch(2), row_id(3))]);

    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    jump(&mut vcx, 50);
    assert_eq!(
        place(&mut vcx),
        (Some(ch(fixtures::GENERAL)), Some(ch(50))),
        "beside its parent channel"
    );
    assert_eq!(jumps(&sent).last(), Some(&(ch(50), row_id(3))));

    // A jump inside the shown thread leaves the main pane alone, and its
    // flash ends like the main pane's.
    let target = row_id(3);
    let w = WindowKey(ch(50));
    let mark = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            models
                .read(cx)
                .open_window(w)
                .and_then(|win| win.read(cx).highlight())
        })
    };
    vcx.update(|_, cx| {
        use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
        models.update(cx, |m, cx| {
            let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
            row.channel = ch(50);
            let kinds = vec![
                DeltaKind::MessagesAppended {
                    window: w,
                    rows: vec![Arc::new(row)],
                },
                DeltaKind::JumpTarget {
                    window: w,
                    message: target,
                    landing: owncord_client::types::JumpLanding::Found,
                },
            ];
            m.apply_group(DeltaGroup::new(session(), Rev(3), kinds), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(mark(&mut vcx), Some(target));
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(1500));
    vcx.run_until_parked();
    assert_eq!(mark(&mut vcx), None, "the flash ends in the thread too");
}

/// In a folded window the pins and the member overlay take turns: opening
/// one closes the other.
#[gpui::test]
fn folded_pins_and_members_take_turns(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(640.), px(480.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_some());

    for n in [
        "toggle-pins",
        "server-tabs",
        "server-add",
        "server-tab-0",
        "toggle-members",
    ] {
        eprintln!("{n} {:?}", vcx.debug_bounds(n));
    }
    let last = bounds(&mut vcx, "toggle-members").right();
    assert!(last <= px(640.), "the bar fits the window");
    click(&mut vcx, "toggle-pins");
    assert!(vcx.debug_bounds("pins-overlay").is_some());
    assert!(
        vcx.debug_bounds("member-overlay").is_none(),
        "the members do not cover the pins"
    );

    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_some());
    assert!(vcx.debug_bounds("pins-overlay").is_none());
}

/// A pin change in the panel's channel reads the pins again (one in
/// another channel does not); leaving the channel closes the panel.
#[gpui::test]
fn a_pin_change_reads_the_pins_again_and_leaving_closes_them(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(3)];
    click(&mut vcx, "toggle-pins");
    assert_eq!(sent.pin_reads.get(), 1);

    *sent.pins.borrow_mut() = vec![pinned(5), pinned(3)];
    pins_changed(&models, &mut vcx, fixtures::GENERAL, 2);
    assert_eq!(sent.pin_reads.get(), 2, "read again");
    let shown = vcx.read_entity(&shell, |s, _| s.pins()).unwrap();
    assert_eq!(shown.len(), 2);
    assert!(vcx.debug_bounds("pin-card-1").is_some());

    pins_changed(&models, &mut vcx, 2, 3);
    assert_eq!(sent.pin_reads.get(), 2, "another channel's pins");

    vcx.simulate_keystrokes("alt-down");
    assert!(
        vcx.debug_bounds("pins-panel").is_none(),
        "its channel was left"
    );
    assert!(vcx.debug_bounds("member-list").is_some());
}

/// The open channel is removed: the shell opens the first text channel.
#[gpui::test]
fn a_removed_open_channel_opens_the_first_one(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::ChannelRemoved { channel: ch(2) }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(
        said[0].message,
        "You no longer have access to this channel, or it was deleted"
    );
}
