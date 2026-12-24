//! Typing, sending and drafts in the message box.

use super::*;

/// A message the client did not queue (full command queue) stays in the
/// composer, and goes out with the next Enter once the queue has room.
#[gpui::test]
fn a_rejected_send_keeps_the_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.reject.set(Some(SendRejected::Busy));
    vcx.simulate_input("你好 world");
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "你好 world");

    sent.reject.set(None);
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "你好 world".to_owned())]
    );
}

/// The outbox answers after the box has emptied: what it did not take comes
/// back, with the reason.
#[gpui::test]
fn a_message_the_outbox_did_not_take_comes_back(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.refusal.set(Some(SendRejected::Full));
    vcx.simulate_input("keep me");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "keep me");
    assert!(vcx.debug_bounds("composer-refused").is_some());
}

#[gpui::test]
fn refused_messages_come_back_in_the_order_sent_without_typing(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.refusal.set(Some(SendRejected::Full));
    // Two sends, neither answered yet.
    for text in ["one", "two"] {
        vcx.update(|window, cx| shell.read(cx).composer().clone().insert(text, window, cx));
        vcx.update(|window, cx| {
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
        });
    }
    let typed = sent.typing.borrow().len();
    vcx.run_until_parked();
    assert_eq!(sent.sends.borrow().len(), 2);
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "one\ntwo");
    assert_eq!(
        sent.typing.borrow().len(),
        typed,
        "text put back is not typing"
    );
}

#[gpui::test]
fn the_keyboard_path_sends_and_moves_between_channels(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // A fresh session opens its first text channel with the composer focused.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));

    vcx.simulate_input("hello there");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "hello there".to_owned())]
    );
    let empty = vcx.update(|_, cx| shell.read(cx).composer().value(cx).is_empty());
    assert!(empty, "the composer clears after sending");
    // An empty composer sends nothing.
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.sends.borrow().len(), 1);

    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.simulate_keystrokes("alt-up alt-up");
    // Before the first text channel comes the last one; voice is skipped.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(4)));

    // Focus follows the channel: typing goes to the new composer.
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.sends.borrow().last().map(|s| s.1), Some(ch(4)));
}

/// Each change the viewer makes to the text tells the client they type;
/// sending, switching channels and a draft that comes back do not.
#[gpui::test]
fn only_the_viewers_own_changes_say_they_type(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("ab");
    assert_eq!(sent.typing.borrow().as_slice(), [ch(1), ch(1)]);
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.typing.borrow().len(), 2, "sending is not typing");

    vcx.simulate_input("c");
    vcx.simulate_keystrokes("alt-down");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "c", "the draft came back");
    assert_eq!(sent.typing.borrow().as_slice(), [ch(1), ch(1), ch(1)]);

    let kept = |sent: &Sent| {
        let all = sent.drafts.borrow();
        all.last().map(|(c, d)| (*c, d.text.clone()))
    };
    assert_eq!(sent.drafts.borrow().len(), 4, "a, ab, sent, c");
    assert_eq!(kept(&sent), Some((ch(1), "c".into())), "a switch keeps it");
    vcx.simulate_keystrokes("backspace");
    assert_eq!(kept(&sent), Some((ch(1), String::new())));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    assert_eq!(
        sent.typing.borrow().len(),
        3,
        "an emptied box is not typing"
    );
}

/// Unsent text stays with its conversation: leaving parks it, coming back
/// brings it back, and other conversations start empty.
#[gpui::test]
fn a_draft_stays_with_its_channel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("half a thought");
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "half a thought");
    assert!(sent.sends.borrow().is_empty());
}

/// A draft keeps its picked mention and its reply through a channel switch,
/// each change is handed over to be kept, and the send hands over nothing.
#[gpui::test]
fn a_draft_keeps_its_mention_and_reply_until_it_is_sent(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let reply = ReplyTo {
        id: row_id(9),
        ping: true,
    };
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    {
        let kept = sent.drafts.borrow();
        let (channel, draft) = kept.last().expect("handed over");
        assert_eq!((*channel, draft.text.as_str()), (ch(1), "hey @fox "));
        assert_eq!(draft.mentions, [("@fox".to_owned(), "<@2>".to_owned())]);
        assert_eq!(draft.reply.as_ref().map(|r| r.0), Some(reply));
    }
    let handed = sent.drafts.borrow().len();
    vcx.simulate_keystrokes("alt-down");
    assert!(
        vcx.debug_bounds("reply-bar").is_none(),
        "not in this channel"
    );
    vcx.simulate_keystrokes("alt-up");
    assert!(vcx.debug_bounds("reply-bar").is_some());
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(
        sent.drafts.borrow().len(),
        handed,
        "a switch changes nothing"
    );

    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.replies.borrow().as_slice(),
        [(ch(1), "hey <@2>".to_owned(), reply)]
    );
    let last = sent.drafts.borrow().last().cloned();
    assert_eq!(last, Some((ch(1), Default::default())), "nothing left");
}

/// A reply chosen before any text stays with its channel too.
#[gpui::test]
fn a_reply_without_text_survives_a_channel_switch(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_keystrokes("alt-down");
    assert!(vcx.debug_bounds("reply-bar").is_none());
    vcx.simulate_keystrokes("alt-up");
    assert!(vcx.debug_bounds("reply-bar").is_some());
    vcx.simulate_input("yes");
    vcx.simulate_keystrokes("enter");
    let replies = sent.replies.borrow();
    assert_eq!(replies.last().map(|r| r.2.id), Some(row_id(9)));
}

/// An input method composes, then commits; the composed text is sent with
/// the next Enter, never the marked text on its own.
#[gpui::test]
fn a_composition_commits_then_sends(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "ni'hao", 6);
    let composing = vcx.update(|_, cx| shell.read(cx).composer().is_composing(cx));
    assert!(composing);
    preedit(&shell, &mut vcx, "你好", 2);
    commit(&shell, &mut vcx, "你好");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "你好".to_owned())]
    );
}

/// Edge case: the channel changes while an input method is composing. The
/// shown composition is kept as typed text in the old channel's draft (as
/// the platforms do when a field loses focus) and the new channel starts
/// empty and not composing.
#[gpui::test]
fn switching_channels_mid_composition_parks_the_shown_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("x ");
    preedit(&shell, &mut vcx, "日本語", 3);
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    let composing = vcx.update(|_, cx| shell.read(cx).composer().is_composing(cx));
    assert!(!composing);
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "x 日本語");
    assert!(sent.sends.borrow().is_empty());
}

/// Edge case: an Enter reaches the composer while it still holds marked
/// text (the input method dropped its composition without saying so). That
/// Enter ends the composition and keeps the text; the next one sends it.
#[gpui::test]
fn an_enter_during_a_stale_composition_does_not_send(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "にほん", 3);
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "にほん");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "にほん".to_owned())]
    );
}

/// A message over the server's length limit stays in the composer.
#[gpui::test]
fn a_too_long_message_is_not_sent(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let long = "字".repeat(owncord_client::types::MAX_MESSAGE_CHARS + 1);
    commit(&shell, &mut vcx, &long);
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());
    assert_eq!(
        composer_text(&shell, &mut vcx).chars().count(),
        long.chars().count()
    );
}

/// Shift+Enter starts a new line; Enter sends both lines.
#[gpui::test]
fn shift_enter_is_a_newline(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("one");
    vcx.simulate_keystrokes("shift-enter");
    vcx.simulate_input("two");
    assert!(sent.sends.borrow().is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "one\ntwo");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "one\ntwo".to_owned())]
    );
    assert_eq!(composer_text(&shell, &mut vcx), "");
}

/// Edge case: the input method's caret sat inside the composition when an
/// Enter ended it; typing goes on after the kept text, not inside it.
#[gpui::test]
fn typing_after_an_ended_composition_goes_to_the_end(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "にほん", 1);
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "にほんx");
}

/// The keys that send stand under the message box, unless the window is low
/// or the viewer may not post.
#[gpui::test]
fn the_keys_that_send_stand_under_the_message_box(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (keys, field) = (
        bounds(&mut vcx, "composer-keys"),
        bounds(&mut vcx, "composer"),
    );
    assert!(keys.bottom() <= field.bottom() && keys.top() > field.center().y);
    vcx.simulate_resize(size(px(1280.), px(560.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("composer-keys").is_none(), "a low window");
    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    bounds(&mut vcx, "composer-keys");
    posting(&models, &mut vcx, 2, (false, true), None);
    assert!(vcx.debug_bounds("composer-keys").is_none(), "no posting");
}

/// The space around a message stays here, as in the current client.
#[gpui::test]
fn a_message_goes_out_without_the_space_around_it(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("  hello  there ");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().as_slice(),
        [(session(), ch(1), "hello  there".to_owned())]
    );
}
