//! Pictures in messages (UI-18): a picture the server did not deliver stays
//! failed until a reconnect or Retry, and a session's end drops its loads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{App, Context, IntoElement, Render, TestAppContext, Window, div};
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::images::{
    BoxFuture, ExternalFailure, ImageFailure, ImageSource, ImageState, MediaFetch, MediaReply,
    TransportError,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_services::Pictures;
use owncord_viewmodel::fixtures;

/// A 1 x 1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

#[derive(Default)]
struct Server {
    down: AtomicBool,
    fetches: AtomicUsize,
    /// Fetches from other sites (through the broker).
    external: AtomicUsize,
    /// How often its files were to leave the memory.
    trims: AtomicUsize,
}

impl MediaFetch for Server {
    fn fetch(
        &self,
        session: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
        assert_eq!(session, self::session());
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let down = self.down.load(Ordering::SeqCst);
        Box::pin(async move {
            if down {
                return Err(TransportError::Closed);
            }
            Ok(MediaReply {
                bytes: PNG.to_vec(),
                content_type: None,
                animated: false,
            })
        })
    }

    fn external(
        &self,
        session: SessionId,
        _: Arc<str>,
    ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, ExternalFailure>> {
        assert_eq!(session, self::session());
        self.external.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Arc::new(PNG.to_vec())) })
    }

    fn trim_site_files(&self, max_bytes: usize) {
        assert_eq!(max_bytes, 0);
        self.trims.fetch_add(1, Ordering::SeqCst);
    }
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn start(cx: &mut TestAppContext) -> Arc<Server> {
    let server = Arc::new(Server::default());
    let fetch = Arc::clone(&server) as Arc<dyn MediaFetch>;
    // The store wakes the redraw tick from the runtime's threads.
    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_pictures(fetch, cx);
    });
    server
}

fn get(cx: &mut TestAppContext) -> ImageState<Arc<gpui::RenderImage>> {
    cx.update(|cx: &mut App| {
        Pictures::get(session(), ImageSource::attachment("a1", false), (8, 8), cx)
    })
}

/// Waits (in real time: the store runs on tokio) until the picture leaves
/// Loading.
#[expect(
    clippy::disallowed_methods,
    reason = "the store's loads run on real runtime threads, outside the test clock"
)]
fn settled(cx: &mut TestAppContext) -> ImageState<Arc<gpui::RenderImage>> {
    for _ in 0..500 {
        cx.run_until_parked();
        match get(cx) {
            ImageState::Loading => std::thread::sleep(Duration::from_millis(10)),
            done => return done,
        }
    }
    panic!("the picture never finished loading");
}

/// Waits, in real time as [`settled`] does, for `done`.
#[expect(
    clippy::disallowed_methods,
    reason = "the store's loads run on real runtime threads, outside the test clock"
)]
fn soon(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) -> bool {
    for _ in 0..500 {
        cx.run_until_parked();
        if done(cx) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Edge case: the network drops while a picture loads. It shows as failed
/// and is not fetched again on every redraw, but the session's reconnect
/// fetches it again.
#[gpui::test]
fn a_reconnect_fetches_a_picture_that_did_not_arrive(cx: &mut TestAppContext) {
    let server = start(cx);
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        owncord_services::follow_reconnects(&m, cx);
        m
    });
    server.down.store(true, Ordering::SeqCst);
    assert!(matches!(
        settled(cx),
        ImageState::Failed(ImageFailure::Unavailable)
    ));
    server.down.store(false, Ordering::SeqCst);
    assert!(matches!(get(cx), ImageState::Failed(_)), "no refetch loop");
    assert_eq!(server.fetches.load(Ordering::SeqCst), 1);

    cx.update(|cx| fixtures::load(&models, session(), 3, cx));
    cx.run_until_parked();
    assert!(matches!(settled(cx), ImageState::Ready(_)));
    assert_eq!(server.fetches.load(Ordering::SeqCst), 2);
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// Draws one attachment, as a message that is on screen does.
struct Shows(&'static str);

impl Render for Shows {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = Pictures::get(
            session(),
            ImageSource::attachment(self.0, false),
            (8, 8),
            cx,
        );
        div()
    }
}

/// Some seconds after the user left a channel its pictures leave the
/// memory. Edge cases: a picture that a window still shows stays, also when
/// nothing redrew that window since, and going back in time keeps them all.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the store's loads run on real runtime threads, outside the test clock"
)]
fn a_channel_the_user_left_takes_its_pictures_along(cx: &mut TestAppContext) {
    start(cx);
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        owncord_services::forget_left_pictures(&m, cx);
        m
    });
    let open = |channel: i64, cx: &mut TestAppContext| {
        let navigator = models.read_with(cx, |m, _| m.navigator.clone());
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ChannelId::new(channel).unwrap());
            cx.notify();
        });
        cx.run_until_parked();
    };
    let kept = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let source = ImageSource::attachment(id, false);
            Pictures::cached(session(), source, (8, 8), cx).is_some()
        })
    };
    let pass = |secs: u64, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
    };
    open(1, cx);
    let other_window = cx.add_window(|_, _| Shows("shown"));
    assert!(matches!(settled(cx), ImageState::Ready(_)));
    for _ in 0..500 {
        if kept("shown", cx) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    open(2, cx);
    pass(10, cx);
    open(1, cx);
    pass(10, cx);
    assert!(kept("a1", cx), "back before the time was over");
    // Asked for just now by `kept`, but by no window.
    open(2, cx);
    pass(15, cx);
    pass(1, cx);
    assert!(!kept("a1", cx));
    assert!(kept("shown", cx));
    let _ = other_window;
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// In the tray for half a minute the pictures leave the memory, except those
/// that another window shows. Edge case: the main window is back before.
#[gpui::test]
fn pictures_leave_the_memory_while_the_app_has_no_main_window(cx: &mut TestAppContext) {
    let server = start(cx);
    let kept = |id: &str, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let source = ImageSource::attachment(id, false);
            Pictures::cached(session(), source, (8, 8), cx).is_some()
        })
    };
    let pass = |secs: u64, cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_secs(secs));
        cx.run_until_parked();
    };
    cx.add_window(|_, _| Shows("a1"));
    assert!(matches!(settled(cx), ImageState::Ready(_)));
    let load = |cx: &mut TestAppContext| {
        cx.update(|cx| Pictures::get(session(), ImageSource::attachment("b1", false), (8, 8), cx))
    };
    assert!(soon(cx, |cx| matches!(load(cx), ImageState::Ready(_))));

    cx.update(owncord_services::main_window_gone);
    pass(20, cx);
    cx.update(|cx| owncord_services::set_pictures_in_view(true, cx));
    pass(20, cx);
    assert!(kept("b1", cx), "the window came back in time");

    cx.update(owncord_services::main_window_gone);
    pass(30, cx);
    pass(1, cx);
    assert!(!kept("b1", cx));
    assert!(kept("a1", cx), "the other window shows it");
    assert_eq!(server.trims.load(Ordering::SeqCst), 1);
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// Retry image after a failure loads the picture; once its session ended
/// the picture is dropped and nothing more is fetched for it.
#[gpui::test]
fn retry_loads_again_and_an_ended_session_keeps_nothing(cx: &mut TestAppContext) {
    let server = start(cx);
    server.down.store(true, Ordering::SeqCst);
    assert!(matches!(settled(cx), ImageState::Failed(_)));
    server.down.store(false, Ordering::SeqCst);
    cx.update(|cx| Pictures::retry(session(), ImageSource::attachment("a1", false), (8, 8), cx));
    assert!(matches!(settled(cx), ImageState::Ready(_)));

    let end = cx.update(|cx| Pictures::session_ender(cx));
    end(session());
    assert!(matches!(
        get(cx),
        ImageState::Failed(ImageFailure::Unavailable)
    ));
    assert_eq!(server.fetches.load(Ordering::SeqCst), 2);
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// An image from another site loads through the broker seam, never through
/// the server's media fetch, and is dropped when its session ends.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the store's loads run on real runtime threads, outside the test clock"
)]
fn an_image_from_another_site_loads_and_ends_with_its_session(cx: &mut TestAppContext) {
    let server = start(cx);
    let url = "https://i.example.net/cat.png";
    let get = |cx: &mut TestAppContext| {
        cx.update(|cx: &mut App| {
            Pictures::get(session(), ImageSource::external(url), (840, 640), cx)
        })
    };
    let mut state = get(cx);
    for _ in 0..500 {
        if !matches!(state, ImageState::Loading) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
        state = get(cx);
    }
    let ImageState::Ready(image) = state else {
        panic!("not loaded: {state:?}");
    };
    assert_eq!(image.size(0).width.0, 1, "decoded at its own size");
    assert_eq!(server.external.load(Ordering::SeqCst), 1);
    assert_eq!(server.fetches.load(Ordering::SeqCst), 0);

    let end = cx.update(|cx| Pictures::session_ender(cx));
    end(session());
    assert!(matches!(
        get(cx),
        ImageState::Failed(ImageFailure::Unavailable)
    ));
    assert_eq!(server.external.load(Ordering::SeqCst), 1);
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}
