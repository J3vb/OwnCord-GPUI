//! The server's screen behind the settings window (D-566): what moves there
//! all the time draws nothing, a change that lasts shows after a moment, and
//! closing the settings shows it as it is, where the user left it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use feat_chat::ServerShell;
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    Pixels, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use owncord_app::metrics;
use owncord_app::shell::AppShell;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::images::{BoxFuture, MediaFetch, MediaReply, TransportError};
use owncord_client::types::{
    CallStatus, ChannelId, DeltaGroup, DeltaKind, EmojiRow, Reaction, Rev, SessionId, UserId,
    WindowKey,
};
use owncord_ui::{DestinationRegistry, Key, Text, Toast, ToastKind};
use owncord_viewmodel::{Navigator, RouteKind, TimeZone, ViewModels, fixtures};

const GENERAL: i64 = fixtures::GENERAL;

/// Serves every picture as a 1 x 1 GIF of two frames that show for a tenth
/// of a second each.
struct Gifs;

impl MediaFetch for Gifs {
    fn fetch(
        &self,
        _: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend([1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for code in [0x44, 0x4c] {
            bytes.extend([0x21, 0xf9, 4, 0, 10, 0, 0, 0]);
            bytes.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0]);
        }
        bytes.push(0x3b);
        Box::pin(async move {
            Ok(MediaReply {
                bytes,
                content_type: None,
                animated: false,
            })
        })
    }
}

/// Stands in for the settings window, which has the focus.
struct Page(FocusHandle);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.0)
    }
}

struct Screen {
    shell: Entity<ServerShell>,
    page: Entity<Page>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

impl Screen {
    /// General with 40 messages, in the window of the app.
    fn open(cx: &mut TestAppContext) -> Self {
        owncord_ui::testing::init(cx);
        cx.executor().allow_parking();
        let models = cx.update(|cx| {
            Tokio::init(cx, RuntimeSlot::build().unwrap());
            owncord_services::init_pictures(Arc::new(Gifs), cx);
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, session(), 40, cx);
            m
        });
        let page = cx.update(|cx| cx.new(|cx| Page(cx.focus_handle())));
        let built = Rc::new(RefCell::new(None));
        let mut registry = DestinationRegistry::new();
        let (m, out) = (models.clone(), Rc::clone(&built));
        registry.register(RouteKind::Server, move |window, cx| {
            let chat = Rc::new(common::Chat::default());
            let shell = cx.new(|cx| ServerShell::new(m.clone(), chat, window, cx));
            *out.borrow_mut() = Some(shell.clone());
            shell.into()
        });
        let settings = page.clone();
        registry.register(RouteKind::Settings, move |_, _| settings.clone().into());
        let (m, registry) = (models.clone(), Rc::new(registry));
        let (_, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
                cx.new(|cx| AppShell::new(m, registry, w, cx))
            });
        vcx.run_until_parked();
        let shell = built.borrow().clone().unwrap();
        Self {
            shell,
            page,
            models,
            vcx,
        }
    }

    fn models(&mut self, change: impl FnOnce(&Entity<ViewModels>, &mut gpui::App)) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| change(&models, cx));
        self.vcx.run_until_parked();
    }

    fn apply(&mut self, kinds: Vec<DeltaKind>) {
        self.models(|m, cx| {
            m.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(90), kinds), cx);
            });
        });
    }

    fn navigate(&mut self, change: fn(&mut Navigator) -> bool) {
        self.models(|m, cx| {
            let navigator = m.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                assert!(change(n));
                cx.notify();
            });
        });
    }

    /// Lets `time` pass on the app's clock, and a little for the threads that
    /// decode pictures.
    #[expect(
        clippy::disallowed_methods,
        reason = "pictures are decoded on real threads, outside the test clock"
    )]
    fn wait(&mut self, time: Duration) {
        const STEP: Duration = Duration::from_millis(50);
        let mut left = time;
        while !left.is_zero() {
            std::thread::sleep(Duration::from_millis(2));
            self.vcx.executor().advance_clock(STEP);
            self.vcx.run_until_parked();
            left = left.saturating_sub(STEP);
        }
    }

    /// The frames of the window, and the draws of the sidebar, the member
    /// list and the messages, while `act` runs.
    fn draws(&mut self, act: impl FnOnce(&mut Self)) -> (u64, [u64; 3]) {
        let count = |s: &Self| {
            let parts = s.vcx.read(|cx| s.shell.read(cx).draws(cx));
            (metrics::frames(), parts)
        };
        let before = count(self);
        act(self);
        self.vcx.run_until_parked();
        let now = count(self);
        let parts = std::array::from_fn(|i| now.1[i] - before.1[i]);
        (now.0 - before.0, parts)
    }

    fn at(&mut self, name: &'static str) -> Option<Bounds<Pixels>> {
        self.vcx.debug_bounds(name)
    }

    /// Whether the emoji in the messages moves within a few seconds.
    fn emoji_moves(&mut self) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.wait(Duration::from_millis(100));
            if self.at("emoji-moving").is_some() {
                return true;
            }
        }
        false
    }
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

/// Messages with the last three of `count`, the first of those with a
/// reaction of a moving emoji.
fn said(count: usize) -> Vec<DeltaKind> {
    let mut rows = fixtures::messages(GENERAL, count)[count - 3..].to_vec();
    Arc::make_mut(&mut rows[0]).reactions = Arc::from([Reaction {
        emoji: Arc::from(":wave:"),
        count: 2,
        me: false,
    }]);
    let emoji = Arc::from([Arc::new(EmojiRow {
        id: 3,
        shortcode: Arc::from("wave"),
        url: Arc::from(""),
    })]);
    vec![
        DeltaKind::MessagesAppended {
            window: WindowKey(ChannelId::new(GENERAL).unwrap()),
            rows,
        },
        DeltaKind::EmojiChanged { emoji },
    ]
}

fn speak(models: &Entity<ViewModels>, users: &[i64], cx: &mut gpui::App) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        panic!("no call");
    };
    media.speaking = (users.iter()).filter_map(|u| UserId::new(*u)).collect();
    models.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
}

#[gpui::test]
fn the_screen_behind_the_settings_stands_still(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx);
    s.models(|m, cx| fixtures::call(m, session(), Duration::ZERO, cx));
    s.apply(said(43));
    let end = s.at("message-row-41").unwrap();
    s.vcx.simulate_event(ScrollEvent {
        position: end.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(30.))),
        ..Default::default()
    });
    s.models(|m, cx| fixtures::set_typing(m, session(), GENERAL, &[2], cx));
    s.vcx.update(|window, _| window.activate_window());
    assert!(s.emoji_moves());
    assert!(s.at("typing-dots").is_some());
    let place = s.at("message-row-41").unwrap();
    assert!(place.top() > end.top(), "scrolled up");
    let (_, parts) = s.draws(|s| s.wait(Duration::from_secs(1)));
    assert!(parts[2] > 0, "the emoji moves");

    s.navigate(Navigator::reopen_settings);
    let page = s.page.clone();
    s.vcx
        .update(|window, cx| window.focus(&page.read(cx).0.clone(), cx));
    // The screen has a second to settle, and the first steps after it find
    // that nobody looks.
    s.wait(Duration::from_secs(2));
    let still = s.draws(|s| s.wait(Duration::from_secs(5)));
    assert_eq!(still, (0, [0; 3]), "the dots and the emoji");
    let spoke = s.draws(|s| s.models(|m, cx| speak(m, &[2, 3], cx)));
    assert_eq!(spoke, (0, [0; 3]), "somebody speaks");

    // The settings draw alone, and a toast over them stays above the bar.
    s.vcx.update(|_, cx| cx.set_reduce_motion(true));
    let failed = Toast::new(ToastKind::Error, Text::new(Key::DmCreateFailed));
    s.vcx.update(|_, cx| failed.show(cx));
    let (frames, parts) = s.draws(|s| s.vcx.update(|_, cx| page.update(cx, |_, cx| cx.notify())));
    assert!(frames > 0);
    assert_eq!(parts, [0; 3], "a step in the settings");
    let (toast, bar) = (s.at("toast").unwrap(), s.at("user-bar").unwrap());
    assert!(toast.bottom() < bar.top());
    s.vcx.update(|_, cx| cx.set_reduce_motion(false));

    let (_, parts) = s.draws(|s| {
        s.models(|m, cx| fixtures::set_unread(m, session(), 2, 3, 1, cx));
        s.models(|m, cx| fixtures::set_unread(m, session(), 2, 4, 1, cx));
        s.wait(Duration::from_secs(1));
    });
    assert_eq!(parts, [1; 3], "unread messages show after a moment");

    s.models(|m, cx| fixtures::set_typing(m, session(), GENERAL, &[], cx));
    assert!(s.at("typing-dots").is_some(), "as it was");
    s.navigate(Navigator::close_settings);
    assert!(s.at("typing-dots").is_none(), "as it is");
    assert_eq!(s.at("message-row-41"), Some(place));
    assert!(s.emoji_moves());
    let (_, parts) = s.draws(|s| s.wait(Duration::from_secs(1)));
    assert!(parts[2] > 0, "the emoji moves again");
    s.vcx
        .update(|_, cx| Tokio::shutdown(cx, Duration::from_secs(1)));
}
