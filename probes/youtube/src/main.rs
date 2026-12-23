//! Shows the player in a GPUI window and walks through what the client does
//! with it: at rest, under a menu, scrolled half out, scrolled out, back, and
//! closed. A script outside the process takes a picture of each stage.

#[cfg(not(windows))]
fn main() {
    println!("the player is Windows only");
}

#[cfg(windows)]
fn main() {
    windows::run();
}

#[cfg(windows)]
mod windows {
    use std::time::Duration;

    use gpui::{
        App, AppContext as _, Bounds, Context, IntoElement, MouseMoveEvent, NativeView, Render,
        ScrollEvent, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, rgba, size,
    };
    use owncord_platform::{player, taskbar::NativeWindow};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    struct Probe {
        player: Option<(NativeView, player::Player)>,
        top: f32,
        menu: bool,
        moves: usize,
        clicks: usize,
        wheel: f32,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(rgb(0x2255aa))
                .text_color(rgb(0xffffff))
                .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| this.moves += 1))
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, _| {
                    this.wheel += f32::from(event.delta.pixel_delta(px(20.)).y);
                }))
                .child(
                    div()
                        .absolute()
                        .top(px(50.))
                        .left(px(50.))
                        .w(px(600.))
                        .h(px(400.))
                        .overflow_hidden()
                        .bg(rgb(0x113355))
                        .child(
                            div()
                                .absolute()
                                .top(px(self.top))
                                .left(px(40.))
                                .w(px(480.))
                                .h(px(270.))
                                .bg(rgb(0xaa2222))
                                .children(self.player.as_ref().map(|(view, _)| view.clone())),
                        ),
                )
                .when(self.menu, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(px(150.))
                            .left(px(300.))
                            .w(px(200.))
                            .h(px(90.))
                            .bg(rgb(0x118833))
                            .occlude()
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.clicks += 1),
                            )
                            .child("A menu over the video"),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(260.))
                            .left(px(300.))
                            .w(px(200.))
                            .h(px(60.))
                            .bg(rgba(0x11883380))
                            .child("Half see-through"),
                    )
                })
        }
    }

    pub fn run() {
        tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .init();
        gpui_platform::application().run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(700.), px(500.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            cx.spawn(async move |cx| {
                let window = cx
                    .update(|cx| {
                        cx.open_window(options, |_, cx| {
                            cx.new(|_| Probe {
                                player: None,
                                top: 60.,
                                menu: false,
                                moves: 0,
                                clicks: 0,
                                wheel: 0.,
                            })
                        })
                    })
                    .await
                    .expect("window");
                let timers = cx.background_executor().clone();
                let wait = |secs| timers.timer(Duration::from_secs(secs));
                let hwnd = window
                    .update(cx, |_, window, _| {
                        match HasWindowHandle::window_handle(window)
                            .expect("handle")
                            .as_raw()
                        {
                            RawWindowHandle::Win32(handle) => handle.hwnd.get(),
                            _ => unreachable!(),
                        }
                    })
                    .expect("window");
                say("open window");
                wait(4).await;
                let data = std::env::temp_dir().join("owncord-youtube-probe");
                let (player, mut events) =
                    player::open(NativeWindow::Win32(hwnd), &data, "aqz-KE-bpKQ")
                        .await
                        .expect("player");
                say("opened player");
                window
                    .update(cx, |probe, window, cx| {
                        let view = NativeView::from_web_view(&player.view(), window, cx)
                            .expect("native view");
                        probe.player = Some((view, player));
                        cx.notify();
                    })
                    .expect("window");
                let stages: [(&str, u64, fn(&mut Probe)); 9] = [
                    ("rest", 14, |_| {}),
                    ("menu", 5, |p| p.menu = true),
                    ("clipped", 5, |p| p.top = -90.),
                    ("out", 5, |p| {
                        p.top = -300.;
                        p.menu = false;
                    }),
                    ("back", 5, |p| p.top = 60.),
                    ("minimized", 4, |_| {}),
                    ("restored", 6, |_| {}),
                    ("closed", 8, |p| p.player = None),
                    ("end", 0, |_| {}),
                ];
                for (name, secs, change) in stages {
                    window
                        .update(cx, |probe, window, cx| {
                            if let Some((_, player)) = &probe.player {
                                say(&format!("visible={}", player.is_visible()));
                            }
                            change(probe);
                            match name {
                                "minimized" => window.minimize_window(),
                                "restored" => window.activate_window(),
                                _ => cx.notify(),
                            }
                            say(&format!(
                                "stage {name} moves={} clicks={} wheel={}",
                                probe.moves, probe.clicks, probe.wheel
                            ));
                        })
                        .expect("window");
                    wait(secs).await;
                    while let Ok(event) = events.try_recv() {
                        say(&format!("event {event:?}"));
                    }
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }

    fn say(text: &str) {
        use std::io::Write as _;
        println!("{text}");
        let _ = std::io::stdout().flush();
    }
}
