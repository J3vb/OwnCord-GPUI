//! Opens a plain window, adds the web view with the player after 5 s,
//! removes it 40 s later and stays open for another 15 s, so a sampler
//! outside the process can read the memory of each stage.

use std::time::{Duration, Instant};

use tao::{
    dpi::LogicalSize,
    event::{Event, StartCause},
    event_loop::{ControlFlow, EventLoop},
    window::{Window, WindowBuilder},
};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const PAGE: &str = include_str!("player.html");
const OPEN: Duration = Duration::from_secs(5);
const CLOSE: Duration = Duration::from_secs(45);
const END: Duration = Duration::from_secs(60);

fn main() {
    let start = Instant::now();
    let events = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("youtube probe")
        .with_inner_size(LogicalSize::new(640.0, 360.0))
        .with_always_on_top(true)
        .build(&events)
        .expect("window");
    say(start, "window");
    let mut view: Option<WebView> = None;
    let mut closed = false;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(200));
        if !matches!(
            event,
            Event::NewEvents(StartCause::ResumeTimeReached { .. } | StartCause::Init)
        ) {
            return;
        }
        let now = start.elapsed();
        if now >= END {
            say(start, "end");
            *flow = ControlFlow::Exit;
        } else if now >= CLOSE && !closed {
            view = None;
            closed = true;
            say(start, "web view closed");
        } else if now >= OPEN && !closed && view.is_none() {
            view = Some(open(&window, start));
            say(start, "web view opened");
        }
    });
}

fn say(start: Instant, text: &str) {
    println!("[{:>5.1}s] {text}", start.elapsed().as_secs_f32());
}

/// Only the wrapper page and YouTube's player may load, a new window never
/// opens, and nothing is kept on disk.
fn open(window: &Window, start: Instant) -> WebView {
    let builder = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_autoplay(true)
        .with_navigation_handler(|url| {
            println!("navigation {url}");
            true
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| say(start, &format!("page: {}", request.body())));
    build(builder, window)
}

/// The page needs an http origin: YouTube refuses a player without a referrer.
#[cfg(windows)]
fn build(builder: WebViewBuilder<'_>, window: &Window) -> WebView {
    use wry::http::Response;
    builder
        .with_custom_protocol("player".into(), |_, _| {
            Response::builder()
                .header("Content-Type", "text/html")
                .body(PAGE.as_bytes().into())
                .expect("response")
        })
        .with_url("player://localhost/")
        .build(window)
        .expect("web view")
}

#[cfg(target_os = "linux")]
fn build(builder: WebViewBuilder<'_>, window: &Window) -> WebView {
    use std::io::{Read, Write};
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("stream");
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                PAGE.len()
            );
        }
    });
    builder
        .with_url(format!("http://127.0.0.1:{port}/"))
        .build_gtk(window.default_vbox().expect("box"))
        .expect("web view")
}
