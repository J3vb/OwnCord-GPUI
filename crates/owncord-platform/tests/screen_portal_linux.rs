//! Sharing on Wayland against a stub ScreenCast portal on a private session
//! bus and a real PipeWire: the desktop is asked once for each share, a no
//! and an early end are taken, and what PipeWire gives is read until the
//! user ends the share in the desktop. One test per file: it points this
//! process at its own bus and PipeWire.

#![cfg(target_os = "linux")]
#![expect(
    clippy::disallowed_methods,
    reason = "G-070: a test drives the runtime from its thread; tests only"
)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(missing_docs, reason = "the zbus interface macro writes methods")]

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use owncord_platform::screen::{
    Event, Method, Output, Pixels, Request, ScreenProblem, Shape, Share, Size, SourceId,
    desktop_picks, sources,
};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value};

const DESKTOP: &str = "/org/freedesktop/portal/desktop";
const PATIENCE: Duration = Duration::from_secs(20);

type Dict = HashMap<String, OwnedValue>;

/// What the user does with the desktop's question.
#[derive(Debug, Clone, Copy, PartialEq)]
enum User {
    Declines,
    Thinks,
    /// A screen.
    Picks(u32),
    PicksWindow(u32),
}

struct Stub {
    user: User,
    session: Option<OwnedObjectPath>,
    /// Kinds, more than one, pointer and memory of each question.
    asked: Vec<(u32, bool, u32, u32)>,
    questions: u32,
    closed: u32,
}

type Shared = Arc<Mutex<Stub>>;

struct SessionStub(Shared);

#[zbus::interface(name = "org.freedesktop.portal.Session")]
impl SessionStub {
    fn close(&self) {
        self.0.lock().unwrap().closed += 1;
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    #[zbus(signal)]
    async fn closed(
        emitter: &SignalEmitter<'_>,
        details: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<()>;
}

struct PortalStub {
    stub: Shared,
    rt: tokio::runtime::Handle,
}

fn text(options: &Dict, key: &str) -> String {
    String::try_from(options[key].try_clone().unwrap()).unwrap()
}

fn number(options: &Dict, key: &str) -> u32 {
    (options.get(key)).map_or(0, |v| u32::try_from(v.try_clone().unwrap()).unwrap())
}

impl PortalStub {
    /// Answers the request `options` names, from a task (the reply to the
    /// call goes first), and returns its path. Without `results` never.
    fn answer(
        &self,
        conn: &zbus::Connection,
        header: &zbus::message::Header<'_>,
        options: &Dict,
        results: Option<(u32, HashMap<&'static str, Value<'static>>)>,
    ) -> OwnedObjectPath {
        let sender = unique(header);
        let path = format!(
            "{DESKTOP}/request/{sender}/{}",
            text(options, "handle_token")
        );
        let path = OwnedObjectPath::try_from(path).unwrap();
        if let Some(results) = results {
            let (conn, at) = (conn.clone(), path.clone());
            self.rt.spawn(async move {
                let nobody = None::<zbus::names::BusName<'_>>;
                let request = "org.freedesktop.portal.Request";
                conn.emit_signal(nobody, &at, request, "Response", &results)
                    .await
                    .unwrap();
            });
        }
        path
    }
}

fn unique(header: &zbus::message::Header<'_>) -> String {
    let sender = header.sender().unwrap().to_string();
    sender.trim_start_matches(':').replace('.', "_")
}

#[zbus::interface(name = "org.freedesktop.portal.ScreenCast")]
impl PortalStub {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        5
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        7
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        7
    }

    async fn create_session(
        &self,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let token = text(&options, "session_handle_token");
        let path = format!("{DESKTOP}/session/{}/{token}", unique(&header));
        let session = OwnedObjectPath::try_from(path.clone()).unwrap();
        conn.object_server()
            .at(&session, SessionStub(Arc::clone(&self.stub)))
            .await
            .unwrap();
        self.stub.lock().unwrap().session = Some(session);
        let results = HashMap::from([("session_handle", Value::from(path))]);
        self.answer(conn, &header, &options, Some((0, results)))
    }

    async fn select_sources(
        &self,
        _session: ObjectPath<'_>,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let many = options["multiple"].try_clone().unwrap();
        self.stub.lock().unwrap().asked.push((
            number(&options, "types"),
            bool::try_from(many).unwrap(),
            number(&options, "cursor_mode"),
            number(&options, "persist_mode"),
        ));
        self.answer(conn, &header, &options, Some((0, HashMap::new())))
    }

    async fn start(
        &self,
        _session: ObjectPath<'_>,
        _parent: String,
        options: Dict,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> OwnedObjectPath {
        let user = {
            let mut stub = self.stub.lock().unwrap();
            stub.questions += 1;
            stub.user
        };
        let picks = |node: u32, kind: u32| {
            let about = HashMap::from([("source_type".to_owned(), Value::from(kind))]);
            let streams = Value::from(vec![(node, about)]);
            Some((0, HashMap::from([("streams", streams)])))
        };
        let results = match user {
            User::Thinks => None,
            User::Declines => Some((1, HashMap::new())),
            User::Picks(node) => picks(node, 1),
            User::PicksWindow(node) => picks(node, 2),
        };
        self.answer(conn, &header, &options, results)
    }

    fn open_pipe_wire_remote(&self, _session: ObjectPath<'_>, _options: Dict) -> OwnedFd {
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap();
        let socket = UnixStream::connect(Path::new(&runtime).join("pipewire-0")).unwrap();
        std::os::fd::OwnedFd::from(socket).into()
    }
}

/// A program that ends with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn point_at(name: &str, value: &str) {
    // SAFETY: the only test in this binary sets this before it starts any
    // thread that reads the environment.
    unsafe { std::env::set_var(name, value) };
}

/// A session bus and PipeWire of its own in `place`, which this process then
/// uses.
fn session(place: &Path) -> [Running; 2] {
    let mut bus = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon is installed (CI installs it)");
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let bus = Running(bus);
    point_at("DBUS_SESSION_BUS_ADDRESS", address.trim());
    point_at("WAYLAND_DISPLAY", "wayland-test");
    point_at("XDG_RUNTIME_DIR", place.to_str().unwrap());
    let pipewire = Command::new("pipewire")
        .stderr(Stdio::null())
        .spawn()
        .expect("pipewire is installed (CI installs it)");
    let pipewire = Running(pipewire);
    let socket = place.join("pipewire-0");
    until("PipeWire", || UnixStream::connect(&socket).is_ok());
    [bus, pipewire]
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn printed(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output();
    let output = output.unwrap_or_else(|e| panic!("{program} (CI installs it): {e}"));
    String::from_utf8(output.stdout).unwrap()
}

/// What stands for a screen: one colour, 320 x 200.
struct Screen(gst::Element);

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

impl Screen {
    fn new() -> Self {
        gst::init().unwrap();
        let pipeline = gst::parse::launch(
            "videotestsrc name=what pattern=red is-live=true \
             ! video/x-raw,format=BGRx,width=320,height=200,framerate=30/1 \
             ! valve name=minimised drop-mode=forward-sticky-events \
             ! pipewiresink mode=provide \
             stream-properties=\"props,media.class=Video/Source,node.name=the-screen\"",
        )
        .unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        Self(pipeline)
    }

    fn show(&self, pattern: &str) {
        let pipeline = self.0.downcast_ref::<gst::Pipeline>().unwrap();
        let what = pipeline.by_name("what").unwrap();
        what.set_property_from_str("pattern", pattern);
    }

    /// It gives nothing, as a minimised window.
    fn minimise(&self, minimised: bool) {
        let pipeline = self.0.downcast_ref::<gst::Pipeline>().unwrap();
        let valve = pipeline.by_name("minimised").unwrap();
        valve.set_property("drop", minimised);
    }

    /// Its number in PipeWire.
    fn node() -> u32 {
        Self::node_with("\"the-screen\"")
    }

    /// The highest rate the share asked for, once it is connected.
    fn most() -> String {
        let reader = Self::node_with("Stream/Input/Video").to_string();
        let mut most = None;
        until("a format", || {
            let format = printed("pw-cli", &["enum-params", &reader, "Format"]);
            let mut lines = format.lines().skip_while(|l| !l.contains("maxFramerate"));
            let rate = lines.find_map(|l| l.trim().strip_prefix("Fraction "));
            most = rate.map(str::to_owned);
            most.is_some()
        });
        most.unwrap()
    }

    /// The node that says `what` about itself.
    fn node_with(what: &str) -> u32 {
        let mut node = None;
        until(what, || {
            // "id 33, type PipeWire:Interface:Node/3", then its properties.
            let mut id = None;
            for line in printed("pw-cli", &["ls", "Node"]).lines() {
                if let Some(rest) = line.trim().strip_prefix("id ") {
                    id = rest.split(',').next().and_then(|n| n.parse().ok());
                } else if line.contains(what) {
                    node = id;
                }
            }
            node.is_some()
        });
        node.unwrap()
    }

    /// Connects it to whoever wants pictures, as the desktop's session
    /// manager does.
    fn connect() {
        until("a reader", || {
            let inputs = printed("pw-link", &["-i"]);
            let Some(input) = inputs.lines().find(|l| l.contains(":input")) else {
                return false;
            };
            let linked = Command::new("pw-link")
                .args(["the-screen:capture_1", input.trim()])
                .stderr(Stdio::null())
                .status();
            linked.unwrap().success()
        });
    }
}

/// What a share told, without the bytes.
#[derive(Debug, PartialEq)]
enum Told {
    /// Whether it is a window.
    Picked(bool),
    Started(String, Size),
    /// The colour in the middle.
    Picture(u32),
    Ended(ScreenProblem),
}

const SHAPE: Shape = Shape {
    max: Size {
        width: 1920,
        height: 1080,
    },
    fps: 30,
    bitrate: 0,
};

fn share(cursor: bool) -> (Share, Receiver<Told>) {
    let request = Request {
        source: desktop_picks(false).unwrap(),
        shape: SHAPE,
        output: Output::Pictures,
        cursor,
        method: Method::Auto,
        priority: false,
    };
    let (send, told) = channel();
    let tell = move |event: Event<'_>| {
        let event = match event {
            Event::Picked { window } => Told::Picked(window),
            Event::Started(started) => Told::Started(started.card, started.source),
            Event::Picture(picture) => {
                let Pixels::Bgra { bgra, stride, size } = picture.pixels else {
                    panic!("no plain picture");
                };
                let middle = size.height as usize / 2 * stride + size.width as usize / 2 * 4;
                let pixel = &bgra[middle..][..3];
                Told::Picture(u32::from_le_bytes([pixel[0], pixel[1], pixel[2], 0]))
            }
            Event::Ended(problem) => Told::Ended(problem),
            _ => return,
        };
        let _ = send.send(event);
    };
    (Share::start(request, Box::new(tell)).unwrap(), told)
}

/// The next thing told that `wanted` takes.
fn next(told: &Receiver<Told>, what: &str, wanted: impl Fn(&Told) -> bool) -> Told {
    let end = Instant::now() + PATIENCE;
    loop {
        let event = told.recv_timeout(PATIENCE);
        let event = event.unwrap_or_else(|e| panic!("{what}: {e}"));
        if wanted(&event) {
            return event;
        }
        assert!(Instant::now() < end, "{what}: {event:?}");
    }
}

fn ended(event: &Told) -> bool {
    matches!(event, Told::Ended(_))
}

#[test]
fn the_desktop_asks_and_pipewire_gives_the_pictures() {
    let place = std::env::temp_dir().join(format!("oc-portal-{}", std::process::id()));
    std::fs::create_dir_all(&place).unwrap();
    let _session = session(&place);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let stub = Arc::new(Mutex::new(Stub {
        user: User::Declines,
        session: None,
        asked: Vec::new(),
        questions: 0,
        closed: 0,
    }));
    let portal = PortalStub {
        stub: Arc::clone(&stub),
        rt: rt.handle().clone(),
    };
    let conn = rt.block_on(async {
        let name = "org.freedesktop.portal.Desktop";
        let builder = zbus::connection::Builder::session().unwrap();
        let builder = builder.serve_at(DESKTOP, portal).unwrap();
        builder.name(name).unwrap().build().await.unwrap()
    });

    // One thing to share, and another question each time.
    assert_eq!(sources(), Ok(Vec::new()));
    let first = desktop_picks(false).unwrap();
    assert!(matches!(first, SourceId::Portal { .. }));
    assert_ne!(Some(first), desktop_picks(false));

    // The user says no: no second question.
    let (_share, told) = share(true);
    let no = next(&told, "the no", |_| true);
    assert_eq!(no, Told::Ended(ScreenProblem::Declined));
    // A screen or a window, one, with the pointer, and nothing kept.
    assert_eq!(stub.lock().unwrap().asked, [(3, false, 2, 0)]);
    assert_eq!(stub.lock().unwrap().questions, 1);

    // The share is over before they answered: the question goes away.
    stub.lock().unwrap().user = User::Thinks;
    let closed = stub.lock().unwrap().closed;
    let (share_, told) = share(false);
    until("the question", || stub.lock().unwrap().questions == 2);
    drop(share_);
    until("its end", || stub.lock().unwrap().closed > closed);
    assert!(told.recv_timeout(PATIENCE).is_err(), "nothing went wrong");
    assert_eq!(stub.lock().unwrap().asked[1], (3, false, 1, 0));

    let screen = Screen::new();
    stub.lock().unwrap().user = User::Picks(Screen::node());
    let (running, told) = share(true);
    let picked = next(&told, "the answer", |_| true);
    assert_eq!(picked, Told::Picked(false));
    Screen::connect();
    let size = Size {
        width: 320,
        height: 200,
    };
    let first = next(&told, "the first picture", |_| true);
    assert_eq!(first, Told::Started("PipeWire".to_owned(), size));
    next(&told, "red", |e| *e == Told::Picture(0x00ff_0000));
    screen.show("blue");
    next(&told, "blue", |e| *e == Told::Picture(0x0000_00ff));
    assert_eq!(Screen::most(), "30/1");

    // It rests: the desktop hears that fewer pictures do, and does not ask
    // again what to share. Nor for the pointer, which stays as it is.
    running.set_cursor(false);
    running.set_shape(Shape { fps: 2, ..SHAPE });
    Screen::connect();
    assert_eq!(Screen::most(), "2/1");
    screen.show("green");
    next(&told, "green", |e| *e == Told::Picture(0x0000_ff00));
    assert_eq!(stub.lock().unwrap().questions, 3);
    screen.show("blue");

    // The desktop hears that a share is over.
    let closed = stub.lock().unwrap().closed;
    drop(running);
    until("the session's end", || stub.lock().unwrap().closed > closed);
    drop(told);

    let (_share, told) = share(true);
    Screen::connect();
    next(&told, "blue again", |e| *e == Told::Picture(0x0000_00ff));

    // The user presses the desktop's own stop button.
    let session = stub.lock().unwrap().session.clone().unwrap();
    rt.block_on(async {
        let emitter = SignalEmitter::new(&conn, session).unwrap();
        SessionStub::closed(&emitter, HashMap::new()).await.unwrap();
    });
    let end = next(&told, "the end", ended);
    assert_eq!(end, Told::Ended(ScreenProblem::Gone));
    assert_eq!(
        stub.lock().unwrap().questions,
        4,
        "asked once for each share"
    );
    minimised(&screen, &stub);
    let _ = std::fs::remove_dir_all(&place);
}

/// A window that is minimised gives no picture, and is waited for longer than
/// pictures need to begin.
fn minimised(screen: &Screen, stub: &Shared) {
    stub.lock().unwrap().user = User::PicksWindow(Screen::node());
    screen.minimise(true);
    let (_share, told) = share(true);
    let picked = next(&told, "the answer", |_| true);
    assert_eq!(picked, Told::Picked(true));
    Screen::connect();
    let nothing = told.recv_timeout(Duration::from_secs(7));
    assert!(nothing.is_err(), "{nothing:?}");
    screen.minimise(false);
    next(&told, "its picture", |e| *e == Told::Picture(0x0000_00ff));
}
