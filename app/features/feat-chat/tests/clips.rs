//! Audio clips on file cards (UI-19, D-156): one clip at a time, a late
//! load of a clip the user moved on from is dropped, and a device or file
//! that fails shows as failed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use feat_chat::Clips;
use feat_chat::clips::ClipView;
use gpui::TestAppContext;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::clips::{AudioOut, AudioStream, ClipFetch, Fill};
use owncord_client::images::{BoxFuture, MediaReply, TransportError};
use owncord_client::types::{Attachment, SessionId};

/// A WAV of `frames` silent 8 kHz mono frames.
fn wav(frames: u32) -> Vec<u8> {
    let data = frames * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    for v in [1u16, 1] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [8_000u32, 16_000] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [2u16, 16] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    b.resize(b.len() + data as usize, 0);
    b
}

/// Serves a one-second WAV per id; ids in `held` wait until released, ids
/// in `broken` fail.
#[derive(Default)]
struct Files {
    held: Mutex<HashSet<String>>,
    broken: Mutex<HashSet<String>>,
    waiting: Mutex<Vec<Waker>>,
}

impl Files {
    fn release(&self, id: &str) {
        self.held.lock().unwrap().remove(id);
        for w in self.waiting.lock().unwrap().drain(..) {
            w.wake();
        }
    }
}

struct Fetch(Arc<Files>);

impl ClipFetch for Fetch {
    fn fetch_clip(
        &self,
        _: SessionId,
        id: String,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>> {
        let files = Arc::clone(&self.0);
        Box::pin(std::future::poll_fn(move |cx| {
            if files.held.lock().unwrap().contains(&id) {
                files.waiting.lock().unwrap().push(cx.waker().clone());
                return Poll::Pending;
            }
            if files.broken.lock().unwrap().contains(&id) {
                return Poll::Ready(Err(TransportError::Closed));
            }
            Poll::Ready(Ok(MediaReply {
                bytes: wav(8_000),
                content_type: Some("audio/wav".into()),
            }))
        }))
    }
}

/// An output that records starts; its streams fail when told to.
#[derive(Default)]
struct Out {
    starts: AtomicUsize,
    fail: Arc<AtomicBool>,
}

struct Stream(Arc<AtomicBool>);

impl AudioStream for Stream {
    fn failed(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

struct SharedOut(Arc<Out>);

impl AudioOut for SharedOut {
    fn start(&self, _: Fill) -> Box<dyn AudioStream> {
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        Box::new(Stream(Arc::clone(&self.0.fail)))
    }
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn clip(id: &str) -> Attachment {
    Attachment {
        id: id.into(),
        filename: format!("{id}.wav"),
        size: 16_044,
        mime_type: Some("audio/wav".into()),
        url: None,
        width: None,
        height: None,
    }
}

fn start(cx: &mut TestAppContext) -> (Arc<Files>, Arc<Out>) {
    let files = Arc::new(Files::default());
    let out = Arc::new(Out::default());
    // The load ends on the runtime's threads.
    cx.executor().allow_parking();
    let (fetch, sink) = (
        Arc::new(Fetch(Arc::clone(&files))),
        Arc::new(SharedOut(Arc::clone(&out))),
    );
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        feat_chat::init_clips(fetch, sink, cx);
    });
    (files, out)
}

fn state(cx: &mut TestAppContext, id: &str) -> ClipView {
    cx.update(|cx| Clips::state(session(), id, cx))
}

fn toggle(cx: &mut TestAppContext, id: &str) {
    cx.update(|cx| Clips::toggle(session(), &clip(id), cx));
}

/// Waits (in real time: the load ends on tokio) until `id` stops loading.
#[expect(
    clippy::disallowed_methods,
    reason = "the load ends on real runtime threads, outside the test clock"
)]
fn settled(cx: &mut TestAppContext, id: &str) -> ClipView {
    for _ in 0..500 {
        cx.run_until_parked();
        match state(cx, id) {
            ClipView::Loading => std::thread::sleep(Duration::from_millis(10)),
            done => return done,
        }
    }
    panic!("the clip never loaded");
}

/// Waits in real time for work on the runtime that changes nothing the test
/// can see.
#[expect(
    clippy::disallowed_methods,
    reason = "the dropped load ends on real runtime threads"
)]
fn let_tokio_run(cx: &mut TestAppContext) {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn stop(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// Edge case: the user clicks play on a second clip while the first still
/// loads. The second plays; the first's late load is dropped and starts
/// no sound.
#[gpui::test]
fn a_late_load_of_a_clip_left_behind_is_dropped(cx: &mut TestAppContext) {
    let (files, out) = start(cx);
    files.held.lock().unwrap().insert("a".into());
    toggle(cx, "a");
    assert!(matches!(state(cx, "a"), ClipView::Loading));
    toggle(cx, "b");
    assert!(matches!(state(cx, "a"), ClipView::Idle), "a was let go");
    let ClipView::Active { head, length } = settled(cx, "b") else {
        panic!("b plays");
    };
    assert!(head.is_playing());
    assert_eq!(length, Duration::from_secs(1));

    files.release("a");
    let_tokio_run(cx);
    assert!(matches!(state(cx, "a"), ClipView::Idle));
    assert!(matches!(state(cx, "b"), ClipView::Active { .. }));
    assert_eq!(out.starts.load(Ordering::SeqCst), 1, "only b made a sound");

    toggle(cx, "b");
    assert!(!head.is_playing(), "a second click pauses");
    stop(cx);
}

/// Edge case: the output device fails while the clip plays, or the file
/// does not load: the card says so, and a click tries again.
#[gpui::test]
fn a_failed_device_or_file_shows_and_can_be_tried_again(cx: &mut TestAppContext) {
    let (files, out) = start(cx);
    toggle(cx, "a");
    assert!(matches!(settled(cx, "a"), ClipView::Active { .. }));
    out.fail.store(true, Ordering::SeqCst);
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert!(matches!(state(cx, "a"), ClipView::Failed));

    out.fail.store(false, Ordering::SeqCst);
    toggle(cx, "a");
    assert!(matches!(settled(cx, "a"), ClipView::Active { .. }));
    assert_eq!(out.starts.load(Ordering::SeqCst), 2);

    files.broken.lock().unwrap().insert("c".into());
    toggle(cx, "c");
    assert!(matches!(settled(cx, "c"), ClipView::Failed));
    assert!(
        matches!(state(cx, "a"), ClipView::Idle),
        "starting c stopped a"
    );
    stop(cx);
}
