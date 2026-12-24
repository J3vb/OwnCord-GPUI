//! YouTube's player in the system's web view (D-455), shown in its card
//! beneath what GPUI draws over it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement as _, NativeView, Task, Window};
use owncord_client::platform::player::{self, Player, PlayerEvent};
use owncord_services::YouTube;
use owncord_services::youtube::{OpenPlayer, PlayerHost};

/// Lets videos play in the app when the system has a web view. `data` is
/// the directory for the web view's own files.
pub(crate) fn start(data: PathBuf, cx: &mut App) {
    if player::available() {
        owncord_services::init_youtube(Rc::new(WebView { data }), cx);
    } else {
        tracing::info!("no WebView2 runtime: YouTube videos open the browser");
    }
}

struct WebView {
    data: PathBuf,
}

struct Open {
    // Before the player: the window lets go of the view first.
    view: NativeView,
    player: Player,
    _events: Task<()>,
}

impl OpenPlayer for Open {
    fn element(&self) -> AnyElement {
        self.view.clone().into_any_element()
    }

    fn on_screen(&self) -> bool {
        self.player.is_visible()
    }

    fn leave_full_screen(&self) {
        self.player.leave_full_screen();
    }
}

impl PlayerHost for WebView {
    fn open(
        &self,
        video: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Option<Box<dyn OpenPlayer>>> {
        let (data, video) = (self.data.clone(), video.to_owned());
        let native = crate::window::main::native(window);
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let opened = player::open(native?, &data, &video).await;
            let (player, mut events) = opened
                .inspect_err(|e| tracing::warn!(error = %e, "no YouTube player"))
                .ok()?;
            let view = handle
                .update(cx, |_, window, cx| {
                    NativeView::from_web_view(&player.view(), window, cx)
                })
                .and_then(|view| view)
                .inspect_err(|e| tracing::warn!(error = %e, "the player did not attach"))
                .ok()?;
            let events = cx.spawn(async move |cx| {
                while let Some(event) = events.recv().await {
                    // Of a full screen that went on and off again before we
                    // looked, only the last counts: the window follows late.
                    let mut full = None;
                    let mut next = Some(event);
                    while let Some(event) = next {
                        match event {
                            PlayerEvent::Link(link) => cx.update(|cx| cx.open_url(&link)),
                            PlayerEvent::FullScreen(on) => full = Some(on),
                            PlayerEvent::Gone => cx.update(YouTube::close),
                        }
                        next = events.try_recv().ok();
                    }
                    if let Some(on) = full {
                        cx.update(|cx| YouTube::set_full_screen(on, cx));
                    }
                }
            });
            let open = Open {
                view,
                player,
                _events: events,
            };
            Some(Box::new(open) as Box<dyn OpenPlayer>)
        })
    }
}
