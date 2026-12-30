//! The message and link menus and what they do.

use super::*;

/// A letter runs its entry of the open message menu and closes it, and
/// types nothing; with no menu open the same letter is only text.
#[gpui::test]
fn letter_keys_run_the_open_message_menu(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "message-row-9");
    assert!(vcx.debug_bounds("menu-key-R").is_some(), "the key is shown");
    vcx.simulate_keystrokes("r");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-ping").is_some(), "Reply ran");
    assert!(vcx.debug_bounds("menu-key-R").is_none(), "the menu closed");
    assert_eq!(composer_text(&shell, &mut vcx), "", "nothing typed");

    vcx.simulate_input("r");
    assert_eq!(composer_text(&shell, &mut vcx), "r", "a letter again");

    // Pin moves no focus: it returns to the composer.
    right_click(&mut vcx, "message-row-9");
    vcx.simulate_keystrokes("p");
    vcx.run_until_parked();
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(9),
            MessageAction::Pin { pinned: true }
        )]
    );
    vcx.simulate_input("s");
    assert_eq!(composer_text(&shell, &mut vcx), "rs");

    right_click(&mut vcx, "message-row-9");
    vcx.simulate_keystrokes("u");
    vcx.run_until_parked();
    assert_eq!(
        sent.actions.borrow().last(),
        Some(&(ch(fixtures::GENERAL), row_id(9), MessageAction::MarkUnread))
    );
}

/// A right click on a link offers the link first; Alt+click on a message
/// marks it unread, except on something that a click acts on.
#[gpui::test]
fn a_link_has_its_own_menu_rows_and_alt_click_marks_unread(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let texts = ["plain words", "https://example.com/a/long/address and more"];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let snapshot = DeltaKind::WindowSnapshot {
                window: WindowKey(ch(fixtures::GENERAL)),
                rev: Rev(9),
                rows: fixtures::messages_with(fixtures::GENERAL, &texts),
                stale: false,
            };
            m.apply_group(DeltaGroup::new(session(), Rev(9), vec![snapshot]), cx);
        });
    });
    vcx.run_until_parked();
    let press = |vcx: &mut VisualTestContext, at, button, modifiers| {
        vcx.simulate_mouse_down(at, button, modifiers);
        vcx.simulate_mouse_up(at, button, modifiers);
        vcx.run_until_parked();
    };
    let row = bounds(&mut vcx, "message-row-1");
    // A follow-up row starts with its text, and the text with the link.
    let link = gpui::point(row.left() + px(100.), row.top() + px(12.));
    let copied = |vcx: &mut VisualTestContext| vcx.read_from_clipboard().and_then(|c| c.text());

    press(
        &mut vcx,
        link,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    assert_eq!(
        copied(&mut vcx).as_deref(),
        Some("https://example.com/a/long/address")
    );
    press(
        &mut vcx,
        link,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://example.com/a/long/address")
    );

    // Beside the link the first entry is Add Reaction as always.
    let beside = gpui::point(row.right() - px(300.), link.y);
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    press(
        &mut vcx,
        link,
        gpui::MouseButton::Left,
        gpui::Modifiers::alt(),
    );
    assert!(sent.actions.borrow().is_empty(), "the link's own click");
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    assert!(sent.actions.borrow().is_empty(), "a plain click");
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Left,
        gpui::Modifiers::alt(),
    );
    let first = fixtures::messages_with(fixtures::GENERAL, &texts)[1].server_id();
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            first.unwrap(),
            MessageAction::MarkUnread
        )]
    );
}

/// The emoji button types a pick at the caret and gives the focus back;
/// Shift keeps the picker open, and a second press on the button closes it.
/// A typed shortcode goes out as its emoji once the server's own are known.
#[gpui::test]
fn the_message_box_types_emoji(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("ab");
    vcx.simulate_keystrokes("left");
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    vcx.simulate_input("eyes");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("emoji-picker").is_none());
    assert_eq!(composer_text(&shell, &mut vcx), "a\u{1F440}b");
    vcx.simulate_input("c");
    assert_eq!(composer_text(&shell, &mut vcx), "a\u{1F440}cb");
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_none());

    let send = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.composer().set_value("", window, cx);
                s.composer().insert(text, window, cx);
                s.send(window, cx);
            });
        });
        vcx.run_until_parked();
        sent.sends.borrow().last().map(|s| s.2.clone())
    };
    assert_eq!(send(&mut vcx, "hi :joy:").as_deref(), Some("hi :joy:"));
    set_emoji(&models, &mut vcx, 2, &[(1, "party")]);
    assert_eq!(
        send(&mut vcx, "hi :joy: :party: `:joy:`").as_deref(),
        Some("hi \u{1F602} :party: `:joy:`")
    );
}

/// Ctrl+B, Ctrl+I and Ctrl+U put markers around the selection and take
/// them off again; with nothing selected typing goes on between them.
#[gpui::test]
fn format_keys_wrap_the_selection(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("caf\u{e9} ok");
    vcx.simulate_keystrokes("shift-left shift-left secondary-b");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} **ok**");
    vcx.simulate_keystrokes("secondary-b");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} ok");
    vcx.simulate_keystrokes("end secondary-u");
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} ok__x__");
}

/// The message being replied to is marked, and the reply bar closes when
/// that message is deleted, but not when another one is.
#[gpui::test]
fn the_reply_bar_closes_when_its_message_is_deleted(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev, WindowKey};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let delete = |vcx: &mut VisualTestContext, rev: u64, n: usize| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::MessageRemoved {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            key: MessageKey::Server(row_id(n)),
                        }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    let menu = message_menu(&shell, &mut vcx, 9);
    pick(&mut vcx, &menu, "Reply");
    assert!(vcx.debug_bounds("reply-target").is_some());
    delete(&mut vcx, 2, 8);
    assert!(vcx.debug_bounds("reply-bar").is_some(), "another message");
    delete(&mut vcx, 3, 9);
    assert!(vcx.debug_bounds("reply-bar").is_none());

    // A reply comes back with its draft, unless its message went meanwhile.
    let menu = message_menu(&shell, &mut vcx, 7);
    pick(&mut vcx, &menu, "Reply");
    vcx.simulate_input("hi");
    vcx.simulate_keystrokes("alt-down");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_none());
    vcx.simulate_keystrokes("alt-up");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_some());
    vcx.simulate_keystrokes("alt-down");
    delete(&mut vcx, 4, 7);
    vcx.simulate_keystrokes("alt-up");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
    assert!(vcx.debug_bounds("reply-bar").is_none());
}

/// A reply to the viewer's own message, a webhook's or an imported one
/// mentions nobody: the bar has no @ toggle and the reply asks for no ping.
#[gpui::test]
fn a_reply_to_nobody_mentionable_has_no_toggle(cx: &mut TestAppContext) {
    use owncord_client::types::Byline;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let me = vcx
        .read_entity(&models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let mut own = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
    own.author = me;
    let mut hook = own.clone();
    hook.author = owncord_client::types::UserId::new(77).unwrap();
    hook.byline = Byline::Webhook { avatar_id: None };
    for row in [own, hook] {
        vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("reply-bar").is_some());
        assert!(vcx.debug_bounds("reply-ping").is_none());
        vcx.simulate_input("hi");
        vcx.simulate_keystrokes("enter");
        assert!(!sent.replies.borrow().last().unwrap().2.ping);
    }
}

/// Copy Message Link puts the link on the clipboard, in the form a pasted
/// link is read in.
#[gpui::test]
fn copy_message_link_copies_a_link_the_chat_reads(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Copy Message Link");
    let link = vcx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .unwrap();
    assert_eq!(
        link,
        format!(
            "owncord://message/{}/{}",
            fixtures::GENERAL,
            row_id(3).get()
        )
    );
}

/// Report asks the app for its window, about somebody else's message only.
#[gpui::test]
fn report_is_about_the_message_of_somebody_else(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu = message_menu(&shell, &mut vcx, 3);
    let harsh = menu
        .iter()
        .position(|i| i.label() == "Delete Message" || i.label() == "Report Message")
        .unwrap();
    assert_eq!(menu[harsh - 1].label(), "Moderate");
    pick(&mut vcx, &menu, "Report Message");
    let (id, on) = (row_id(3).get(), session().get());
    assert_eq!(
        *sent.server_calls.borrow(),
        [format!("report {id} on {on}")]
    );

    let mut own = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    own.author = vcx
        .read_entity(&models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let weak = shell.downgrade();
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &own.into(), cx));
    assert!(!has(&menu, "Report Message"));
}

/// Create Thread is offered only where the server has threads; its dialog
/// starts with the message's first line as the name, sends the create on
/// Enter and opens the thread once it arrives, even when the answer comes
/// first (UI-31).
#[gpui::test]
fn create_thread_names_it_from_the_message_and_opens_it(cx: &mut TestAppContext) {
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(
        !has(&message_menu(&shell, &mut vcx, 3), "Create Thread"),
        "the server has no threads"
    );
    threads_on(&models, &mut vcx, 2);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Create Thread");
    assert!(vcx.debug_bounds("create-thread").is_some());

    vcx.simulate_keystrokes("enter");
    let first = fixtures::messages(fixtures::GENERAL, 12)[3]
        .content
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap()
        .trim()
        .to_owned();
    assert!(matches!(
        sent.thread_actions.borrow().as_slice(),
        [ThreadAction::Create { channel, message, name, auto_archive_minutes: None }]
            if *channel == ch(fixtures::GENERAL) && *message == row_id(3) && *name == first
    ));
    assert!(
        vcx.debug_bounds("create-thread").is_none(),
        "closed on success"
    );
    assert_eq!(thread_shown(&shell, &mut vcx), None, "not here yet");

    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "opened on arrival"
    );
    let mut started = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    started.thread = Some(ch(50));
    let (weak, started) = (shell.downgrade(), Arc::new(started));
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &started, cx));
    assert!(!has(&menu, "Create Thread"), "one thread per message");
}

/// Copy Text puts the message on the clipboard and says so.
#[gpui::test]
fn copy_text_copies_and_says_so(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Copy Text");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert!(copied.is_some_and(|text| !text.is_empty()));
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].message, "Copied");

    // Somebody named in the message comes out by name.
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    row.content = Arc::from("hey <@2>, **look** <@999>");
    let (row, weak) = (Arc::new(row), shell.downgrade());
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &row, cx));
    pick(&mut vcx, &menu, "Copy Text");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("hey @fox, **look** <@999>"));
}

/// A refused create keeps the dialog, the name and says why; an empty name
/// is never sent; a thread someone else started first opens instead.
#[gpui::test]
fn a_refused_create_says_why_and_a_lost_race_opens_the_winner(cx: &mut TestAppContext) {
    use owncord_client::types::{ActionOutcome, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Create Thread");
    vcx.simulate_keystrokes("ctrl-a backspace");
    click(&mut vcx, "create-thread-confirm");
    assert!(vcx.debug_bounds("create-thread-error").is_some(), "no name");
    assert!(sent.thread_actions.borrow().is_empty(), "nothing sent");

    vcx.simulate_input("plans");
    assert!(
        vcx.debug_bounds("create-thread-error").is_none(),
        "typing clears it"
    );
    sent.thread_outcome
        .set(Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden))));
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.thread_actions.borrow().len(), 1);
    assert!(vcx.debug_bounds("create-thread").is_some(), "kept open");
    assert!(vcx.debug_bounds("create-thread-error").is_some());

    sent.thread_outcome.set(Some(ActionOutcome::Refused(Some(
        WsErrorCode::ThreadExists,
    ))));
    vcx.simulate_keystrokes("enter");
    assert!(vcx.debug_bounds("create-thread").is_none());
    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "the winner opens"
    );
}

/// The window goes to the tray while a thread is named: Create thread on the
/// same message has the name again. Cancel drops it.
#[gpui::test]
fn the_tray_keeps_the_name_of_a_thread(cx: &mut TestAppContext) {
    use owncord_client::types::{ActionOutcome, ThreadAction, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Create Thread");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input("plans");
    let (shell, mut vcx) = to_the_tray_and_back(shell, vcx, &models, &sent);
    assert!(vcx.debug_bounds("create-thread").is_none());

    let refused = ActionOutcome::Refused(Some(WsErrorCode::Forbidden));
    sent.thread_outcome.set(Some(refused));
    let mut names = Vec::new();
    // Another message, the one it was written for, and that one after Cancel.
    for row in [4, 3, 3] {
        let menu = message_menu(&shell, &mut vcx, row);
        pick(&mut vcx, &menu, "Create Thread");
        vcx.simulate_keystrokes("enter");
        click(&mut vcx, "create-thread-cancel");
        match sent.thread_actions.borrow().last() {
            Some(ThreadAction::Create { name, .. }) => names.push(name == "plans"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(names, [false, true, false]);
}

/// Developer mode adds Copy Message ID, last in the menu.
#[gpui::test]
fn developer_mode_offers_the_message_id(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(!has(&message_menu(&shell, &mut vcx, 3), "Copy Message ID"));
    DEVELOPER_MODE.set(true);
    let menu = message_menu(&shell, &mut vcx, 3);
    assert_eq!(menu.last().unwrap().label(), "Copy Message ID");
    pick(&mut vcx, &menu, "Copy Message ID");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied, Some(row_id(3).get().to_string()));
    assert_eq!(toast_texts(&mut vcx), ["Message ID copied"]);
}

/// The menu is built when it opens: a row drawn before Developer mode went
/// on offers the entry too.
#[gpui::test]
fn a_row_drawn_before_developer_mode_offers_the_message_id(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = (0..40)
        .rev()
        .find_map(|ix| vcx.debug_bounds(format!("message-row-{ix}").leak()))
        .unwrap();
    DEVELOPER_MODE.set(true);
    vcx.simulate_mouse_down(
        row.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        row.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up enter");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let ids: Vec<_> = (0..12).map(|n| Some(row_id(n).get().to_string())).collect();
    assert!(ids.contains(&copied), "{copied:?}");
}

/// A "pinned a message" row's menu holds Delete, which asks first and
/// deletes it; a row the server writes for other things (a group rename)
/// has only the message's id, in developer mode.
#[gpui::test]
fn a_pin_row_can_be_deleted_from_its_menu(cx: &mut TestAppContext) {
    use owncord_client::types::{ChatMessageKind, GroupEvent, MessageId};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let pin = fixtures::group_row(
        fixtures::GENERAL,
        500,
        2,
        ChatMessageKind::PinAdd,
        GroupEvent::default(),
    );
    append(&models, &mut vcx, 2, Arc::clone(&pin));
    let weak = shell.downgrade();
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &pin, cx));
    let labels: Vec<&str> = menu.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["Delete Message"]);
    pick(&mut vcx, &menu, "Delete Message");
    assert!(
        sent.actions.borrow().is_empty(),
        "nothing before the confirm"
    );
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            MessageId::new(500).unwrap(),
            MessageAction::Delete
        )]
    );

    let rename = fixtures::group_row(
        fixtures::GENERAL,
        501,
        2,
        ChatMessageKind::GroupRename,
        GroupEvent::default(),
    );
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &rename, cx));
    assert!(menu.is_empty(), "no menu on other server rows");

    append(&models, &mut vcx, 3, rename);
    let labels = |vcx: &mut VisualTestContext, row| {
        let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, row, cx));
        menu.iter()
            .map(|i| i.label().to_owned())
            .collect::<Vec<_>>()
    };
    DEVELOPER_MODE.set(true);
    assert_eq!(
        labels(&mut vcx, &pin),
        ["Delete Message", "", "Copy Message ID"]
    );
    shell.update(&mut vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    right_click(&mut vcx, "kind-row-13");
    super::row_keys::press(&mut vcx, "down enter");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("501"));
}
