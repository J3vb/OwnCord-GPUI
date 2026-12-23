//! What a computer without a graphics card (Wine, the test machines) shows of
//! it. The card's own encoder is tried by hand with `examples/share_test.rs`.

use std::rc::Rc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::sync_channel;

use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

use super::capture::{Capture, Grab};
use super::duplication::Duplication;
use super::encoder::{Encoder, Input, Want, vendor_id};
use super::gpu::Gpu;
use super::*;
use crate::media_foundation::Started as Running;
use crate::screen::{Bell, Encoded, Event, Method, Output, Picture, Pixels, Shape, Share};
use std::time::{Duration, Instant};

fn link() -> Arc<Link> {
    Arc::new(Link {
        alive: AtomicU64::new(0),
        made: Instant::now(),
        bell: Bell::default(),
        wishes: std::sync::Mutex::default(),
    })
}

fn request(source: SourceId) -> Request {
    Request {
        source,
        output: Output::Video,
        shape: Shape {
            max: Size {
                width: 1280,
                height: 720,
            },
            fps: 30,
            bitrate: 3_000_000,
        },
        cursor: true,
        method: Method::Auto,
        priority: false,
    }
}

#[test]
fn names_become_numbers() {
    let wide = |s: &str| s.encode_utf16().chain([0, 0]).collect::<Vec<_>>();
    assert_eq!(display_number(&wide(r"\\.\DISPLAY12")), 12);
    assert_eq!(display_number(&wide(r"WinDisc")), 0);
    assert_eq!(display_number(&[]), 0);
    assert_eq!(vendor_id("VEN_10DE"), Some(0x10DE));
    assert_eq!(vendor_id("ven_1002"), Some(0x1002));
    assert_eq!(vendor_id("NVIDIA"), None);
}

#[test]
fn the_list_leaves_out_this_process() {
    let sources = sources().unwrap();
    for source in &sources {
        match source.id {
            SourceId::Screen { .. } => assert!(source.size.width > 0, "{source:?}"),
            SourceId::Window { process, .. } => assert_ne!(process, std::process::id()),
        }
    }
}

/// What a share told.
#[derive(Debug, PartialEq)]
enum Told {
    Started(Size),
    Video(Encoded),
    Picture(Size),
    Ended(ScreenProblem),
}

/// Whether there is a pixel for every place.
fn whole(picture: &Picture<'_>) -> bool {
    let of = |size: Size| (size.width as usize, size.height as usize);
    match picture.pixels {
        Pixels::Nv12 { y, uv, stride } => {
            let (width, height) = of(picture.size);
            y.len() == stride * height && uv.len() == stride * (height / 2 - 1) + width
        }
        Pixels::Bgra { bgra, stride, size } => {
            let (width, height) = of(size);
            bgra.len() == stride * (height - 1) + width * 4
        }
    }
}

/// Everything a share tells within ten seconds, up to its end.
fn told(request: Request, until: impl Fn(&Told) -> bool) -> Vec<Told> {
    let (tell, hear) = sync_channel(1024);
    let share = Share::start(request, move |event| {
        let _ = tell.try_send(match event {
            Event::Started(started) => Told::Started(started.size),
            Event::Encoded(encoded) => Told::Video(encoded),
            Event::Picture(picture) => {
                assert!(whole(&picture), "{picture:?}");
                Told::Picture(picture.size)
            }
            Event::Ended(problem) => Told::Ended(problem),
        });
    })
    .unwrap();
    let start = Instant::now();
    let mut events = Vec::new();
    while let Ok(event) = hear.recv_timeout(Duration::from_secs(10)) {
        let last = until(&event) || start.elapsed() > Duration::from_secs(10);
        events.push(event);
        if last {
            break;
        }
    }
    assert!(share.stop(Duration::from_secs(5)), "the thread ends");
    events
}

#[test]
fn a_window_that_went_to_another_app_is_refused() {
    let _com = Com::start();
    // SAFETY: a plain question.
    let desktop = unsafe { GetDesktopWindow() };
    let gone = item(SourceId::Window {
        window: number(desktop.0),
        process: u32::MAX,
    });
    // Unsupported where Windows has no capture at all.
    assert!(
        matches!(gone, Err(ScreenProblem::Gone | ScreenProblem::Unsupported)),
        "{gone:?}"
    );
}

#[test]
fn a_share_runs_or_says_why_not() {
    let Some(screen) = monitors().first().map(|m| number(m.handle.0)) else {
        return;
    };
    let events = told(request(SourceId::Screen { monitor: screen }), |event| {
        matches!(event, Told::Video(_))
    });
    eprintln!("a share of the first screen: {events:?}");
    match events.last() {
        Some(Told::Video(first)) => {
            assert!(first.key);
            assert!(matches!(events.first(), Some(Told::Started(_))));
        }
        last => assert!(matches!(last, Some(Told::Ended(_))), "{last:?}"),
    }
}

/// Every computer that can capture can give pictures, also without a card
/// that makes video.
#[test]
fn a_screen_comes_as_pictures_without_an_encoder() {
    let _com = Com::start();
    let Some(screen) = monitors().into_iter().next() else {
        return;
    };
    let monitor = number(screen.handle.0);
    let request = Request {
        output: Output::Pictures,
        ..request(SourceId::Screen { monitor })
    };
    let events = told(request, |event| matches!(event, Told::Picture(_)));
    eprintln!("the first screen as pictures: {events:?}");
    match &events[..] {
        [Told::Started(started), Told::Picture(size)] => {
            assert_eq!(started, size);
            assert!(size.width <= 1280 && size.height <= 720, "{size:?}");
        }
        // No capture here at all.
        [Told::Ended(ScreenProblem::Unsupported | ScreenProblem::Failed)] => {}
        other => panic!("{other:?}"),
    }
}

/// Waits for the first picture.
fn first(mut newest: impl FnMut() -> Result<Option<Grab>, ScreenProblem>, link: &Link) -> Grab {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Some(grab) = newest().unwrap() {
            return grab;
        }
        link.bell.wait(Duration::from_millis(100));
    }
    panic!("no picture within ten seconds");
}

#[test]
fn both_ways_to_capture_give_the_whole_screen() {
    let _com = Com::start();
    let Some(screen) = monitors().into_iter().next() else {
        return;
    };
    let Ok(gpu) = Gpu::without_video(Some(screen.handle)).map(Arc::new) else {
        return;
    };
    let link = link();
    let source = SourceId::Screen {
        monitor: number(screen.handle.0),
    };
    match Capture::start(&request(source), &gpu, &link) {
        Ok(mut capture) => {
            let grab = first(|| capture.newest(), &link);
            assert_eq!(grab.content, screen.size);
            assert!(grab.at.elapsed() < Duration::from_secs(20));
        }
        Err(problem) => eprintln!("no capture here: {problem}"),
    }
    match Duplication::start(&gpu, &link) {
        Ok(mut duplication) => {
            let grab = first(|| duplication.newest(), &link);
            assert_eq!(grab.content, screen.size);
        }
        Err(problem) => eprintln!("no desktop duplication here: {problem}"),
    }
}

fn drain(encoder: &mut Encoder, into: &mut Vec<Encoded>) {
    while let Some(encoded) = encoder.finished().unwrap() {
        into.push(encoded);
    }
}

/// Windows' own encoder stands in for the card's: the same interface, but
/// with pictures in memory.
#[test]
fn an_encoder_gives_every_picture_back_and_a_keyframe_when_asked() {
    let Ok(_running) = Running::new() else {
        return;
    };
    let want = Want {
        size: Size {
            width: 320,
            height: 240,
        },
        fps: 30,
        bitrate: 500_000,
    };
    let mut encoder = match Encoder::software(want, &link()) {
        Ok(encoder) => encoder,
        Err(e) => {
            eprintln!("no software encoder here: {e}");
            return;
        }
    };
    let (mut made, mut given) = (Vec::new(), 0_u8);
    while given < 30 {
        // Until it has room again.
        drain(&mut encoder, &mut made);
        encoder.check(Instant::now()).unwrap();
        let mut nv12 = vec![given * 8; 320 * 240];
        nv12.resize(320 * 240 * 3 / 2, 128);
        let input = Input::Memory(Rc::new(nv12));
        if encoder
            .give(input, Instant::now(), given % 2 == 1, given == 20)
            .unwrap()
        {
            given += 1;
        }
    }
    drain(&mut encoder, &mut made);
    assert!(made.len() >= 25, "{} came back", made.len());
    assert!(made.first().unwrap().key);
    let keys: Vec<_> = (0..made.len()).filter(|n| made[*n].key).collect();
    assert_eq!(keys, [0, 20]);
    for (n, encoded) in made.iter().enumerate() {
        assert_eq!(encoded.repeat, n % 2 == 1);
        assert!(encoded.bytes.starts_with(&[0, 0, 0, 1]));
    }
    assert!(encoder.set_bitrate(250_000) || encoder.want.bitrate == 500_000);
}
