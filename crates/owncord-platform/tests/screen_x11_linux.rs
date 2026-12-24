//! Sharing on X11 against a real server without a screen (Xvfb): what can be
//! shared is listed, and the pictures of a window and of a screen are read
//! while the window is covered, changed, resized, minimised and closed. One
//! test per file: it points this process at its own display.

#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "a test waits for the X server and counts its own pictures; tests only"
)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use owncord_platform::screen::{
    Event, Method, Output, Pixels, Request, ScreenProblem, Shape, Share, Size, Source, SourceId,
    previews, sources, window_is_on,
};
use owncord_platform::taskbar::NativeWindow;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    PropMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// As if another app had the windows: this one's own are not listed.
const OTHER: u32 = 4242;
const RED: u32 = 0x00ff_0000;
const GREEN: u32 = 0x0000_ff00;
const BLUE: u32 = 0x0000_00ff;

struct Display(Child);

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts a server and points this process at it.
fn display() -> Display {
    let mut child = Command::new("Xvfb")
        .args(["-displayfd", "1", "-screen", "0", "800x600x24", "-noreset"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("Xvfb is installed (CI installs it)");
    let mut number = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut number)
        .unwrap();
    for (name, value) in [
        ("DISPLAY", format!(":{}", number.trim())),
        ("WAYLAND_DISPLAY", String::new()),
        ("XDG_SESSION_TYPE", "x11".to_owned()),
    ] {
        // SAFETY: the only test in this binary sets these before it starts
        // any thread that reads the environment.
        unsafe { std::env::set_var(name, value) };
    }
    Display(child)
}

/// The desktop: a window manager and the apps on it.
struct Desktop {
    x: RustConnection,
    root: Window,
    /// From the back to the front.
    windows: Vec<Window>,
}

impl Desktop {
    fn new() -> Self {
        let (x, screen) = x11rb::connect(None).unwrap();
        let root = x.setup().roots[screen].root;
        Self {
            x,
            root,
            windows: Vec::new(),
        }
    }

    fn atom(&self, name: &str) -> u32 {
        let asked = self.x.intern_atom(false, name.as_bytes()).unwrap();
        asked.reply().unwrap().atom
    }

    fn numbers(&self, window: Window, name: &str, kind: AtomEnum, value: &[u32]) {
        let name = self.atom(name);
        self.x
            .change_property32(PropMode::REPLACE, window, name, kind, value)
            .unwrap();
    }

    fn window(&mut self, title: &str, process: u32, at: (i16, i16), size: (u16, u16)) -> Window {
        let window = self.x.generate_id().unwrap();
        let look = CreateWindowAux::new().background_pixel(RED);
        let kind = WindowClass::INPUT_OUTPUT;
        self.x
            .create_window(
                0, window, self.root, at.0, at.1, size.0, size.1, 0, kind, 0, &look,
            )
            .unwrap();
        let (name, utf8) = (self.atom("_NET_WM_NAME"), self.atom("UTF8_STRING"));
        self.x
            .change_property8(PropMode::REPLACE, window, name, utf8, title.as_bytes())
            .unwrap();
        self.numbers(window, "_NET_WM_PID", AtomEnum::CARDINAL, &[process]);
        self.x.map_window(window).unwrap();
        self.windows.push(window);
        self.manage();
        window
    }

    /// Tells what a window manager tells.
    fn manage(&self) {
        let list = "_NET_CLIENT_LIST_STACKING";
        self.numbers(self.root, list, AtomEnum::WINDOW, &self.windows);
        self.x.sync().unwrap();
    }

    fn paint(&self, window: Window, colour: u32) {
        let look = ChangeWindowAttributesAux::new().background_pixel(colour);
        self.x.change_window_attributes(window, &look).unwrap();
        self.x.clear_area(false, window, 0, 0, 0, 0).unwrap();
        self.x.sync().unwrap();
    }

    fn point(&self, x: i16, y: i16) {
        self.x
            .warp_pointer(x11rb::NONE, self.root, 0, 0, 0, 0, x, y)
            .unwrap();
        self.x.sync().unwrap();
    }
}

fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

/// What a share told, without the bytes.
#[derive(Debug, PartialEq)]
enum Told {
    /// The size that is sent from now on.
    Started(Size),
    Picture {
        size: Size,
        pixels: Vec<u32>,
    },
    Ended(ScreenProblem),
}

/// Shares `source`; each picture comes with its colours in the middle and at
/// `look`.
fn share(source: SourceId, cursor: bool, look: (usize, usize)) -> (Share, Receiver<Told>) {
    let request = Request {
        source,
        shape: Shape {
            max: size(1920, 1080),
            fps: 60,
            bitrate: 0,
        },
        output: Output::Pictures,
        cursor,
        method: Method::Auto,
        priority: false,
    };
    let (send, told) = channel();
    let share = Share::start(
        request,
        Box::new(move |event: Event<'_>| {
            let event = match event {
                Event::Started(started) => Told::Started(started.size),
                Event::Picture(picture) => {
                    let Pixels::Bgra { bgra, stride, size } = picture.pixels else {
                        panic!("no plain picture");
                    };
                    let (x, y) = (size.width as usize / 2, size.height as usize / 2);
                    let at = |(x, y): (usize, usize)| {
                        let pixel = &bgra[y * stride + x * 4..][..3];
                        u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 0])
                    };
                    let pixels = vec![at((x, y)), at(look)];
                    Told::Picture { size, pixels }
                }
                Event::Ended(problem) => Told::Ended(problem),
                _ => return,
            };
            let _ = send.send(event);
        }),
    );
    (share.unwrap(), told)
}

/// Waits until a picture is of `size` with `pixels`.
fn wait_for(told: &Receiver<Told>, what: &str, size: Size, pixels: [u32; 2]) {
    let wanted = Told::Picture {
        size,
        pixels: pixels.to_vec(),
    };
    let end = Instant::now() + Duration::from_secs(10);
    let mut last = None;
    while Instant::now() < end {
        match told.recv_timeout(Duration::from_secs(1)) {
            Ok(event) if event == wanted => return,
            Ok(event) => last = Some(event),
            Err(_) => {}
        }
    }
    panic!("{what}: {last:?}");
}

/// The next size that is sent.
fn next_size(told: &Receiver<Told>) -> Size {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match told.recv_timeout(Duration::from_secs(5)).unwrap() {
            Told::Started(size) => return size,
            other => assert!(Instant::now() < end, "no new size: {other:?}"),
        }
    }
}

/// Why the share ends.
fn ended(told: &Receiver<Told>) -> ScreenProblem {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        match told.recv_timeout(Duration::from_secs(5)).unwrap() {
            Told::Ended(problem) => return problem,
            _ => assert!(Instant::now() < end, "it goes on"),
        }
    }
}

fn named<'a>(all: &'a [Source], title: &str) -> &'a Source {
    all.iter().find(|s| s.title == title).unwrap()
}

#[test]
fn screens_and_windows_are_listed_and_shared() {
    let _display = display();
    let mut desktop = Desktop::new();
    desktop.point(790, 590);
    let notes = desktop.window("Notes", OTHER, (100, 100), (400, 300));
    let above = desktop.window("Zeichnung \u{1f3a8}", OTHER, (200, 150), (300, 300));
    let own = std::process::id();
    let ours = desktop.window("This app", own, (500, 400), (300, 180));
    let bar = desktop.window("Panel", OTHER, (0, 580), (800, 20));
    let dock = [desktop.atom("_NET_WM_WINDOW_TYPE_DOCK")];
    desktop.numbers(bar, "_NET_WM_WINDOW_TYPE", AtomEnum::ATOM, &dock);
    desktop.manage();
    desktop.paint(above, BLUE);

    let all = sources().unwrap();
    let titles: Vec<_> = all.iter().map(|s| (s.title.as_str(), s.size)).collect();
    assert_eq!(
        titles,
        [
            ("", size(800, 600)),
            ("Zeichnung \u{1f3a8}", size(300, 300)),
            ("Notes", size(400, 300)),
        ]
    );
    let (screen, window) = (all[0].id, named(&all, "Notes").id);
    // Its process is the one that made it, not the one it says.
    assert!(matches!(window, SourceId::Window { process, .. } if process == own));

    // Our own window is on that screen, also with only a corner of it.
    let SourceId::Screen { monitor } = screen else {
        panic!("{screen:?}");
    };
    let on = |monitor| window_is_on(NativeWindow::X11(ours), monitor);
    assert!(on(monitor) && !on(monitor + 1));
    for (x, seen) in [(790, true), (800, false), (500, true)] {
        let moved = ConfigureWindowAux::new().x(x);
        desktop.x.configure_window(ours, &moved).unwrap();
        desktop.x.sync().unwrap();
        assert_eq!(on(monitor), seen, "{x}");
    }

    // A picture of each to pick from; one that is gone has none.
    let gone = SourceId::Window {
        window: 1,
        process: OTHER,
    };
    let mut got = Vec::new();
    previews(
        &[gone, screen, window],
        size(100, 75),
        &mut |at, preview| {
            let (across, down) = (preview.size.width as usize, preview.size.height as usize);
            let middle = (down / 2 * across + across / 2) * 4;
            got.push((at, preview.size, preview.bgra[middle..][..4].to_vec()));
            true
        },
        &|| true,
    )
    .unwrap();
    assert_eq!(
        got,
        [
            (1, size(100, 75), vec![255, 0, 0, 255]),
            (2, size(100, 75), vec![0, 0, 255, 255]),
        ]
    );

    // Whole, though another window is over it.
    let (running, told) = share(window, true, (5, 5));
    wait_for(&told, "red", size(400, 300), [RED, RED]);
    desktop.paint(notes, GREEN);
    wait_for(&told, "green", size(400, 300), [GREEN, GREEN]);

    let larger = ConfigureWindowAux::new().width(500).height(200);
    desktop.x.configure_window(notes, &larger).unwrap();
    desktop.paint(notes, GREEN);
    wait_for(&told, "resized", size(500, 200), [GREEN, GREEN]);

    // Its shadow is no part of it, also when it is told after the size.
    let shadow = |sides| {
        desktop.numbers(notes, "_GTK_FRAME_EXTENTS", AtomEnum::CARDINAL, sides);
        desktop.x.sync().unwrap();
    };
    shadow(&[20, 30, 10, 40]);
    wait_for(&told, "without shadow", size(450, 150), [GREEN, GREEN]);
    shadow(&[0; 4]);
    wait_for(&told, "without a shadow", size(500, 200), [GREEN, GREEN]);

    // Somebody drags its edge: one new size follows once it rests.
    let (dragged, sizes) = share(window, false, (5, 5));
    assert_eq!(next_size(&sizes), size(500, 200));
    for step in 1..=20 {
        let wider = ConfigureWindowAux::new().width(500 + step * 5);
        desktop.x.configure_window(notes, &wider).unwrap();
        desktop.x.sync().unwrap();
        std::thread::sleep(Duration::from_millis(40));
    }
    assert_eq!(next_size(&sizes), size(600, 200));
    drop(dragged);
    let before = ConfigureWindowAux::new().width(500);
    desktop.x.configure_window(notes, &before).unwrap();
    desktop.paint(notes, GREEN);
    wait_for(&told, "as before", size(500, 200), [GREEN, GREEN]);

    // Minimised it stays as it was, and goes on after that.
    desktop.x.unmap_window(notes).unwrap();
    desktop.x.sync().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    desktop.x.map_window(notes).unwrap();
    desktop.paint(notes, BLUE);
    wait_for(&told, "back", size(500, 200), [BLUE, BLUE]);

    // The pointer is seen on the window, and not where another covers it.
    desktop.point(105, 105);
    let pointer = || {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let event = told.recv_timeout(Duration::from_secs(5)).unwrap();
            if let Told::Picture { pixels, .. } = &event
                && pixels[0] == BLUE
                && pixels[1] != BLUE
            {
                break;
            }
            assert!(Instant::now() < end, "no pointer: {event:?}");
        }
    };
    pointer();
    // The user wants it seen no more, and then again.
    running.set_cursor(false);
    wait_for(&told, "switched off", size(500, 200), [BLUE, BLUE]);
    running.set_cursor(true);
    pointer();
    desktop.point(790, 590);
    wait_for(&told, "no pointer", size(500, 200), [BLUE, BLUE]);

    desktop.x.destroy_window(notes).unwrap();
    desktop.windows.retain(|w| *w != notes);
    desktop.manage();
    assert_eq!(ended(&told), ScreenProblem::Gone);
    drop(running);

    // Minimised for long it still shows its last picture; closed to the tray
    // it is gone, though its app only hid it.
    let player = desktop.window("Player", OTHER, (0, 0), (120, 80));
    let window = named(&sources().unwrap(), "Player").id;
    let (running, told) = share(window, false, (5, 5));
    wait_for(&told, "the player", size(120, 80), [RED, RED]);
    desktop.x.unmap_window(player).unwrap();
    desktop.x.sync().unwrap();
    std::thread::sleep(Duration::from_secs(5));
    assert!(!told.try_iter().any(|e| matches!(e, Told::Ended(_))));
    desktop.windows.retain(|w| *w != player);
    desktop.manage();
    assert_eq!(ended(&told), ScreenProblem::Gone);
    drop(running);

    // The whole screen, with what is on it.
    let (running, told) = share(screen, false, (210, 160));
    wait_for(&told, "the screen", size(800, 600), [BLUE, BLUE]);
    desktop.paint(above, GREEN);
    wait_for(&told, "its change", size(800, 600), [GREEN, GREEN]);
    drop(running);
    let end = Instant::now() + Duration::from_secs(10);
    while told.try_recv() != Err(std::sync::mpsc::TryRecvError::Disconnected) {
        assert!(Instant::now() < end, "it ends when nobody has it");
        std::thread::sleep(Duration::from_millis(20));
    }
}
