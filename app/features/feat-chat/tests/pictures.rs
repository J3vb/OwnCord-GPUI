//! Pictures in messages (UI-18): a picture the server did not deliver stays
//! failed until a reconnect or Retry, and a session's end drops its loads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use feat_chat::Pictures;
use gpui::{App, AppContext as _, TestAppContext};
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::images::{
    BoxFuture, ImageFailure, ImageState, MediaFetch, MediaReply, TransportError,
};
use owncord_client::types::SessionId;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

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
}

impl MediaFetch for Server {
    fn fetch(
        &self,
        _: SessionId,
        _: String,
        _: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let down = self.down.load(Ordering::SeqCst);
        Box::pin(async move {
            if down {
                return Err(TransportError::Closed);
            }
            Ok(MediaReply {
                bytes: PNG.to_vec(),
                content_type: None,
            })
        })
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
        feat_chat::init_pictures(fetch, cx);
    });
    server
}

fn get(cx: &mut TestAppContext) -> ImageState<Arc<gpui::RenderImage>> {
    cx.update(|cx: &mut App| Pictures::attachment(session(), "a1", 8, 8, cx))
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

/// Edge case: the network drops while a picture loads. It shows as failed
/// and is not fetched again on every redraw, but the session's reconnect
/// fetches it again.
#[gpui::test]
fn a_reconnect_fetches_a_picture_that_did_not_arrive(cx: &mut TestAppContext) {
    let server = start(cx);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        feat_chat::follow_reconnects(&m, cx);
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

/// Retry image after a failure loads the picture; once its session ended
/// the picture is dropped and nothing more is fetched for it.
#[gpui::test]
fn retry_loads_again_and_an_ended_session_keeps_nothing(cx: &mut TestAppContext) {
    let server = start(cx);
    server.down.store(true, Ordering::SeqCst);
    assert!(matches!(settled(cx), ImageState::Failed(_)));
    server.down.store(false, Ordering::SeqCst);
    cx.update(|cx| Pictures::retry(session(), "a1", 8, 8, cx));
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
