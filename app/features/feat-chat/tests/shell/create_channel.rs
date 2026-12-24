//! Making and deleting a channel (UI-109), and the server without channels
//! (UI-113).

use super::categories::{LIST, cat, categories};
use super::server_buttons::hold;
use super::*;
use owncord_client::ChannelError;
use owncord_client::types::{ChannelKind, ChannelOp, DeltaKind, NewChannel};
use owncord_viewmodel::Right;

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

fn made(sent: &Sent) -> Vec<NewChannel> {
    let ops = sent.managed.take().into_iter();
    ops.map(|op| match op {
        ChannelOp::CreateChannel(new) => new,
        other => panic!("{other:?}"),
    })
    .collect()
}

/// The "+" of a category opens the dialog on it without folding it; the
/// preview puts the new row where the channel lands, and a refusal keeps
/// what was typed.
#[gpui::test]
fn the_plus_makes_a_channel_in_its_category(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    categories(&models, &mut vcx, 70, LIST);
    assert!(!shown(&mut vcx, "create-channel-cat:1"), "no right to");
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    let header = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
    click(&mut vcx, "create-channel-cat:1");
    assert!(shown(&mut vcx, "channel-preview-new"));
    assert!(shown(&mut vcx, "channel-2"), "not folded");

    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "create-channel-error"), "no name");
    assert!(sent.managed.borrow().is_empty());
    vcx.simulate_input(" plans ");
    assert!(!shown(&mut vcx, "create-channel-error"));
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::NameTaken));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "create-channel-error"), "taken");
    click(&mut vcx, "channel-type-voice");
    click(&mut vcx, "create-channel-confirm");
    assert!(!shown(&mut vcx, "channel-preview"), "done");
    let asked = made(&sent);
    let got: Vec<_> = (asked.iter())
        .map(|n| (n.name.as_str(), n.kind, n.category))
        .collect();
    let want = |kind| ("plans", kind, Some(cat(1)));
    assert_eq!(got, [want(ChannelKind::Text), want(ChannelKind::Voice)]);
}

/// In the smallest window the dialog is as wide as the window, its buttons
/// show, and its last field can be scrolled to.
#[gpui::test]
fn the_dialog_fits_the_smallest_window(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    categories(&models, &mut vcx, 70, LIST);
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    let header = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
    click(&mut vcx, "create-channel-cat:1");
    vcx.simulate_resize(size(px(640.), px(480.)));
    vcx.run_until_parked();
    let dialog = bounds(&mut vcx, "create-channel");
    assert_eq!((dialog.left(), dialog.right()), (px(0.), px(640.)));
    assert!(dialog.top() >= px(0.) && dialog.bottom() <= px(480.));
    let buttons = bounds(&mut vcx, "create-channel-confirm");
    assert!(buttons.bottom() <= dialog.bottom());
    assert!(bounds(&mut vcx, "channel-category").top() > buttons.top());
    let over = bounds(&mut vcx, "channel-type-text").center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: over,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-2000.))),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert!(bounds(&mut vcx, "channel-category").bottom() <= buttons.top());
}

/// A category that is deleted while the dialog is open is not asked for.
#[gpui::test]
fn a_deleted_category_leaves_the_new_channel(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    let header = bounds(&mut vcx, "category-cat:9").center();
    vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
    click(&mut vcx, "create-channel-cat:9");
    vcx.simulate_input("plans");
    categories(&models, &mut vcx, 72, &[LIST[0], LIST[2]]);
    click(&mut vcx, "create-channel-confirm");
    assert_eq!(made(&sent)[0].category, None);
}

/// A server without channels says so. Who may make one gets the button; the
/// list comes back with the first channel.
#[gpui::test]
fn a_server_without_channels_offers_the_first(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(!shown(&mut vcx, "no-channels"));
    let none = DeltaKind::ChannelTreeChanged {
        channels: Vec::new().into(),
    };
    apply(&models, &mut vcx, 70, none);
    assert!(shown(&mut vcx, "no-channels"));
    assert!(!shown(&mut vcx, "create-first-channel"));
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    click(&mut vcx, "create-first-channel");
    vcx.simulate_input("general");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let asked = made(&sent);
    assert_eq!((asked.len(), asked[0].category), (1, None));
    let channels = fixtures::channels();
    let channels = channels.to_vec().into();
    apply(
        &models,
        &mut vcx,
        72,
        DeltaKind::ChannelTreeChanged { channels },
    );
    assert!(!shown(&mut vcx, "no-channels"));
}

/// Deleting asks first, and only who manages the channels is offered it.
#[gpui::test]
fn deleting_a_channel_asks_first(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext, id| shell.read_with(vcx, |s, cx| s.channel_menu(ch(id), cx));
    let offered = |items: &[_]| labels(items).contains(&"Delete Channel".into());
    assert!(!offered(&menu(&mut vcx, 2)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    assert!(offered(&menu(&mut vcx, 10)), "a voice channel too");
    let items = menu(&mut vcx, 2);
    choose(&mut vcx, &items, &["Delete Channel"]);
    click(&mut vcx, "delete-channel-cancel");
    assert!(sent.managed.borrow().is_empty());
    choose(&mut vcx, &items, &["Delete Channel"]);
    click(&mut vcx, "delete-channel-confirm");
    let channel = ch(2);
    assert_eq!(sent.managed.take(), [ChannelOp::DeleteChannel { channel }]);
}

/// A click on a notification shows another channel under the dialog: what is
/// typed still goes to the dialog, and the message box gets the keyboard once
/// it closes.
#[gpui::test]
fn the_dialog_keeps_the_keyboard_when_the_channel_changes(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    categories(&models, &mut vcx, 70, LIST);
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    let header = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
    click(&mut vcx, "create-channel-cat:1");
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ch(2));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    let in_box = |vcx: &mut VisualTestContext| {
        vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
    };
    assert!(!in_box(&mut vcx));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "channel-preview-new"), "closed");
    assert!(in_box(&mut vcx));
}

/// A DM or a thread that opens under the dialog waits for the keyboard too.
#[gpui::test]
fn the_dialog_keeps_the_keyboard_when_a_dm_or_a_thread_opens(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    categories(&models, &mut vcx, 70, LIST);
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    thread_delta(&models, &mut vcx, 72, vec![map_vote(true)]);
    vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(100, "ann", 2, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
    });
    for thread in [false, true] {
        let header = bounds(&mut vcx, "category-cat:1").center();
        vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
        click(&mut vcx, "create-channel-cat:1");
        vcx.update(|_, cx| {
            let navigator = models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                if thread {
                    n.open_thread(ch(50));
                } else {
                    n.open_dm_popup(ch(100));
                }
                cx.notify();
            });
        });
        vcx.run_until_parked();
        let in_box = |vcx: &mut VisualTestContext| {
            vcx.update(|w, cx| {
                let s = shell.read(cx);
                if thread {
                    s.thread_panel().read(cx).composer().is_focused(w, cx)
                } else {
                    s.dock().read(cx).composer().is_focused(w, cx)
                }
            })
        };
        assert!(!in_box(&mut vcx), "thread: {thread}");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!shown(&mut vcx, "channel-preview-new"), "closed");
        assert!(in_box(&mut vcx), "thread: {thread}");
    }
}

/// The preview of a server with many channels builds the rows in view, and the
/// wheel gets to the new one.
#[gpui::test]
fn a_long_preview_builds_the_rows_in_view(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    super::long_lists::many_channels(&models, &mut vcx, 72);
    let header = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_mouse_move(header, None, gpui::Modifiers::none());
    click(&mut vcx, "create-channel-cat:1");
    let rows = (100..400).filter(|n| shown(&mut vcx, format!("preview-channel-{n}").leak()));
    let rows = rows.count();
    assert!((3..30).contains(&rows), "{rows}");
    let row = |vcx: &mut VisualTestContext, n| bounds(vcx, format!("preview-channel-{n}").leak());
    let gap = row(&mut vcx, 101).top() - row(&mut vcx, 100).bottom();
    assert_eq!(gap, px(1.), "as in the channel list");
    let at = row(&mut vcx, 100).center();
    for _ in 0..90 {
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(gpui::point(px(0.), px(-150.))),
            ..ScrollEvent::default()
        });
        vcx.run_until_parked();
    }
    assert!(!shown(&mut vcx, "preview-channel-100"));
    assert!(shown(&mut vcx, "preview-channel-399"));
    assert!(shown(&mut vcx, "channel-preview-new"));
}
