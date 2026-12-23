//! Where the viewer may post, and thread chips.

use super::*;

/// Where the viewer may not post, the box takes nothing and says why; what
/// was typed stays, with the reason above it, and goes out once they may.
#[gpui::test]
fn a_box_where_the_viewer_may_not_post_is_locked(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let placeholder = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.composer().placeholder(cx).to_string())
    };
    let open_text = placeholder(&mut vcx);
    vcx.simulate_input("half");
    posting(&models, &mut vcx, 2, (false, true), None);
    assert_eq!(
        placeholder(&mut vcx),
        "You don't have permission to send messages here"
    );
    assert!(vcx.debug_bounds("posting-reason").is_some());
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&shell, &mut vcx), "half");
    assert!(sent.sends.borrow().is_empty());

    // Another channel is open, and the draft comes back into the locked box.
    vcx.simulate_keystrokes("alt-down");
    vcx.simulate_input("elsewhere");
    assert_eq!(composer_text(&shell, &mut vcx), "elsewhere");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "half");
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "half");

    posting(&models, &mut vcx, 3, (true, true), None);
    assert_eq!(placeholder(&mut vcx), open_text);
    assert!(vcx.debug_bounds("posting-reason").is_none());
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().last().cloned(),
        Some((session(), ch(1), "half".to_owned()))
    );
}

/// A timeout locks the thread's box as well, which follows its channel, and
/// both say when it ends.
#[gpui::test]
fn a_timeout_locks_the_thread_too(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    let until = 4_102_444_800_000; // 2100-01-01 00:00 UTC
    posting(&models, &mut vcx, 3, (false, false), Some(until));
    let texts = vcx.read_entity(&shell, |s, cx| {
        let thread = s.thread_panel().read(cx).composer().placeholder(cx);
        [s.composer().placeholder(cx), thread]
    });
    for t in texts {
        assert_eq!(t, "You can't send messages until 2100-01-01 00:00");
    }
    vcx.simulate_input("gg");
    vcx.simulate_keystrokes("enter");
    assert!(sent.sends.borrow().is_empty());
    // Over, and the server says so.
    posting(&models, &mut vcx, 4, (true, true), None);
    vcx.simulate_input("gg");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.sends.borrow().len(), 1);
}

/// The starter's chip opens the thread in place of the members: the
/// starter and its reply count on top, Follow sends the follow, Enter
/// sends to the thread and Escape closes it (UI-31).
#[gpui::test]
fn a_thread_chip_opens_the_thread_which_follows_and_sends_to_it(cx: &mut TestAppContext) {
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    assert!(vcx.debug_bounds("thread-chip-3").is_some());
    click(&mut vcx, "thread-chip-3");
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert!(vcx.debug_bounds("thread-panel").is_some());
    assert!(vcx.debug_bounds("member-list").is_none(), "in its place");
    assert!(vcx.debug_bounds("thread-starter").is_some());
    assert!(vcx.debug_bounds("thread-count").is_some());

    click(&mut vcx, "thread-follow");
    assert!(matches!(
        sent.thread_actions.borrow().as_slice(),
        [ThreadAction::Follow { thread, follow: true }] if *thread == ch(50)
    ));

    vcx.simulate_input("gg");
    assert_eq!(sent.typing.borrow().as_slice(), [ch(50), ch(50)]);
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.sends.borrow().last().cloned(),
        Some((session(), ch(50), "gg".to_owned()))
    );

    let composer = vcx.read_entity(&shell, |s, cx| s.thread_panel().read(cx).composer().clone());
    vcx.update(|window, cx| composer.simulate_preedit("ka", 2, window, cx));
    vcx.simulate_keystrokes("escape");
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "an input method's Escape only ends the composition"
    );

    vcx.simulate_keystrokes("escape");
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("thread-panel").is_none());
    assert!(
        vcx.debug_bounds("member-list").is_some(),
        "the members are back"
    );
    vcx.simulate_input("x");
    assert!(
        composer_text(&shell, &mut vcx).ends_with('x'),
        "the main composer has the focus back"
    );
}

/// Leaving the channel closes the thread and keeps what was typed in it
/// for the next time it opens; a thread deleted while open closes it.
#[gpui::test]
fn a_thread_closes_with_its_channel_keeps_its_draft_and_goes_when_deleted(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    vcx.simulate_input("half");
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(thread_shown(&shell, &mut vcx), None, "its channel was left");
    assert!(vcx.debug_bounds("thread-panel").is_none());
    let draft = vcx.read_entity(&models, |m, cx| {
        m.drafts
            .read(cx)
            .get(owncord_viewmodel::DraftKey {
                session: session(),
                channel: ch(50),
            })
            .to_owned()
    });
    assert_eq!(draft, "half");

    vcx.simulate_keystrokes("alt-up");
    click(&mut vcx, "thread-chip-3");
    let text = vcx.read_entity(&shell, |s, cx| {
        s.thread_panel().read(cx).composer().value(cx).to_string()
    });
    assert_eq!(text, "half", "the draft came back");

    thread_delta(&models, &mut vcx, 3, Vec::new());
    assert_eq!(thread_shown(&shell, &mut vcx), None, "deleted");
    assert!(vcx.debug_bounds("thread-chip-3").is_none());
    assert!(vcx.debug_bounds("member-list").is_some());
}
