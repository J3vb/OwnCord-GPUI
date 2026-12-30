//! Pictures in the viewer.

use super::*;

/// Waits, in real time, until `name` is drawn `width` wide.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn width_soon(vcx: &mut VisualTestContext, name: &'static str, width: Pixels) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if vcx
            .debug_bounds(name)
            .is_some_and(|b| b.size.width == width)
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

fn composer_focused(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
}

/// A click on a picture opens the viewer over the window on that picture
/// (UI-22); the arrow keys, the arrows and the thumbnails step through the
/// message's pictures, wrapping round; +/- and the buttons zoom; Escape
/// closes it and gives the focus back.
#[gpui::test]
fn a_picture_opens_the_viewer_which_steps_and_closes_on_escape(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1", "p2"], 0);
    assert!(composer_focused(&shell, &mut vcx));
    assert_eq!(viewer(&shell, &mut vcx), None);

    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    let full = bounds(&mut vcx, "image-viewer");
    assert_eq!((full.size.width, full.size.height), (px(1280.), px(720.)));
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    assert!(drawn_soon(&mut vcx, "image-viewer-thumb-2"));
    let focused = vcx.update(|w, cx| shell.read(cx).viewer_focused(w, cx));
    assert_eq!(focused, Some(true));
    assert!(vcx.debug_bounds("image-viewer-save").is_some());
    assert!(
        vcx.debug_bounds("image-viewer-open").is_none(),
        "an attachment has no public address to open"
    );

    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 3)), "wraps round");
    vcx.simulate_keystrokes("left");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    click(&mut vcx, "image-viewer-prev");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    click(&mut vcx, "image-viewer-next");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    click(&mut vcx, "image-viewer-thumb-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 3)));

    let zoom = |vcx: &mut VisualTestContext| vcx.update(|_, cx| shell.read(cx).viewer_zoom(cx));
    vcx.simulate_keystrokes("=");
    assert_eq!(zoom(&mut vcx), Some(130));
    vcx.simulate_keystrokes("-");
    assert_eq!(zoom(&mut vcx), Some(100));
    click(&mut vcx, "image-viewer-zoom-in");
    assert_eq!(zoom(&mut vcx), Some(130));
    click(&mut vcx, "image-viewer-fit");
    assert_eq!(zoom(&mut vcx), Some(100));
    click(&mut vcx, "image-viewer-zoom-out");
    vcx.simulate_keystrokes("right");
    assert_eq!(
        zoom(&mut vcx),
        Some(100),
        "a step shows the next picture fitted"
    );

    vcx.simulate_keystrokes("escape");
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
    assert!(composer_focused(&shell, &mut vcx), "the focus comes back");

    click(&mut vcx, "picture-12-0");
    click(&mut vcx, "image-viewer-close");
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(composer_focused(&shell, &mut vcx));
}

/// Ten thumbnails are wider than a small window: they scroll, and the one of
/// the picture on show is in view.
#[gpui::test]
fn the_thumbnails_follow_the_picture_in_a_small_window(cx: &mut TestAppContext) {
    let ids = ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9"];
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &ids, 0);
    click(&mut vcx, "picture-12-1");
    vcx.simulate_resize(size(px(320.), px(480.)));
    vcx.run_until_parked();
    let in_view = |vcx: &mut VisualTestContext, thumb: &'static str| {
        let strip = bounds(vcx, "image-viewer-strip");
        let count = bounds(vcx, "image-viewer-position");
        assert!(strip.left() >= px(0.) && strip.right() <= count.left());
        assert!(count.right() <= px(320.), "{count:?}");
        let thumb = bounds(vcx, thumb);
        assert_eq!(thumb.size.width, px(48.));
        thumb.left() >= strip.left() && thumb.right() <= strip.right()
    };
    assert!(in_view(&mut vcx, "image-viewer-thumb-1"));
    assert!(!in_view(&mut vcx, "image-viewer-thumb-9"));
    vcx.simulate_keystrokes("left left");
    assert_eq!(viewer(&shell, &mut vcx), Some((9, 10)));
    vcx.run_until_parked();
    assert!(in_view(&mut vcx, "image-viewer-thumb-9"));
    assert!(!in_view(&mut vcx, "image-viewer-thumb-1"));

    let at = bounds(&mut vcx, "image-viewer-strip").center();
    small_windows::scroll_by(&mut vcx, at, point(px(800.), px(0.)));
    assert!(in_view(&mut vcx, "image-viewer-thumb-0"));
}

/// Edge case (a): an edit that drops the picture on show steps to one
/// that is left; deleting the message closes the viewer, and so does the
/// end of the session, without a panic and with the focus given back.
#[gpui::test]
fn deleting_or_editing_the_message_under_the_viewer(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;

    let (shell, mut vcx, models, _, row) = with_pictures(cx, "trip", &["p0", "p1", "p2"], 0);
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));

    let mut edited = (*row).clone();
    edited.attachments = Arc::from(vec![picture("p0"), picture("p2")]);
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::new(edited),
        },
    );
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)), "p2, in p1's place");
    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 2)));

    apply(
        &models,
        &mut vcx,
        4,
        DeltaKind::MessageRemoved {
            window,
            key: row.key,
        },
    );
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
    assert!(composer_focused(&shell, &mut vcx));
    assert!(vcx.debug_bounds("picture-12-0").is_none());
}

/// Edge case (a), the session: its end closes the viewer.
#[gpui::test]
fn the_end_of_the_session_closes_the_viewer(cx: &mut TestAppContext) {
    let (shell, mut vcx, models, _, _) = with_pictures(cx, "trip", &["p0"], 0);
    click(&mut vcx, "picture-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
    assert!(
        vcx.debug_bounds("image-viewer-prev").is_none(),
        "one picture: no arrows"
    );
    apply(
        &models,
        &mut vcx,
        3,
        owncord_client::types::DeltaKind::SessionEnded,
    );
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
}

/// Waits, in real time, until `name` is no longer drawn.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn gone_soon(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if vcx.debug_bounds(name).is_none() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Edge case (b): the window-size decode fails. The viewer keeps the
/// message-size picture and offers Retry image; nothing is fetched again
/// until it is pressed.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn a_failed_full_size_decode_keeps_the_small_one_and_retries_once(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, pics, _) = with_pictures(cx, "trip", &["p0"], 2);
    assert!(drawn_soon(&mut vcx, "picture-12-0"));
    // The row's own decode asks first, so it gets the fetch that works.
    assert!(fetched_soon(&mut vcx, &pics, 1));
    click(&mut vcx, "picture-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
    assert!(drawn_soon(&mut vcx, "image-viewer-full-failed"));
    assert!(
        drawn_soon(&mut vcx, "image-viewer-picture"),
        "the small one stays"
    );
    assert_eq!(pics.fetched(), 2);
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(pics.fetched(), 2, "no fetch loop");

    pics.fail_from.store(0, std::sync::atomic::Ordering::SeqCst);
    click(&mut vcx, "image-viewer-retry");
    assert!(gone_soon(&mut vcx, "image-viewer-full-failed"));
    assert!(fetched_soon(&mut vcx, &pics, 3));
    assert!(vcx.debug_bounds("image-viewer-picture").is_some());
}

/// An image link the user let load joins the message's pictures; it has
/// Open original and Save, and it and an attachment both have Copy, which
/// puts the picture itself on the clipboard.
#[gpui::test]
fn an_image_link_steps_with_the_attachments_and_opens_in_the_browser(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) =
        with_pictures(cx, "look https://i.example.net/cat.png", &["p0"], 0);
    // The picture's box changes to its own size once it decodes.
    assert!(drawn_soon(&mut vcx, "external-open-12-0"));
    assert!(width_soon(&mut vcx, "external-open-12-0", px(64.)));
    click(&mut vcx, "external-open-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)));
    assert!(vcx.debug_bounds("image-viewer-open").is_some());
    assert!(vcx.debug_bounds("image-viewer-save").is_some());
    assert!(vcx.debug_bounds("image-viewer-copy").is_some());
    vcx.simulate_keystrokes("left");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 2)));
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    click(&mut vcx, "image-viewer-copy");
    assert!(copied_picture_soon(&mut vcx));
    vcx.simulate_keystrokes("right");
    click(&mut vcx, "image-viewer-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://i.example.net/cat.png")
    );
}

/// Waits for the PNG of the picture on show to be on the clipboard.
fn copied_picture_soon(vcx: &mut VisualTestContext) -> bool {
    for _ in 0..100 {
        let item = vcx.read_from_clipboard();
        let png = item.is_some_and(|item| {
            item.entries().iter().any(|e| {
                matches!(e, gpui::ClipboardEntry::Image(i) if i.format == gpui::ImageFormat::Png)
            })
        });
        if png {
            return true;
        }
        // Copy waits on the app's clock, the decode on a real thread.
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
        run_for(vcx, 1);
    }
    false
}

/// Lets the app and the picture threads run for `ticks` of 50 ms.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn run_for(vcx: &mut VisualTestContext, ticks: usize) {
    for _ in 0..ticks {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Three photos that do not all fit the picture memory: the viewer keeps
/// what it shows and each is decoded for the window once.
#[gpui::test]
fn the_viewer_decodes_pictures_that_do_not_all_fit_only_once(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, pics, _) = with_pictures(cx, "trip", &["big0", "big1", "big2"], 0);
    vcx.simulate_resize(size(px(1920.), px(1200.)));
    // Half the budget, so three photos of a test's size are too many.
    vcx.update(|_, cx| owncord_services::set_pictures_in_view(false, cx));
    assert!(drawn_soon(&mut vcx, "picture-12-1"));
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    let decodes = |path: &str| {
        let paths = pics.paths.lock().unwrap();
        paths.iter().filter(|p| *p == path).count()
    };
    let large = ["0", "1", "2"].map(|n| format!("/api/v1/files/big{n}"));
    for _ in 0..600 {
        if large.iter().all(|p| decodes(p) > 0) {
            break;
        }
        run_for(&mut vcx, 1);
    }
    run_for(&mut vcx, 100);
    assert_eq!(large.each_ref().map(|p| decodes(p)), [1, 1, 1]);
}
