//! The server's screen behind the settings window (D-566): the settings draw
//! without it, its own changes show, and closing the settings leaves it where
//! the user left it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use feat_chat::ServerShell;
use gpui::{
    AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    Pixels, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use owncord_app::process::metrics;
use owncord_app::voice::notices::show;
use owncord_app::window::main::opened;
use owncord_app::window::shell::AppShell;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::types::{CallStatus, ChannelId, Resumes, SessionId, VoiceNotice};
use owncord_ui::{DestinationRegistry, Key, Text, Toast, ToastKind};
use owncord_viewmodel::{Navigator, RouteKind, ViewModels, fixtures};

const GENERAL: i64 = fixtures::GENERAL;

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
            let m = fixtures::models(cx);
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

    fn navigate(&mut self, change: fn(&mut Navigator) -> bool) {
        self.models(|m, cx| {
            let navigator = m.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                assert!(change(n));
                cx.notify();
            });
        });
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
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

#[gpui::test]
fn the_settings_draw_without_the_screen_behind(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx);
    let end = s.at("message-row-38").unwrap();
    s.vcx.simulate_event(ScrollEvent {
        position: end.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(30.))),
        ..Default::default()
    });
    s.models(|m, cx| fixtures::set_typing(m, session(), GENERAL, &[2], cx));
    s.vcx.update(|_, cx| cx.set_reduce_motion(true));
    assert!(s.at("typing-dots").is_some());
    let place = s.at("message-row-38").unwrap();
    assert!(place.top() > end.top(), "scrolled up");

    s.navigate(Navigator::reopen_settings);
    let page = s.page.clone();
    s.vcx
        .update(|window, cx| window.focus(&page.read(cx).0.clone(), cx));
    let failed = Toast::new(ToastKind::Error, Text::new(Key::DmCreateFailed));
    s.vcx.update(|_, cx| failed.show(cx));
    let (frames, parts) = s.draws(|s| s.vcx.update(|_, cx| page.update(cx, |_, cx| cx.notify())));
    assert!(frames > 0);
    assert_eq!(parts, [0; 3], "a step in the settings");
    let (toast, bar) = (s.at("toast").unwrap(), s.at("user-bar").unwrap());
    assert!(toast.bottom() < bar.top(), "a toast stays above the bar");

    s.models(|m, cx| fixtures::set_typing(m, session(), GENERAL, &[], cx));
    assert!(s.at("typing-dots").is_none(), "a change of its own");
    s.navigate(Navigator::close_settings);
    assert_eq!(s.at("message-row-38"), Some(place));
}

/// The picker of a lost share would open under the settings: they close
/// first. While the call is lost once more the notice stays.
#[gpui::test]
fn share_again_waits_for_the_settings_and_for_the_call(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx);
    let asked = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&asked);
    s.vcx.update(|w, cx| {
        opened(Some(w.window_handle()), cx);
        cx.on_action(move |_: &feat_voice_ui::ShareAgain, _| count.set(count.get() + 1));
    });
    s.models(|m, cx| {
        fixtures::call(m, session(), Duration::ZERO, cx);
        show(&VoiceNotice::ScreenShareLost, m, cx);
    });
    let press = |s: &mut Screen| {
        let at = s.at("toast-action").unwrap().center();
        s.vcx.simulate_click(at, gpui::Modifiers::none());
        s.vcx.run_until_parked();
    };
    s.navigate(|n| n.open_settings(owncord_viewmodel::SettingsTab::Account));
    press(&mut s);
    assert_eq!(asked.get(), 0, "the settings are still there");
    s.navigate(Navigator::close_settings);
    assert_eq!(asked.get(), 1);

    s.models(|m, cx| {
        show(&VoiceNotice::ScreenShareLost, m, cx);
        let status = CallStatus::Joining {
            session: session(),
            channel: ChannelId::new(fixtures::LOUNGE).unwrap(),
            moved: false,
            resumes: Resumes::default(),
        };
        m.update(cx, |m, cx| m.set_call_status(status, Instant::now(), cx));
    });
    press(&mut s);
    assert_eq!(asked.get(), 1);
    let said = s.vcx.update(|_, cx| owncord_ui::toast::shown(cx).len());
    assert_eq!(said, 1, "for when the call is back");
}
