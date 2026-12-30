//! What a message says when an action does not go through, what is greyed
//! out while it cannot be used, and the thread panel's width and starter.

use owncord_client::types::{
    ActionOutcome, AttemptId, ConnectionState, DeltaGroup, DeltaKind, Rev, WsErrorCode,
};
use owncord_ui::toast::{clear, shown};

use super::*;

fn wide() -> Size<Pixels> {
    size(px(1400.), px(720.))
}

fn connection(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, up: bool) {
    let state = if up {
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        }
    } else {
        ConnectionState::Reconnecting {
            failures: 1,
            retry_at: std::time::Instant::now() + Duration::from_secs(30),
            why: None,
            can_retry_now: true,
        }
    };
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.set_state(session(), &state);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// Pinning says it worked; a refusal says what did not, by its reason.
#[gpui::test]
fn an_action_says_how_it_ended(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, wide());
    let message = row_id(9);
    let mut said = |outcome, action| {
        sent.thread_outcome.set(Some(outcome));
        vcx.update(|_, cx| {
            shell.update(cx, |s, cx| match action {
                "pin" => s.set_pinned(ch(fixtures::GENERAL), message, true, cx),
                "unpin" => s.set_pinned(ch(fixtures::GENERAL), message, false, cx),
                "delete" => s.delete_message(ch(fixtures::GENERAL), message, cx),
                _ => s.toggle_reaction(ch(fixtures::GENERAL), message, "x".into(), false, cx),
            });
        });
        vcx.run_until_parked();
        // Cleared, as a text that still shows is not shown twice.
        vcx.update(|_, cx| {
            let last = shown(cx).pop();
            clear(cx);
            last.map(|t| t.message)
        })
    };
    let refused = |code| ActionOutcome::Refused(Some(code));
    let done = ActionOutcome::Done;
    assert_eq!(said(done, "delete"), None, "the row goes, that is enough");
    assert_eq!(said(done, "react"), None);
    assert_eq!(said(done, "pin").as_deref(), Some("Message pinned"));
    assert_eq!(said(done, "unpin").as_deref(), Some("Message unpinned"));
    // Each way it can go wrong has its own words: it did not go out, nobody
    // knows, or the server said no and why.
    let unsure = "No answer from the server. Look at the message before you try again.";
    for action in ["pin", "unpin", "delete"] {
        for (outcome, words) in [
            (
                ActionOutcome::NotSent,
                "Not connected. Try again when you're back online.",
            ),
            (ActionOutcome::Unconfirmed, unsure),
            (
                refused(WsErrorCode::Forbidden),
                "You don't have permission to do that.",
            ),
            (
                refused(WsErrorCode::NotFound),
                "That message no longer exists.",
            ),
            (
                refused(WsErrorCode::RateLimited),
                "Too many requests. Try again later.",
            ),
        ] {
            assert_eq!(
                said(outcome, action).as_deref(),
                Some(words),
                "{action} {outcome:?}"
            );
        }
    }
    assert_eq!(
        said(refused(WsErrorCode::Internal), "delete").as_deref(),
        Some("Couldn't delete the message. It is still there. Try again.")
    );
    assert_eq!(
        said(refused(WsErrorCode::ReactionLimit), "react").as_deref(),
        Some("This message has reached the reaction limit (20).")
    );
    assert_eq!(
        said(refused(WsErrorCode::RateLimited), "react").as_deref(),
        Some("Slow down! Please wait before reacting again.")
    );
}

/// A second press on Pin while the first is on its way asks for nothing and
/// says nothing; the next one after the answer goes out.
#[gpui::test]
fn a_second_press_on_pin_waits_for_the_first(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, wide());
    sent.action_wait.set(Duration::from_secs(1));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-pin-9");
    click(&mut vcx, "hover-pin-9");
    assert_eq!(sent.actions.borrow().len(), 1);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    let said = vcx.update(|_, cx| shown(cx));
    let said: Vec<&str> = said.iter().map(|t| &*t.message).collect();
    assert_eq!(said, ["Message pinned"]);
    click(&mut vcx, "hover-pin-9");
    assert_eq!(sent.actions.borrow().len(), 2);
}

/// Offline, reactions, Delete and Create Thread are greyed out with the
/// reason and do nothing; Reply and Copy Text stay, and all of it comes
/// back with the connection.
#[gpui::test]
fn what_needs_the_server_is_greyed_out_offline(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, wide());
    let on = |vcx: &mut VisualTestContext, n, label: &str| {
        let menu = message_menu(&shell, vcx, n);
        let item = menu.iter().find(|i| i.label() == label).unwrap();
        (item.is_enabled(), item.detail_text().map(str::to_owned))
    };
    threads_on(&models, &mut vcx, 2);
    connection(&models, &mut vcx, false);
    let why = Some("Reconnecting\u{2026}".to_owned());
    assert_eq!(on(&mut vcx, 9, "Add reaction"), (false, why.clone()));
    assert_eq!(on(&mut vcx, 9, "Create thread"), (false, why.clone()));
    assert_eq!(on(&mut vcx, 11, "Delete message"), (false, why));
    assert_eq!(on(&mut vcx, 9, "Reply"), (true, None));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-quick-0-9");
    assert!(
        sent.actions.borrow().is_empty(),
        "a greyed out button does nothing"
    );

    connection(&models, &mut vcx, true);
    assert_eq!(on(&mut vcx, 9, "Add reaction"), (true, None));
    hover(&mut vcx, "message-row-8");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-quick-0-9");
    assert_eq!(sent.actions.borrow().len(), 1);
}

/// While timed out, and in a channel that takes no reactions, the reaction
/// buttons say so.
#[gpui::test]
fn reactions_say_why_they_are_off(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, wide());
    let why = |vcx: &mut VisualTestContext| {
        let menu = message_menu(&shell, vcx, 9);
        let add = menu.iter().find(|i| i.label() == "Add reaction").unwrap();
        add.detail_text().unwrap_or_default().to_owned()
    };
    let now = owncord_viewmodel::now_unix_ms();
    posting(&models, &mut vcx, 3, (true, true), Some(now + 600_000));
    let said = why(&mut vcx);
    assert!(
        said.starts_with("You can't add reactions until "),
        "{said:?}"
    );
    posting(&models, &mut vcx, 4, (true, true), Some(now - 1_000));
    assert_eq!(why(&mut vcx), "", "a timeout that ended locks nothing");

    let channels = (fixtures::channels().iter())
        .map(|c| {
            let mut c = (**c).clone();
            c.can_react = Some(false);
            Arc::new(c)
        })
        .collect();
    let tree = DeltaKind::ChannelTreeChanged { channels };
    vcx.update(|_, cx| {
        let group = DeltaGroup::new(session(), Rev(5), vec![tree]);
        models.update(cx, |m, cx| m.apply_group(group, cx));
    });
    vcx.run_until_parked();
    assert_eq!(why(&mut vcx), "You can't add reactions in this channel.");
}

/// The handle on the thread panel's left edge resizes it, by mouse and by
/// key; the width is kept, and a double click brings the default back.
#[gpui::test]
fn the_thread_panel_is_resized_by_its_edge(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, wide());
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let width = |vcx: &mut VisualTestContext| f32::from(bounds(vcx, "thread-panel").size.width);
    let kept = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| models.read(cx).layout.read(cx).thread_width())
    };
    assert_eq!((width(&mut vcx), kept(&mut vcx)), (380., None));

    let drag = |vcx: &mut VisualTestContext, dx: f32| {
        let from = bounds(vcx, "thread-resize").center();
        let to = gpui::point(from.x + px(dx), from.y);
        vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        vcx.run_until_parked();
        vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        vcx.run_until_parked();
    };
    drag(&mut vcx, -120.);
    assert_eq!((width(&mut vcx), kept(&mut vcx)), (500., Some(500)));
    vcx.simulate_keystrokes("right");
    vcx.run_until_parked();
    assert_eq!((width(&mut vcx), kept(&mut vcx)), (484., Some(484)));
    // The chat keeps its room, and the member list while it shows.
    drag(&mut vcx, -900.);
    assert_eq!(width(&mut vcx), 512.);
    click(&mut vcx, "toggle-members");
    drag(&mut vcx, -900.);
    assert_eq!(width(&mut vcx), 760.);

    // A smaller window draws it narrower and keeps what was chosen.
    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    assert_eq!((width(&mut vcx), kept(&mut vcx)), (640., Some(760)));

    let at = bounds(&mut vcx, "thread-resize").center();
    vcx.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    vcx.run_until_parked();
    assert_eq!((width(&mut vcx), kept(&mut vcx)), (380., None));
}

/// A thread whose first message the channel has not loaded reads it on its
/// own; when it is not to be had the panel says so, and a connection that
/// comes back asks again.
#[gpui::test]
fn the_thread_panel_reads_its_starter(cx: &mut TestAppContext) {
    // High enough for the chip to show under the offline bar.
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1400.), px(800.)));
    let far = MessageId::new(7_777).unwrap();
    let mut old = map_vote(true);
    old.starter = Some(far);
    thread_delta(&models, &mut vcx, 2, vec![old]);
    connection(&models, &mut vcx, false);
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-starter-unavailable").is_some());

    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[1]).clone();
    row.key = owncord_client::types::MessageKey::Server(far);
    sent.pins.borrow_mut().push(Arc::new(row));
    connection(&models, &mut vcx, true);
    assert!(vcx.debug_bounds("thread-starter").is_some());
    assert!(vcx.debug_bounds("thread-starter-unavailable").is_none());
}
