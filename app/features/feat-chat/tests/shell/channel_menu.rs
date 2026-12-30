//! The channel menu and categories.

use super::*;

/// UI-36: the channel's menu reads it, mutes it, sets its level and copies
/// its link; each entry shows the state of the moment it opens.
#[gpui::test]
fn the_channel_menu_reads_mutes_and_sets_the_level(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.channel_menu(ch(2), cx));
    let items = menu(&mut vcx);
    assert_eq!(
        labels(&items),
        [
            "#games",
            "Mark as read",
            "Mute Channel",
            "Notification Settings",
            "Copy link"
        ]
    );
    assert!(!items[1].is_enabled(), "nothing to read");
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 3, 0, cx));
    let items = menu(&mut vcx);
    choose(&mut vcx, &items, &["Mark as read"]);
    assert_eq!(sent.marks_read.borrow().as_slice(), [vec![ch(2)]]);

    choose(&mut vcx, &items, &["Mute Channel", "For 1 hour"]);
    let items = menu(&mut vcx);
    let unmute = &items[2];
    assert_eq!(unmute.label(), "Unmute Channel");
    assert!(unmute.detail_text().unwrap().starts_with("Muted until "));
    choose(&mut vcx, &items, &["Unmute Channel"]);

    let picked = |items: &[owncord_ui::kit::MenuItem]| {
        let on = items[3].items().iter().filter(|i| i.is_picked());
        on.map(|i| i.label().to_owned()).collect::<Vec<_>>()
    };
    let items = menu(&mut vcx);
    assert_eq!(items[2].label(), "Mute Channel");
    assert_eq!(picked(&items), ["Use server default (Only @mentions)"]);
    choose(&mut vcx, &items, &["Notification Settings", "Nothing"]);
    assert_eq!(picked(&menu(&mut vcx)), ["Nothing"]);

    choose(&mut vcx, &items, &["Copy link"]);
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(
        copied.as_deref(),
        Some("owncord://channel/2?host=chat.example%3A8443")
    );
    // A voice row's menu reads the channel only while it shows a mention.
    let voice = |vcx: &mut VisualTestContext| {
        labels(&shell.read_with(vcx, |s, cx| s.channel_menu(ch(10), cx)))
    };
    assert_eq!(voice(&mut vcx), ["Lounge", "Open chat"]);
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 10, 4, 1, cx));
    assert_eq!(voice(&mut vcx), ["Lounge", "Open chat", "Mark as read"]);
}

/// Open Chat shows what was written in a voice channel and joins nothing. A
/// channel without a chat does not offer it, and has no menu then.
#[gpui::test]
fn a_voice_channels_chat_opens_without_joining(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, ServerPolicies};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(800.), px(600.)));
    click(&mut vcx, "sidebar-menu");
    right_click(&mut vcx, "channel-10");
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(10)));
    assert!(sent.voice.borrow().is_empty());

    let mut policies = ServerPolicies::default();
    policies.voice_text_chat = false;
    let policies = policies.into();
    apply(
        &models,
        &mut vcx,
        70,
        DeltaKind::PoliciesChanged { policies },
    );
    let voice = |vcx: &mut VisualTestContext| {
        labels(&shell.read_with(vcx, |s, cx| s.channel_menu(ch(10), cx)))
    };
    assert!(voice(&mut vcx).is_empty());
    DEVELOPER_MODE.set(true);
    assert_eq!(voice(&mut vcx), ["Lounge", "Copy Channel ID"]);
}

/// Developer mode adds the channel's id, last in the menu of every kind of
/// channel, and says that it was copied.
#[gpui::test]
fn developer_mode_offers_the_channel_id(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext, id| shell.read_with(vcx, |s, cx| s.channel_menu(ch(id), cx));
    assert!(!has(&menu(&mut vcx, 2), "Copy Channel ID"));
    DEVELOPER_MODE.set(true);
    for id in [2, 10] {
        let items = menu(&mut vcx, id);
        assert_eq!(items.last().unwrap().label(), "Copy Channel ID");
        choose(&mut vcx, &items, &["Copy Channel ID"]);
        let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(copied, Some(id.to_string()));
    }
    assert_eq!(toast_texts(&mut vcx), ["Channel ID copied"]);
}

/// The menu opens on a right click, its submenu from the keyboard.
#[gpui::test]
fn the_channel_menu_opens_and_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "channel-2");
    // Mark as Read is greyed out, so the first entry is Mute Channel.
    vcx.simulate_keystrokes("down right enter");
    vcx.run_until_parked();
    let muted = |vcx: &mut VisualTestContext| {
        models.read_with(vcx, |m, cx| m.muted(session(), ch(2), cx).is_some())
    };
    assert!(muted(&mut vcx));
}

/// Folding a category hides its quiet channels, keeps those that need the
/// user, and Alt+Down passes it over.
#[gpui::test]
fn a_folded_category_keeps_what_needs_the_user(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let text =
        owncord_viewmodel::GroupKey::Category(owncord_client::types::CategoryId::new(1).unwrap());
    let drawn = |vcx: &mut VisualTestContext| {
        let names = [
            "channel-1",
            "channel-2",
            "channel-3",
            "channel-10",
            "channel-11",
        ];
        names.map(|n| vcx.debug_bounds(n).is_some())
    };
    let at = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        drawn(&mut vcx),
        [true, false, false, true, true],
        "the open one stays"
    );

    vcx.update(|_, cx| {
        fixtures::set_unread(&models, session(), 2, 1, 0, cx);
        fixtures::set_unread(&models, session(), 3, 1, 0, cx);
    });
    models.update(&mut vcx, |m, cx| {
        let key = m.server_key(session(), cx).cloned().unwrap();
        m.notify_levels
            .clone()
            .update(cx, |l, cx| l.mute(&key, ch(3), None, cx));
    });
    vcx.run_until_parked();
    assert_eq!(
        drawn(&mut vcx),
        [true, true, false, true, true],
        "a muted one is quiet"
    );

    let menu =
        |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.category_menu(&text, cx));
    let items = menu(&mut vcx);
    assert_eq!(
        labels(&items),
        [
            "Mark Category as Read",
            "Expand Category",
            "Collapse All Categories",
            "Expand all categories"
        ]
    );
    choose(&mut vcx, &items, &["Mark Category as Read"]);
    assert_eq!(sent.marks_read.borrow().as_slice(), [vec![ch(2), ch(3)]]);
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(
        open_channel(&shell, &mut vcx),
        Some(ch(1)),
        "all are folded"
    );

    choose(&mut vcx, &items, &["Collapse All Categories"]);
    assert_eq!(
        drawn(&mut vcx),
        [true, true, false, true, false],
        "a room with people in it stays"
    );
    choose(&mut vcx, &items, &["Expand Category"]);
    assert_eq!(drawn(&mut vcx), [true, true, true, true, false]);
    assert_eq!(labels(&menu(&mut vcx))[1], "Collapse Category");
    choose(&mut vcx, &items, &["Expand all categories"]);
    assert_eq!(drawn(&mut vcx), [true; 5]);
}

/// A message that was not sent says why under it, with Retry and Delete;
/// one too old to send again has only Delete (UI-50).
#[gpui::test]
fn a_failed_message_says_why_and_can_be_retried_or_deleted(cx: &mut TestAppContext) {
    use owncord_client::types::{
        DeltaGroup, DeltaKind, FailReason, MessageKey, Rev, RowState, WindowKey, WsErrorCode,
    };
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let id = |n: u8| ClientMessageId::new(1_800_000_000_000, [n; 16]).expect("a valid message id");
    let echo = |n: u8, state: RowState| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
        row.key = MessageKey::Local(id(n));
        row.client_message_id = Some(id(n));
        row.state = state;
        Arc::new(row)
    };
    let apply = |vcx: &mut VisualTestContext, rev: u64, kind: DeltaKind| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
            });
        });
        vcx.run_until_parked();
    };
    let window = WindowKey(ch(fixtures::GENERAL));
    let slow = RowState::Failed(FailReason::Refused(Some(WsErrorCode::SlowMode)));
    apply(
        &mut vcx,
        2,
        DeltaKind::MessagesAppended {
            window,
            rows: vec![
                echo(1, slow),
                echo(2, RowState::Failed(FailReason::Expired)),
            ],
        },
    );
    assert!(vcx.debug_bounds("send-failed-11").is_none(), "a sent one");
    let (first, second) = (
        bounds(&mut vcx, "message-row-12"),
        bounds(&mut vcx, "message-row-13"),
    );
    assert!(bounds(&mut vcx, "send-failed-12").bottom() <= first.bottom());
    assert!(
        first.bottom() <= second.top(),
        "the taller row was measured"
    );

    click(&mut vcx, "send-retry-12");
    assert_eq!(sent.failed_presses.borrow().as_slice(), [("retry", id(1))]);
    apply(
        &mut vcx,
        3,
        DeltaKind::MessageReplaced {
            window,
            row: echo(1, RowState::Pending),
        },
    );
    assert!(vcx.debug_bounds("send-failed-12").is_none(), "on its way");

    assert!(vcx.debug_bounds("send-retry-13").is_none(), "too old");
    click(&mut vcx, "send-delete-13");
    assert_eq!(
        sent.failed_presses.borrow().last(),
        Some(&("delete", id(2)))
    );
}
