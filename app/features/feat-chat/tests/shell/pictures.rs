//! Spoilers, stickers and animated pictures.

use super::*;

/// A click on the picture in the viewer zooms to 300% and back; the end of
/// a drag is no click.
#[gpui::test]
fn a_click_in_the_viewer_zooms_and_a_drag_does_not(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1"], 0);
    click(&mut vcx, "picture-12-0");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let zoom = |vcx: &mut VisualTestContext| vcx.update(|_, cx| shell.read(cx).viewer_zoom(cx));
    click(&mut vcx, "image-viewer-picture");
    assert_eq!(zoom(&mut vcx), Some(300));
    let from = gpui::point(px(640.), px(360.));
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::default());
    let to = from + gpui::point(px(30.), px(0.));
    vcx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_eq!(zoom(&mut vcx), Some(300), "that was a drag");
    vcx.simulate_click(from, gpui::Modifiers::default());
    assert_eq!(zoom(&mut vcx), Some(100));
}

/// A click beside the picture closes the viewer, also between the arrows and
/// the edge. The end of a drag does not, nor the click that closes a menu,
/// nor one on the bar.
#[gpui::test]
fn a_click_beside_the_picture_closes_the_viewer(cx: &mut TestAppContext) {
    use gpui::{Modifiers, MouseButton};
    let (_shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1"], 0);
    click(&mut vcx, "picture-12-0");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let picture = bounds(&mut vcx, "image-viewer-picture");
    let stage = vcx.update(|w, _| w.viewport_size());
    let beside = gpui::point(px(10.), stage.height / 2. - px(80.));
    assert!(!picture.contains(&beside));

    vcx.simulate_mouse_down(picture.center(), MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(beside, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(beside, MouseButton::Left, Modifiers::none());
    bounds(&mut vcx, "image-viewer-picture");

    right_click(&mut vcx, "image-viewer-picture");
    vcx.simulate_click(beside, Modifiers::none());
    vcx.run_until_parked();
    bounds(&mut vcx, "image-viewer-picture");
    click(&mut vcx, "image-viewer-meta");
    click(&mut vcx, "image-viewer-next");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));

    vcx.simulate_click(beside, Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("image-viewer").is_none());
}

/// Edge case (a): a picture marked as a spoiler is covered and not loaded
/// until its cover is clicked. The viewer leaves it out among the others,
/// and shows it alone when opened on it.
#[gpui::test]
fn a_spoiler_picture_is_covered_and_opens_alone(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "SPOILER_p1", "p2"], 0);
    assert!(vcx.debug_bounds("picture-spoiler-12-1").is_some());
    assert!(vcx.debug_bounds("picture-12-1").is_none());
    click(&mut vcx, "picture-12-2");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)), "p0 and p2");
    vcx.simulate_keystrokes("escape");

    click(&mut vcx, "picture-spoiler-12-1");
    assert_eq!(viewer(&shell, &mut vcx), None, "the first click reveals");
    assert!(vcx.debug_bounds("picture-spoiler-12-1").is_none());
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
}

/// Edge case: a moderator removes the picture the reader uncovered. The next
/// one takes its place and keeps its own cover.
#[gpui::test]
fn a_removed_picture_leaves_the_next_one_covered(cx: &mut TestAppContext) {
    let ids = ["SPOILER_p0", "SPOILER_p1"];
    let (_, mut vcx, models, _, row) = with_pictures(cx, "trip", &ids, 0);
    click(&mut vcx, "picture-spoiler-12-0");
    assert!(vcx.debug_bounds("picture-spoiler-12-0").is_none());
    let mut row = (*row).clone();
    row.attachments = row.attachments.iter().skip(1).cloned().collect();
    let kind = owncord_client::types::DeltaKind::MessageReplaced {
        window: WindowKey(ch(fixtures::GENERAL)),
        row: Arc::new(row),
    };
    apply(&models, &mut vcx, 10, kind);
    assert!(vcx.debug_bounds("picture-spoiler-12-0").is_some());
}

/// A right click on a picture opens the picture's menu, in the message and
/// in the viewer; next to it, the message's.
#[expect(clippy::disallowed_methods, reason = "the decode runs in real time")]
#[gpui::test]
fn a_right_click_on_a_picture_opens_its_menu(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "https://i.example.net/cat.png", &[], 0);
    // The box takes the picture's own size once it is there; a menu open at
    // that moment would close (G-575).
    let loaded = |vcx: &mut VisualTestContext| {
        assert!(drawn_soon(vcx, "external-open-12-0"));
        bounds(vcx, "external-open-12-0").size == size(px(64.), px(48.))
    };
    for _ in 0..300 {
        if loaded(&mut vcx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(loaded(&mut vcx));
    let right = |vcx: &mut VisualTestContext, at: gpui::Point<Pixels>| {
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::default());
        vcx.run_until_parked();
    };
    let copy_link = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new())));
        // Copy Image comes first where the clipboard takes images.
        let presses = if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            1
        } else {
            2
        };
        for _ in 0..presses {
            vcx.simulate_keystrokes("down");
        }
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        vcx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()))
    };
    let at = bounds(&mut vcx, "external-open-12-0").center();
    right(&mut vcx, at);
    let url = Some("https://i.example.net/cat.png".to_owned());
    assert_eq!(copy_link(&mut vcx), url);
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].message, "Link copied");

    click(&mut vcx, "external-open-12-0");
    assert!(viewer(&shell, &mut vcx).is_some());
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let at = bounds(&mut vcx, "image-viewer-picture").center();
    right(&mut vcx, at);
    assert_eq!(copy_link(&mut vcx), url);
    assert!(viewer(&shell, &mut vcx).is_some(), "still open");
}

/// Replaces row 12 with a sticker message of `id`.
fn show_sticker(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    row: &owncord_client::types::MessageRow,
    rev: u64,
    id: Option<i64>,
) {
    use owncord_client::types::{DeltaKind, MessageSticker};
    let mut row = row.clone();
    row.set_content("[Sticker: Wave]");
    row.sticker = Some(MessageSticker {
        id,
        name: "Wave".into(),
    });
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        models,
        vcx,
        rev,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::new(row),
        },
    );
}

/// A sticker message shows its image alone in a 160 px box; edge case (a):
/// one whose sticker was deleted before it was read shows the grey line and
/// fetches nothing.
#[gpui::test]
fn a_sticker_message_shows_its_image_or_that_it_was_deleted(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, row) = with_pictures(cx, "hi", &[], 0);
    show_sticker(&models, &mut vcx, &row, 3, Some(3));
    let b = bounds(&mut vcx, "sticker-12");
    assert_eq!((b.size.width, b.size.height), (px(160.), px(160.)));
    assert!(fetched_soon(&mut vcx, &pics, 1));

    show_sticker(&models, &mut vcx, &row, 4, None);
    assert!(vcx.debug_bounds("sticker-12").is_none());
    let line = bounds(&mut vcx, "sticker-deleted-12");
    assert!(line.size.height < px(40.));
    assert_eq!(pics.fetched(), 1);
}

/// Edge case (b): a sticker deleted after its message was loaded. The server
/// answers 404: the grey line shows and the row keeps its height.
#[gpui::test]
fn a_sticker_gone_from_the_server_keeps_the_rows_height(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, row) = with_pictures(cx, "hi", &[], 0);
    pics.no_stickers
        .store(true, std::sync::atomic::Ordering::SeqCst);
    show_sticker(&models, &mut vcx, &row, 3, Some(3));
    let before = bounds(&mut vcx, "message-row-12").size.height;
    assert!(drawn_soon(&mut vcx, "sticker-deleted-12"));
    assert_eq!(bounds(&mut vcx, "message-row-12").size.height, before);
    assert_eq!(pics.fetched(), 1, "not asked again on a redraw");
}

/// A big picture comes as the server's preview in the message and as the
/// file itself in the viewer; edge case: a server that makes no previews is
/// asked for the file in both.
#[gpui::test]
fn a_big_picture_loads_as_the_servers_preview_in_a_message(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, ServerPolicies};
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "trip", &["p0"], 0);
    let paths = |pics: &Pics| pics.paths.lock().unwrap().clone();
    assert!(fetched_soon(&mut vcx, &pics, 1));
    assert_eq!(paths(&pics), ["/api/v1/files/p0/thumb"]);
    click(&mut vcx, "picture-12-0");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    assert!(fetched_soon(&mut vcx, &pics, 2));
    assert_eq!(paths(&pics)[1..], ["/api/v1/files/p0"]);
    vcx.simulate_keystrokes("escape");

    let mut policies = ServerPolicies::default();
    policies.upload.thumbnails = false;
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        },
    );
    vcx.update(|w, _| w.refresh());
    assert!(fetched_soon(&mut vcx, &pics, 3));
    assert_eq!(paths(&pics)[2..], ["/api/v1/files/p0"]);
}

/// Lets `seconds` pass on the test clock in steps, with real time between
/// them for the frames decoded on the runtime's threads.
#[expect(
    clippy::disallowed_methods,
    reason = "the frames are decoded on real runtime threads, outside the test clock"
)]
fn pass(vcx: &mut VisualTestContext, seconds: u32) {
    for _ in 0..seconds * 2 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
    }
}

/// A GIF plays while it is on screen (UI-24) and stops after ten seconds; its
/// play button plays it again, its pause button stops it, and neither opens
/// the viewer.
#[gpui::test]
fn a_gif_plays_for_ten_seconds_and_its_button_plays_it_again(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    pass(&mut vcx, 5);
    assert!(vcx.debug_bounds("picture-12-0-moving").is_some());
    assert!(vcx.debug_bounds("picture-12-0-play").is_none());
    pass(&mut vcx, 8);
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());

    click(&mut vcx, "picture-12-0-play");
    assert!(vcx.debug_bounds("picture-12-0-moving").is_some());
    pass(&mut vcx, 2);
    click(&mut vcx, "picture-12-0-pause");
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    assert_eq!(viewer(&shell, &mut vcx), None);
    click(&mut vcx, "picture-12-0");
    assert!(
        vcx.debug_bounds("picture-12-0-moving").is_some(),
        "its middle plays it"
    );
}

/// Edge case: the window loses the focus while a GIF plays. It stands still,
/// takes no more frames, and goes on when the window is active again.
#[gpui::test]
fn a_gif_stands_still_while_the_window_is_not_active(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    pass(&mut vcx, 15);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}

/// With reduced motion a GIF shows its first frame and plays while hovered.
#[gpui::test]
fn reduced_motion_plays_a_gif_only_while_hovered(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, cx| {
        window.activate_window();
        cx.set_reduce_motion(true);
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-play"));
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    let at = bounds(&mut vcx, "picture-12-0").center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-still"));
}

/// With Animate GIFs off a GIF shows its first frame and plays while hovered.
#[gpui::test]
fn animate_gifs_off_plays_a_gif_only_while_hovered(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, cx| {
        window.activate_window();
        feat_chat::set_animate_gifs(false, cx);
        window.refresh();
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-play"));
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    let at = bounds(&mut vcx, "picture-12-0").center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-still"));

    vcx.update(|window, cx| {
        feat_chat::set_animate_gifs(true, cx);
        window.refresh();
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}

/// Edge case: a GIF scrolls off screen while it plays. It is not decoded any
/// more, and plays anew when it comes back.
#[gpui::test]
fn a_gif_scrolled_away_plays_again_on_its_return(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (_, mut vcx, models, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    let at = bounds(&mut vcx, "picture-12-0").center();
    let texts: Vec<String> = (0..53).map(|n| format!("line {n}")).collect();
    let window = WindowKey(ch(fixtures::GENERAL));
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts)[13..].to_vec();
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::MessagesAppended { window, rows },
    );
    assert!(vcx.debug_bounds("picture-12-0").is_none(), "off screen");
    pass(&mut vcx, 15);
    for _ in 0..60 {
        if vcx.debug_bounds("picture-12-0").is_some() {
            break;
        }
        vcx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(60.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("picture-12-0").is_some());
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(200.))),
        ..Default::default()
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}
