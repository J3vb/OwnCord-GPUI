//! Changing the profile picture and the banner (UI-82): the file picker, the
//! window that chooses the part that shows, and what the server answers.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "the file a user picks has to be there; tests only"
)]

mod common;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{bounds, click, open, open_tab, session};
use gpui::{
    Entity, Modifiers, MouseButton, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    point, px, size,
};
use owncord_client::images::{DecodedImage, decode, encode_png};
use owncord_client::types::{
    DeltaGroup, DeltaKind, MemberRow, PicturePlace, Rev, UploadError, UserId,
};
use owncord_services::init_picture_upload;
use owncord_viewmodel::{SettingsTab, ViewModels};

/// How long the server takes to answer.
const ANSWER: Duration = Duration::from_secs(1);

type Sent = (PicturePlace, Option<Arc<[u8]>>);

/// What the server got, and its refusals in order.
#[derive(Default)]
struct Server {
    got: Mutex<Vec<Sent>>,
    refuses: Mutex<Vec<UploadError>>,
}

struct Rig {
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
    server: Arc<Server>,
    files: Vec<PathBuf>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        for f in &self.files {
            drop(std::fs::remove_file(f));
        }
    }
}

fn start(cx: &mut TestAppContext) -> Rig {
    let (_, _, mut vcx, models) = open(cx);
    let server = Arc::new(Server::default());
    let (to, clock) = (Arc::clone(&server), cx.background_executor.clone());
    cx.update(|cx| {
        let send = move |at, place, picture| {
            assert_eq!(at, session());
            to.got.lock().unwrap().push((place, picture));
            let refused = to.refuses.lock().unwrap().pop();
            let answered = clock.timer(ANSWER);
            Box::pin(async move {
                answered.await;
                refused.map_or(Ok(()), Err)
            }) as _
        };
        init_picture_upload(Rc::new(send), cx);
    });
    open_tab(&mut vcx, &models, SettingsTab::Account);
    common::open_editor(&mut vcx);
    Rig {
        vcx,
        models,
        server,
        files: Vec::new(),
    }
}

impl Rig {
    /// Presses the button `name` and picks a file named `file` of `bytes`.
    fn pick(&mut self, name: &'static str, file: &str, bytes: &[u8]) {
        let path = std::env::temp_dir().join(format!("oc-{}-{file}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        self.files.push(path.clone());
        click(&mut self.vcx, name);
        self.vcx.simulate_path_prompt_response(|o| {
            assert!(o.files && !o.multiple && !o.directories);
            Some(vec![path])
        });
        self.vcx.run_until_parked();
    }

    fn answer(&mut self) {
        self.vcx.executor().advance_clock(ANSWER);
        self.vcx.run_until_parked();
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn toasts(&mut self) -> Vec<String> {
        let shown = self.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
        shown.into_iter().map(|t| t.message).collect()
    }

    fn got(&self) -> usize {
        self.server.got.lock().unwrap().len()
    }

    /// The last picture the server got, and its place.
    fn last(&self) -> (PicturePlace, DecodedImage) {
        let got = self.server.got.lock().unwrap();
        let (place, picture) = got.last().unwrap();
        (*place, decode(picture.as_ref().unwrap(), None).unwrap())
    }
}

/// 400 x 200: four stripes of 100 px, blue, green, red and white.
fn stripes() -> Vec<u8> {
    const BGRA: [[u8; 4]; 4] = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 255, 255],
    ];
    let row: Vec<u8> = (0..400).flat_map(|x: usize| BGRA[x / 100]).collect();
    encode_png(400, 200, &row.repeat(200)).unwrap()
}

/// A moving GIF of two frames, 1 x 1.
fn moving() -> Vec<u8> {
    let frame: &[u8] = &[
        0x21, 0xF9, 4, 0, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0,
    ];
    let mut out = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xFF\xFF\xFF".to_vec();
    out.extend_from_slice(frame);
    out.extend_from_slice(frame);
    out.push(0x3B);
    out
}

fn pixel(image: &DecodedImage, x: u32) -> [u8; 3] {
    let at = (x * 4) as usize;
    image.bgra()[at..at + 3].try_into().unwrap()
}

#[gpui::test]
fn the_part_in_the_circle_is_sent(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.pick("settings-avatar-change", "part.png", &stripes());
    assert!(r.drawn("picture-dialog"));
    assert_eq!(r.got(), 0, "nothing goes before the user says so");

    // The circle holds half of the width. Dragged far to the right, the
    // left half is in it, also when the pointer leaves the picture.
    let stage = bounds(&mut r.vcx, "crop-stage").center();
    let far = stage + point(px(900.), px(0.));
    let none = Modifiers::none();
    r.vcx.simulate_mouse_down(stage, MouseButton::Left, none);
    r.vcx.simulate_mouse_move(far, MouseButton::Left, none);
    r.vcx.simulate_mouse_up(far, MouseButton::Left, none);
    // Let go: the picture stays where it is.
    r.vcx.simulate_mouse_move(stage, None, none);
    click(&mut r.vcx, "picture-confirm");
    r.answer();
    let (place, sent) = r.last();
    assert_eq!(place, PicturePlace::Avatar);
    assert_eq!((sent.width(), sent.height()), (200, 200));
    assert_eq!(pixel(&sent, 50), [255, 0, 0], "blue");
    assert_eq!(pixel(&sent, 150), [0, 255, 0], "green");
    assert!(!r.drawn("picture-dialog"));
    assert_eq!(r.toasts(), ["Profile picture updated"]);
}

#[gpui::test]
fn the_wheel_and_the_keys_choose_too(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.pick("settings-banner-picture-change", "keys.png", &stripes());
    let stage = bounds(&mut r.vcx, "crop-stage").center();
    for _ in 0..12 {
        r.vcx.simulate_event(ScrollEvent {
            position: stage,
            delta: ScrollDelta::Pixels(point(px(0.), px(100.))),
            ..Default::default()
        });
    }
    // Four times as large: a quarter of the width shows. The frame looks to
    // the right until it is at the edge.
    r.vcx.simulate_keystrokes(&["right"; 60].join(" "));
    click(&mut r.vcx, "picture-confirm");
    let (place, sent) = r.last();
    assert_eq!(place, PicturePlace::Banner);
    assert_eq!((sent.width(), sent.height()), (100, 40));
    assert_eq!(pixel(&sent, 50), [255, 255, 255], "white");
}

#[gpui::test]
fn a_refused_picture_can_be_sent_again(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.server
        .refuses
        .lock()
        .unwrap()
        .push(UploadError::Refused(405));
    r.pick("settings-avatar-change", "again.png", &stripes());
    click(&mut r.vcx, "picture-confirm");
    // Busy: a second press sends nothing.
    click(&mut r.vcx, "picture-confirm");
    r.answer();
    assert_eq!(r.got(), 1);
    assert!(r.drawn("picture-problem") && r.toasts().is_empty());
    click(&mut r.vcx, "picture-confirm");
    r.answer();
    assert_eq!(r.got(), 2);
    assert!(!r.drawn("picture-dialog"));
}

#[gpui::test]
fn a_window_closed_while_it_sends_still_tells(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.server
        .refuses
        .lock()
        .unwrap()
        .push(UploadError::QuotaFull);
    r.pick("settings-avatar-change", "closed.png", &stripes());
    click(&mut r.vcx, "picture-confirm");
    click(&mut r.vcx, "picture-cancel");
    assert!(!r.drawn("picture-dialog") && r.toasts().is_empty());
    r.answer();
    assert_eq!(
        r.toasts(),
        ["Your storage is full. Delete files or ask a server admin."]
    );
}

#[gpui::test]
fn a_moving_picture_goes_up_as_it_is(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.pick("settings-avatar-change", "moves.gif", &moving());
    assert!(!r.drawn("picture-dialog"));
    r.answer();
    let sent = r.server.got.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent.0, PicturePlace::Avatar);
    assert_eq!(sent.1.unwrap()[..], moving()[..]);
    assert_eq!(r.toasts(), ["Profile picture updated"]);
}

#[gpui::test]
fn a_file_that_is_no_picture_says_so(cx: &mut TestAppContext) {
    let mut r = start(cx);
    r.pick("settings-avatar-change", "text.png", b"just text");
    assert!(!r.drawn("picture-dialog"));
    assert_eq!(r.toasts(), ["Choose a PNG, JPEG, WebP or GIF picture."]);
    assert_eq!(r.got(), 0);
}

#[gpui::test]
fn only_a_picture_that_is_there_can_be_removed(cx: &mut TestAppContext) {
    let mut r = start(cx);
    assert!(!r.drawn("settings-avatar-remove") && !r.drawn("settings-banner-picture-remove"));
    let mut row = MemberRow::new(UserId::new(1).unwrap(), "owl");
    row.banner = Some(Arc::from("/api/v1/files/strip"));
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let row = Arc::new(row);
            let change = vec![DeltaKind::MemberChanged { row }];
            m.apply_group(DeltaGroup::new(session(), Rev(50), change), cx);
        });
    });
    r.vcx.run_until_parked();
    assert!(!r.drawn("settings-avatar-remove"));
    click(&mut r.vcx, "settings-banner-picture-remove");
    r.answer();
    let sent = r.server.got.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent, (PicturePlace::Banner, None));
    assert_eq!(r.toasts(), ["Banner removed"]);
}

/// Edge case: the window is lower than the dialog. The dialog scrolls, so its
/// buttons can be reached.
#[gpui::test]
fn the_buttons_are_reached_in_a_small_window(cx: &mut TestAppContext) {
    for (w, h) in [(640., 400.), (320., 240.)] {
        let mut r = start(cx);
        r.pick("settings-avatar-change", "small.png", &stripes());
        r.vcx.simulate_resize(size(px(w), px(h)));
        r.vcx.run_until_parked();
        let below = bounds(&mut r.vcx, "picture-confirm").bottom() - px(h);
        assert!(below > px(0.), "the dialog is higher than the window");
        // Beside the picture, which the wheel makes larger.
        r.vcx.simulate_event(ScrollEvent {
            position: point(px(w / 2.), px(10.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-900.))),
            ..Default::default()
        });
        r.vcx.run_until_parked();
        for button in ["picture-confirm", "picture-cancel"] {
            let b = bounds(&mut r.vcx, button);
            assert!(b.top() > px(0.) && b.bottom() < px(h), "{button} {b:?}");
            assert!(b.left() > px(0.) && b.right() < px(w), "{button} {b:?}");
        }
        let confirm = bounds(&mut r.vcx, "picture-confirm").center();
        r.vcx.simulate_click(confirm, Modifiers::none());
        r.answer();
        assert_eq!(r.got(), 1);
    }
}
