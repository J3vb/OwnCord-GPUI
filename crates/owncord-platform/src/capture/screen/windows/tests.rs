//! What a computer without a graphics card (Wine, the test machines) shows of
//! it. The card's own encoder is tried by hand with `examples/share_test.rs`.

use std::rc::Rc;
use std::sync::mpsc::sync_channel;

use owncord_testutil::needs;
use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

use super::capture::{Capture, Grab};
use super::duplication::Duplication;
use super::encoder::{Encoder, Input, Want, vendor_id};
use super::gpu::Gpu;
use super::*;
use crate::media_foundation::Started as Running;
use crate::screen::rules::fit;
use crate::screen::{Encoded, Event, Method, Output, Picture, Pixels, Shape, Share};
use std::time::{Duration, Instant};

fn link() -> Arc<Link> {
    Arc::new(Link::new())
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
            SourceId::Portal { .. } => panic!("{source:?}"),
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
            Event::Picked { .. } => return,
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
fn a_window_that_does_not_show_is_hidden() {
    assert!(hidden(SourceId::Window {
        window: 1,
        process: 0,
    }));
    assert!(!hidden(SourceId::Screen { monitor: 1 }));
}

#[test]
fn a_share_runs_or_says_why_not() {
    let screen = monitors().first().map(|m| number(m.handle.0));
    let Some(screen) = needs("screen", screen) else {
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
    let Some(screen) = needs("screen", monitors().into_iter().next()) else {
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
            assert_eq!(*size, fit(screen.size, request.shape.max));
        }
        [Told::Ended(ScreenProblem::Unsupported | ScreenProblem::Failed)] => {
            let _ = needs("capture", None::<()>);
        }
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
    let Some(screen) = needs("screen", monitors().into_iter().next()) else {
        return;
    };
    let gpu = Gpu::without_video(Some(screen.handle)).map(Arc::new).ok();
    let Some(gpu) = needs("graphics device", gpu) else {
        return;
    };
    let link = link();
    let source = SourceId::Screen {
        monitor: number(screen.handle.0),
    };
    let capture = Capture::start(&request(source), None, &gpu, &link, 1).ok();
    if let Some(mut capture) = needs("capture", capture) {
        let grab = first(|| capture.newest(), &link);
        assert_eq!(grab.content, screen.size);
        assert!(grab.at.elapsed() < Duration::from_secs(20));
    }
    let duplication = Duplication::start(&gpu, &link).ok();
    if let Some(mut duplication) = needs("desktop duplication", duplication) {
        let grab = first(|| duplication.newest(), &link);
        assert_eq!(grab.content, screen.size);
        the_device_stays_free(&gpu, &link);
    }
}

/// The scaling and the encoder use the device while the thread of Desktop
/// Duplication looks for the next picture, also when the screen stands still.
fn the_device_stays_free(gpu: &Gpu, link: &Link) {
    let mut waited: Vec<Duration> = (0..40)
        .map(|_| {
            link.bell.wait(Duration::from_millis(10));
            let start = Instant::now();
            // SAFETY: a plain call on a live context.
            unsafe { gpu.context.Flush() };
            start.elapsed()
        })
        .collect();
    waited.sort_unstable();
    let usual = waited[waited.len() / 2];
    assert!(usual < Duration::from_millis(10), "{waited:?}");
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
    let Some(_running) = needs("Media Foundation", Running::new().ok()) else {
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
    let encoder = Encoder::software(want, &link()).ok();
    let Some(mut encoder) = needs("software encoder", encoder) else {
        return;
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
    let taken = encoder.set_bitrate(250_000);
    let now = if taken { 250_000 } else { 500_000 };
    assert_eq!(encoder.want.bitrate, now);
}

#[test]
fn every_screen_has_a_small_picture_and_a_closed_window_has_none() {
    let screens = sources().unwrap();
    let screens = screens.iter().map(|s| s.id);
    let gone = SourceId::Window {
        window: 1,
        process: u32::MAX,
    };
    let ids: Vec<_> = std::iter::once(gone)
        .chain(screens.filter(|id| matches!(id, SourceId::Screen { .. })))
        .collect();
    let place = Size {
        width: 320,
        height: 200,
    };
    let mut got = Vec::new();
    // A machine that has a capture gives them all.
    let works = captures(ids.get(1).copied()).then_some(());
    let works = needs("capture", works).is_some();
    let mut take = |index: usize, preview: crate::screen::Preview| {
        let (width, height) = (preview.size.width as usize, preview.size.height as usize);
        assert_eq!(preview.bgra.len(), width * height * 4);
        assert!(preview.bgra.iter().skip(3).step_by(4).all(|a| *a == 255));
        got.push((index, preview.size));
        true
    };
    let result = crate::screen::previews(&ids, place, &mut take, &|| true);
    println!("previews of {} screens: {result:?}, {got:?}", ids.len() - 1);
    let mut places: Vec<_> = got.iter().map(|(index, _)| *index).collect();
    places.sort_unstable();
    if works {
        assert_eq!(result, Ok(()));
        assert_eq!(places, (1..ids.len()).collect::<Vec<_>>());
    } else {
        assert!(!places.contains(&0));
    }

    // Nobody wants them any more: none is waited for.
    let mut none = |_, _| panic!("not wanted");
    let result = crate::screen::previews(&ids, place, &mut none, &|| false);
    assert!(result.is_ok() || !works);
}

/// Whether a capture of `screen` gives a picture on this machine.
fn captures(screen: Option<SourceId>) -> bool {
    let _com = Com::start();
    let Some((source, gpu)) = screen.zip(Gpu::without_video(None).map(Arc::new).ok()) else {
        return false;
    };
    let link = link();
    let Ok(mut capture) = Capture::start(&request(source), None, &gpu, &link, 1) else {
        return false;
    };
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        link.bell.wait(Duration::from_millis(50));
        if matches!(capture.newest(), Ok(Some(_))) {
            return true;
        }
    }
    false
}
