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

use gpui::TestAppContext;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::clips::{AudioOut, AudioStream, ClipFetch, Fill, Speed};
use owncord_client::images::{BoxFuture, MediaReply, TransportError};
use owncord_client::types::{Attachment, SessionId};
use owncord_services::Clips;
use owncord_services::clips::{ClipView, IDLE_CLOSE, REST_AFTER};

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
    /// Fetches dropped before they ended (a cancelled load).
    abandoned: AtomicUsize,
    /// Fetches started.
    started: AtomicUsize,
}

/// Counts a fetch dropped before it ended.
struct Abandon(Arc<Files>, bool);

impl Drop for Abandon {
    fn drop(&mut self) {
        if !self.1 {
            self.0.abandoned.fetch_add(1, Ordering::SeqCst);
        }
    }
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
        session: SessionId,
        id: String,
        _: u64,
    ) -> BoxFuture<'static, Result<MediaReply, TransportError>> {
        assert_eq!(session, self::session());
        let files = Arc::clone(&self.0);
        files.started.fetch_add(1, Ordering::SeqCst);
        let mut guard = Abandon(Arc::clone(&files), false);
        Box::pin(std::future::poll_fn(move |cx| {
            let guard = &mut guard;
            if files.held.lock().unwrap().contains(&id) {
                files.waiting.lock().unwrap().push(cx.waker().clone());
                return Poll::Pending;
            }
            guard.1 = true;
            if files.broken.lock().unwrap().contains(&id) {
                return Poll::Ready(Err(TransportError::Closed));
            }
            Poll::Ready(Ok(MediaReply {
                bytes: wav(8_000),
                content_type: Some("audio/wav".into()),
                animated: false,
            }))
        }))
    }
}

/// An output that records starts; its streams fail when told to.
#[derive(Default)]
struct Out {
    starts: AtomicUsize,
    closes: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
}

struct Stream(Arc<AtomicBool>, Arc<AtomicUsize>);

impl AudioStream for Stream {
    fn failed(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
}

struct SharedOut(Arc<Out>);

impl AudioOut for SharedOut {
    fn start(&self, _: Fill) -> Box<dyn AudioStream> {
        self.0.starts.fetch_add(1, Ordering::SeqCst);
        Box::new(Stream(Arc::clone(&self.0.fail), Arc::clone(&self.0.closes)))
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
        duration_ms: None,
        waveform: None,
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
        owncord_services::init_clips(fetch, sink, cx);
    });
    (files, out)
}

fn state(cx: &mut TestAppContext, id: &str) -> ClipView {
    cx.update(|cx| Clips::state(session(), id, cx))
}

fn toggle(cx: &mut TestAppContext, id: &str) {
    cx.update(|cx| Clips::toggle(session(), &clip(id), None, cx));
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
            ClipView::Loading(_) => std::thread::sleep(Duration::from_millis(10)),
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

/// Waits in real time until `n` fetches have started.
#[expect(
    clippy::disallowed_methods,
    reason = "the fetch starts on real runtime threads"
)]
fn started(files: &Files, n: usize) {
    for _ in 0..300 {
        if files.started.load(Ordering::SeqCst) >= n {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the fetch never started");
}

/// Waits in real time until `n` fetches were dropped unfinished.
#[expect(
    clippy::disallowed_methods,
    reason = "the cancelled fetch is dropped on real runtime threads"
)]
fn abandoned(cx: &mut TestAppContext, files: &Files, n: usize) -> usize {
    for _ in 0..300 {
        cx.run_until_parked();
        let now = files.abandoned.load(Ordering::SeqCst);
        if now >= n {
            return now;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    files.abandoned.load(Ordering::SeqCst)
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
    assert!(matches!(state(cx, "a"), ClipView::Loading(None)));
    started(&files, 1);
    toggle(cx, "b");
    assert!(matches!(state(cx, "a"), ClipView::Idle), "a was let go");
    let ClipView::Active { head, length } = settled(cx, "b") else {
        panic!("b plays");
    };
    assert!(head.is_playing());
    assert_eq!(length, Duration::from_secs(1));

    assert_eq!(abandoned(cx, &files, 1), 1, "a's fetch was cancelled");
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

fn output_open(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| Clips::player(cx).unwrap().read(cx).output_open())
}

/// A clip left paused closes its output after a while; play opens it again.
#[gpui::test]
fn a_still_clip_closes_its_output_and_play_reopens_it(cx: &mut TestAppContext) {
    let (_files, out) = start(cx);
    toggle(cx, "a");
    assert!(matches!(settled(cx, "a"), ClipView::Active { .. }));
    toggle(cx, "a");
    cx.executor().advance_clock(IDLE_CLOSE / 2);
    cx.run_until_parked();
    assert!(output_open(cx), "a short pause keeps the device");
    cx.executor().advance_clock(IDLE_CLOSE);
    cx.run_until_parked();
    assert!(!output_open(cx));
    assert_eq!(out.closes.load(Ordering::SeqCst), 1);
    assert!(
        matches!(state(cx, "a"), ClipView::Active { .. }),
        "still loaded"
    );

    toggle(cx, "a");
    assert!(output_open(cx));
    assert_eq!(out.starts.load(Ordering::SeqCst), 2);
    let ClipView::Active { head, .. } = state(cx, "a") else {
        panic!("a plays");
    };
    assert!(head.is_playing());
    stop(cx);
}

fn rests(cx: &mut TestAppContext) -> bool {
    cx.executor().advance_clock(REST_AFTER);
    cx.run_until_parked();
    !cx.update(|cx| Clips::player(cx).unwrap().read(cx).in_memory())
}

/// A clip left paused for minutes leaves the memory. Its card stays as it
/// was, and play loads it again and goes on from its place, also when that
/// was moved meanwhile.
#[gpui::test]
fn a_clip_still_for_minutes_leaves_the_memory_and_goes_on_from_its_place(cx: &mut TestAppContext) {
    let (files, out) = start(cx);
    for (id, file, round) in [("a", clip("a"), 1), ("v", voice("v"), 2)] {
        let play = |cx: &mut TestAppContext| {
            cx.update(|cx| Clips::toggle(session(), &file, None, cx));
            let ClipView::Active { head, length } = settled(cx, id) else {
                panic!("{id} is there");
            };
            assert_eq!(length, Duration::from_secs(1));
            head
        };
        let head = play(cx);
        cx.update(|cx| Clips::seek(session(), id, 0.25, cx));
        play(cx);
        assert!(!head.is_playing());
        assert!(rests(cx), "{id}");
        let ClipView::Active { head, length } = state(cx, id) else {
            panic!("{id} looks as before");
        };
        assert_eq!(length, Duration::from_secs(1));
        assert!((head.fraction() - 0.25).abs() < 0.01);
        cx.update(|cx| Clips::seek(session(), id, 0.5, cx));

        // It fails to load again: the next try goes on from there too.
        files.broken.lock().unwrap().insert(id.into());
        cx.update(|cx| Clips::toggle(session(), &file, None, cx));
        assert!(matches!(settled(cx, id), ClipView::Failed));
        files.broken.lock().unwrap().clear();
        files.held.lock().unwrap().insert(id.into());
        cx.update(|cx| Clips::toggle(session(), &file, None, cx));
        let ClipView::Loading(Some(rest)) = state(cx, id) else {
            panic!("{id} loads and keeps its place");
        };
        assert!((rest.head.fraction() - 0.5).abs() < 0.01);
        assert_eq!(rest.length, Duration::from_secs(1));
        files.release(id);

        let ClipView::Active { head, .. } = settled(cx, id) else {
            panic!("{id} is there again");
        };
        assert!(head.is_playing());
        assert!((head.fraction() - 0.5).abs() < 0.01);
        assert!(!rests(cx), "it plays");
        assert_eq!(files.started.load(Ordering::SeqCst), 3 * round);
        assert_eq!(out.starts.load(Ordering::SeqCst), 2 * round);
    }
    stop(cx);
}

/// The volume holds for the clip that plays and for the next one. At zero
/// clips are muted, and the sound comes back as loud as it was.
#[gpui::test]
fn the_volume_holds_for_every_clip(cx: &mut TestAppContext) {
    let (_files, _out) = start(cx);
    let set = |cx: &mut TestAppContext, v| cx.update(|cx| Clips::set_volume(v, cx));
    let plays_at = |cx: &mut TestAppContext, id: &str| {
        let ClipView::Active { head, .. } = settled(cx, id) else {
            panic!("{id} plays");
        };
        assert_eq!(head.volume(), cx.update(|cx| Clips::volume(cx)));
        head.volume()
    };
    toggle(cx, "a");
    assert_eq!(plays_at(cx, "a"), 1.);
    set(cx, 0.25);
    assert_eq!(plays_at(cx, "a"), 0.25);
    toggle(cx, "b");
    assert_eq!(plays_at(cx, "b"), 0.25);
    set(cx, 0.);
    assert!(cx.update(|cx| Clips::muted(cx)));
    assert_eq!(plays_at(cx, "b"), 0.);
    cx.update(Clips::toggle_mute);
    assert_eq!(plays_at(cx, "b"), 0.25);
    stop(cx);
}

/// A session that ends stops its clip and cancels its load.
#[gpui::test]
fn the_end_of_a_session_stops_its_clip(cx: &mut TestAppContext) {
    let (files, out) = start(cx);
    let end = cx.update(|cx| Clips::session_ender(cx));
    toggle(cx, "a");
    assert!(matches!(settled(cx, "a"), ClipView::Active { .. }));
    end(session());
    cx.run_until_parked();
    assert!(matches!(state(cx, "a"), ClipView::Idle));
    assert_eq!(out.closes.load(Ordering::SeqCst), 1);

    files.held.lock().unwrap().insert("b".into());
    toggle(cx, "b");
    started(&files, 2);
    end(session());
    cx.run_until_parked();
    assert!(matches!(state(cx, "b"), ClipView::Idle));
    assert_eq!(abandoned(cx, &files, 1), 1, "b's fetch was cancelled");
    stop(cx);
}

/// A voice message of a second.
fn voice(id: &str) -> Attachment {
    Attachment {
        duration_ms: Some(1_000),
        waveform: Some("_wA".into()),
        ..clip(id)
    }
}

/// Edge case: the speed changes while the file loads, and again while it
/// plays. It goes on from its place at the new speed.
#[gpui::test]
fn a_voice_message_changes_speed_while_it_loads_and_plays(cx: &mut TestAppContext) {
    let (files, out) = start(cx);
    files.held.lock().unwrap().insert("v".into());
    cx.update(|cx| {
        Clips::seek_voice(session(), "v", 0.5, cx);
        Clips::toggle(session(), &voice("v"), None, cx);
        Clips::next_speed(session(), "v", cx);
    });
    started(&files, 1);
    files.release("v");
    let ClipView::Active { head, length } = settled(cx, "v") else {
        panic!("v plays");
    };
    assert_eq!(length, Duration::from_secs(1), "as it was spoken");
    let place = head.position().as_secs_f64();
    assert!(
        (place - 0.5 / 1.5).abs() < 0.03,
        "half of the faster sound: {place}"
    );

    cx.update(|cx| Clips::next_speed(session(), "v", cx));
    cx.run_until_parked();
    let ClipView::Active { head: fast, .. } = state(cx, "v") else {
        panic!("v plays on");
    };
    assert!(fast.is_playing());
    assert!((fast.position().as_secs_f64() - 0.25).abs() < 0.03);
    assert_eq!(out.starts.load(Ordering::SeqCst), 2);
    assert_eq!(out.closes.load(Ordering::SeqCst), 1, "one sound at a time");
    stop(cx);
}

/// Quick presses on the speed button make one new sound, at the last speed;
/// round to the speed it has, none.
#[gpui::test]
fn quick_changes_of_the_speed_are_one_change(cx: &mut TestAppContext) {
    let (_files, out) = start(cx);
    cx.update(|cx| Clips::toggle(session(), &voice("v"), None, cx));
    assert!(matches!(settled(cx, "v"), ClipView::Active { .. }));
    let press = |cx: &mut TestAppContext, times: usize| {
        cx.update(|cx| (0..times).for_each(|_| Clips::next_speed(session(), "v", cx)));
        cx.run_until_parked();
        cx.update(|cx| Clips::voice(session(), "v", cx)).speed
    };
    assert_eq!(press(cx, 2), Speed::Double);
    assert_eq!(out.starts.load(Ordering::SeqCst), 2);
    assert_eq!(press(cx, 3), Speed::Double);
    assert_eq!(out.starts.load(Ordering::SeqCst), 2);
    assert_eq!(press(cx, 1), Speed::Normal);
    assert_eq!(out.starts.load(Ordering::SeqCst), 3);
    stop(cx);
}

/// Edge case: another clip plays. The voice message keeps its place and its
/// speed, and a change of its speed that is still being made starts nothing.
/// It has no volume control, so it is heard while clips are muted.
#[gpui::test]
fn a_voice_message_left_for_another_clip_keeps_its_place(cx: &mut TestAppContext) {
    let (_files, out) = start(cx);
    cx.update(Clips::toggle_mute);
    cx.update(|cx| Clips::toggle(session(), &voice("v"), None, cx));
    let ClipView::Active { head, .. } = settled(cx, "v") else {
        panic!("v plays");
    };
    assert_eq!(head.volume(), 1.);
    cx.update(|cx| {
        Clips::seek_voice(session(), "v", 0.4, cx);
        Clips::next_speed(session(), "v", cx);
        Clips::toggle(session(), &clip("a"), None, cx);
    });
    assert!(matches!(settled(cx, "a"), ClipView::Active { .. }));
    let left = cx.update(|cx| Clips::voice(session(), "v", cx));
    assert!(matches!(left.state, ClipView::Idle));
    assert!((left.at - 0.4).abs() < 0.01);
    assert_eq!(left.speed, Speed::Faster);
    assert_eq!(out.starts.load(Ordering::SeqCst), 2, "v once, then a");
    stop(cx);
}

/// Edge case: no output is left while a voice message plays. The next play
/// starts from where it was.
#[gpui::test]
fn a_voice_message_whose_output_fails_keeps_its_place(cx: &mut TestAppContext) {
    let (_files, out) = start(cx);
    cx.update(|cx| Clips::toggle(session(), &voice("v"), None, cx));
    assert!(matches!(settled(cx, "v"), ClipView::Active { .. }));
    cx.update(|cx| Clips::seek_voice(session(), "v", 0.4, cx));
    out.fail.store(true, Ordering::SeqCst);
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    let left = cx.update(|cx| Clips::voice(session(), "v", cx));
    assert!(matches!(left.state, ClipView::Failed));
    assert!((left.at - 0.4).abs() < 0.01, "{}", left.at);
    stop(cx);
}
