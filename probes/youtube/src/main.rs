//! Opens a plain window with YouTube's player in a web view, swaps it for a
//! looping 720p test clip after 20 s (YouTube refuses playback on build
//! machines), removes the web view after 45 s and stays open for another 15 s,
//! so a sampler outside the process can read the memory of each stage.

use std::time::{Duration, Instant};

use tao::{
    dpi::LogicalSize,
    event::Event,
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Window, WindowBuilder},
};
use wry::{NewWindowResponse, WebView, WebViewBuilder};

const PAGE: &str = include_str!("player.html");
const CLIP: &[u8] = include_bytes!("clip.webm");
const SWAP: Duration = Duration::from_secs(20);
const CLOSE: Duration = Duration::from_secs(45);
const END: Duration = Duration::from_secs(60);

fn main() {
    let start = Instant::now();
    let events = EventLoopBuilder::<()>::with_user_event().build();
    let wake = events.create_proxy();
    std::thread::spawn(move || {
        while wake.send_event(()).is_ok() {
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    let window = WindowBuilder::new()
        .with_title("youtube probe")
        .with_inner_size(LogicalSize::new(640.0, 360.0))
        .with_always_on_top(true)
        .build(&events)
        .expect("window");
    say(start, "window");
    // Before the event loop: on Windows, creating it inside an event handler
    // never returns.
    let mut view = Some(open(&window, start));
    say(start, "web view opened");
    let mut swapped = false;
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if !matches!(event, Event::UserEvent(())) {
            return;
        }
        let now = start.elapsed();
        if now >= END {
            say(start, "end");
            *flow = ControlFlow::Exit;
        } else if now >= CLOSE {
            if view.take().is_some() {
                say(start, "web view closed");
            }
        } else if now >= SWAP && !swapped {
            swapped = true;
            if let Some(view) = &view {
                view.evaluate_script("playClip()").expect("script");
            }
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

fn answer(path: &str) -> (&'static str, &'static [u8]) {
    match path {
        "/clip.webm" => ("video/webm", CLIP),
        _ => ("text/html", PAGE.as_bytes()),
    }
}

/// The page needs an http origin: YouTube refuses a player without a referrer.
#[cfg(windows)]
fn build(builder: WebViewBuilder<'_>, window: &Window) -> WebView {
    use wry::http::Response;
    builder
        .with_custom_protocol("player".into(), |_, request| {
            let (kind, body) = answer(request.uri().path());
            Response::builder()
                .header("Content-Type", kind)
                .body(body.into())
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
            let mut head = [0; 4096];
            let read = stream.read(&mut head).unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..read]);
            let (kind, body) = answer(head.split(' ').nth(1).unwrap_or("/"));
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(body);
        }
    });
    builder
        .with_url(format!("http://127.0.0.1:{port}/"))
        .build_gtk(window.default_vbox().expect("box"))
        .expect("web view")
}
