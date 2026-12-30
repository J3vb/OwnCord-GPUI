//! Jumping to a message.

use super::*;

/// A jump flashes the message without changing its height, and the flash
/// ends on its own.
#[gpui::test]
fn a_jumped_to_message_flashes_then_fades(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let before = bounds(&mut vcx, "message-row-10");
    let target = fixtures::messages(fixtures::GENERAL, 12)[10]
        .server_id()
        .unwrap();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::JumpTarget {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        message: target,
                        landing: owncord_client::types::JumpLanding::Found,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let flash = bounds(&mut vcx, "jump-flash");
    let row = bounds(&mut vcx, "message-row-10");
    assert_eq!(
        row.size.height, before.size.height,
        "the flash keeps the height"
    );
    assert_eq!(flash.origin.y, row.origin.y);
    assert_eq!(flash.size.height, row.size.height);

    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(1500));
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-flash").is_none(),
        "the flash ends after 1.5 s"
    );
}

/// A jump the list cannot show leaves no mark behind for later.
#[gpui::test]
fn a_jump_the_list_cannot_show_leaves_no_mark(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageId, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let w = WindowKey(ch(fixtures::GENERAL));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::JumpTarget {
                        window: w,
                        message: MessageId::new(999).unwrap(),
                        landing: owncord_client::types::JumpLanding::Found,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let mark = vcx.update(|_, cx| {
        models
            .read(cx)
            .open_window(w)
            .and_then(|win| win.read(cx).highlight())
    });
    assert_eq!(mark, None);
}

/// A jump to a deleted message and one whose history could not be read say
/// so, each in its own words; one that lands says nothing.
#[gpui::test]
fn a_jump_that_does_not_land_says_why(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, JumpLanding, MessageId, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let there = fixtures::messages(fixtures::GENERAL, 12)[10]
        .server_id()
        .unwrap();
    let gone = MessageId::new(999).unwrap();
    let mut answer = |rev, message, landing| {
        let kind = DeltaKind::JumpTarget {
            window: WindowKey(ch(fixtures::GENERAL)),
            message,
            landing,
        };
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
            });
        });
        vcx.run_until_parked();
        toast_texts(&mut vcx)
    };
    assert_eq!(answer(2, there, JumpLanding::Found), Vec::<String>::new());
    let gone_text = "That message no longer exists.";
    assert_eq!(answer(3, gone, JumpLanding::Gone), [gone_text]);
    let failed_text = "Couldn't jump to that message. Try again.";
    assert_eq!(
        answer(4, gone, JumpLanding::Failed),
        [gone_text, failed_text]
    );
}

/// A hit whose channel is gone by now stays put and says so.
#[gpui::test]
fn a_hit_in_a_channel_that_is_gone_says_so(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let before = open_channel(&shell, &mut vcx);
    let hits = vec![hit(100, 77, "old", 1, "The lobby link")];
    script(&sent, 0, Ok(fixtures::search_page(hits, None)));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-hit-0");
    assert_eq!(open_channel(&shell, &mut vcx), before);
    assert!(sent.jumps.borrow().is_empty(), "no jump asked for");
    assert_eq!(toast_texts(&mut vcx), ["That channel isn't available."]);
    bounds(&mut vcx, "search-window");
}

/// A pasted link into a thread is a way there once the thread is known, and
/// the text it was typed as until then.
#[gpui::test]
fn a_pasted_link_into_a_thread_opens_it(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("owncord://message/50/103");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let added = DeltaKind::MessagesAppended {
        window: WindowKey(ch(fixtures::GENERAL)),
        rows: rows[12..].to_vec(),
    };
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), vec![added]), cx);
        });
    });
    vcx.run_until_parked();
    let follow = |vcx: &mut VisualTestContext| {
        let body = bounds(vcx, "message-body-12");
        let start = body.origin + gpui::point(px(12.), body.size.height / 2.);
        vcx.simulate_click(start, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    follow(&mut vcx);
    assert_eq!(thread_shown(&shell, &mut vcx), None);

    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    follow(&mut vcx);
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert_eq!(
        sent.jumps.borrow().as_slice(),
        [(
            session(),
            WindowKey(ch(50)),
            owncord_client::types::MessageId::new(103).unwrap()
        )]
    );
}
