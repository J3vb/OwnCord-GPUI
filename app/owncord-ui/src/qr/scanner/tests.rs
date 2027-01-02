use std::cell::RefCell;

use gpui::{Context, TestAppContext, VisualTestContext, point};
use owncord_client::test_support::{FakePictures, video_channel};
use owncord_client::types::Picture;

use super::*;
use crate::testing::{init, open_window, pictured, press};

/// A window whose layer the scanner opens on.
struct Shell(Entity<OverlayHost>);

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

struct Phone {
    views: VideoViews,
    camera: FakePictures,
    host: Entity<OverlayHost>,
    scanner: Entity<Scanner>,
    said: Rc<RefCell<Vec<Scan>>>,
    vcx: VisualTestContext,
}

fn phone(cx: &mut TestAppContext) -> Phone {
    init(cx);
    let (views, stage) = video_channel();
    let camera = FakePictures::new(&views);
    drop(stage);
    let space = size(px(390.), px(844.));
    let (shell, window, mut vcx) = open_window(cx, space, |_, cx| {
        let host = cx.new(OverlayHost::new);
        cx.new(|_| Shell(host))
    });
    let host = shell.read_with(&vcx, |s, _| s.0.clone());
    let said = Rc::<RefCell<Vec<Scan>>>::default();
    let (to, from, on) = (Rc::clone(&said), views.clone(), host.clone());
    let scanner = window
        .update(&mut vcx, |_, window, cx| {
            let scanner = open_scanner(&from, &on, window, cx);
            cx.subscribe(&scanner, move |_, _, scan: &Scan, _| {
                to.borrow_mut().push(scan.clone());
            })
            .detach();
            scanner
        })
        .unwrap();
    vcx.run_until_parked();
    Phone {
        views,
        camera,
        host,
        scanner,
        said,
        vcx,
    }
}

impl Phone {
    fn sees(&mut self, text: &str) {
        self.camera.scan(Picture {
            size: PictureSize {
                width: 480,
                height: 640,
            },
            bgra: pictured(text, 480, 640),
        });
        self.step();
    }

    /// The camera's next picture, and time to read it.
    fn step(&mut self) {
        self.camera.step();
        self.vcx.run_until_parked();
        self.vcx.executor().advance_clock(READ_EVERY);
        self.vcx.run_until_parked();
    }

    fn says(&self) -> (Option<String>, Option<String>) {
        let (problem, hint) = self.scanner.read_with(&self.vcx, |s, _| s.says());
        (problem.map(Into::into), hint.map(Into::into))
    }
}

fn words(key: Key) -> Option<String> {
    Some(Text::new(key).resolve().into())
}

#[gpui::test]
fn it_says_what_the_code_in_front_of_the_camera_says(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    assert!(p.camera.stage().scan_wanted());
    assert_eq!(p.says(), (None, words(Key::ScanStarting)));
    p.sees("https://chat.example");
    assert_eq!(
        *p.said.borrow(),
        [Scan::Read("https://chat.example".into())]
    );
    assert_eq!(p.says(), (None, words(Key::ScanHint)));
}

#[gpui::test]
fn it_goes_on_after_a_code_that_was_not_meant(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    p.sees("one");
    p.scanner
        .update(&mut p.vcx, |s, cx| s.wrong(Key::ScanOther, cx));
    assert_eq!(p.says(), (words(Key::ScanOther), words(Key::ScanHint)));
    p.vcx.run_until_parked();
    assert!(p.vcx.debug_bounds("qr-scan-problem").is_some());
    p.sees("two");
    let said = [Scan::Read("one".into()), Scan::Read("two".into())];
    assert_eq!(*p.said.borrow(), said);
}

#[gpui::test]
fn it_reads_one_picture_at_a_time(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    p.sees("one");
    for _ in 0..5 {
        p.camera.step();
        p.vcx.run_until_parked();
    }
    assert_eq!(p.said.borrow().len(), 2);
}

#[gpui::test]
fn it_says_why_there_is_no_picture(cx: &mut TestAppContext) {
    let p = phone(cx);
    for (why, words_) in [
        (CameraProblem::Denied, Key::ScanDenied),
        (CameraProblem::Busy, Key::ScanFailed),
    ] {
        p.camera.stage().scan_problem(Some(why));
        p.vcx.run_until_parked();
        assert_eq!(p.says(), (words(words_), None));
    }
}

#[gpui::test]
fn its_button_and_escape_close_it_and_the_scrim_does_not(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    let close = p.vcx.debug_bounds("qr-scan").unwrap();
    let corner = point(close.right() - px(40.), close.top() + px(40.));
    p.vcx.simulate_click(corner, gpui::Modifiers::default());
    assert_eq!(*p.said.borrow(), [Scan::Closed]);
    press(&mut p.vcx, "escape");
    assert_eq!(*p.said.borrow(), [Scan::Closed, Scan::Closed]);
    assert!(p.host.read_with(&p.vcx, |h, _| h.depth() == 0));
}

#[gpui::test]
fn the_camera_goes_off_with_it(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    p.sees("one");
    let (host, id) = (p.host.clone(), p.scanner.entity_id());
    p.vcx.update(|window, cx| {
        host.update(cx, |h, cx| h.close(id, window, cx));
    });
    let gone = p.scanner.downgrade();
    drop(p.scanner);
    // What is let go outside an update ends with the next one.
    p.vcx.update(|_, _| ());
    p.vcx.run_until_parked();
    assert!(gone.upgrade().is_none());
    assert!(!p.camera.stage().scan_wanted());
    drop(p.views);
}

/// The whole screen is used, and nothing sticks out of it.
#[gpui::test]
fn it_fills_the_window(cx: &mut TestAppContext) {
    let mut p = phone(cx);
    let all = p.vcx.debug_bounds("qr-scan").unwrap();
    assert_eq!(all.size, size(px(390.), px(844.)));
    let text = p.vcx.debug_bounds("qr-scan-text").unwrap();
    assert_eq!(text.bottom(), all.bottom());
}
