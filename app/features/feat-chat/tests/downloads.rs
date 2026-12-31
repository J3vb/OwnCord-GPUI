//! Downloads from file cards (UI-19): one download per file at a time, and a
//! failed one shows as failed and can be tried again.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::time::Duration;

use gpui::TestAppContext;
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::downloads::{FileSaver, Progress, SaveError};
use owncord_client::images::BoxFuture;
use owncord_client::types::{Attachment, SessionId};
use owncord_services::Downloads;
use owncord_services::downloads::Download;

/// A saver whose downloads wait until the test lets them end.
#[derive(Default)]
struct Saver {
    saves: AtomicUsize,
    fail: AtomicBool,
    open: AtomicBool,
    waiting: Mutex<Vec<Waker>>,
    /// The progress of the last download that started.
    last: Mutex<Option<Arc<Progress>>>,
}

impl Saver {
    fn release(&self) {
        self.open.store(true, Ordering::SeqCst);
        for w in self.waiting.lock().unwrap().drain(..) {
            w.wake();
        }
    }
}

struct Shared(Arc<Saver>);

impl FileSaver for Shared {
    fn save(
        &self,
        session: SessionId,
        _: String,
        _: PathBuf,
        progress: Arc<Progress>,
    ) -> BoxFuture<'static, Result<u64, SaveError>> {
        assert_eq!(session, self::session());
        let s = Arc::clone(&self.0);
        s.saves.fetch_add(1, Ordering::SeqCst);
        progress.add(50);
        *s.last.lock().unwrap() = Some(Arc::clone(&progress));
        Box::pin(std::future::poll_fn(move |cx| {
            if !s.open.load(Ordering::SeqCst) {
                s.waiting.lock().unwrap().push(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(if s.fail.load(Ordering::SeqCst) {
                Err(SaveError::Network(None))
            } else {
                Ok(100)
            })
        }))
    }
}

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}

fn start(cx: &mut TestAppContext) -> Arc<Saver> {
    let saver = Arc::new(Saver::default());
    // The download ends on the runtime's threads.
    cx.executor().allow_parking();
    let shared = Arc::new(Shared(Arc::clone(&saver)));
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_downloads(shared, cx);
    });
    saver
}

fn state(cx: &mut TestAppContext) -> Option<Download> {
    cx.update(|cx| Downloads::state(session(), "f1", cx))
}

fn save(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| Downloads::save_to(session(), "f1", 100, PathBuf::from("x"), cx))
}

/// Waits (in real time: the download ends on tokio) until it stops running.
#[expect(
    clippy::disallowed_methods,
    reason = "the download ends on real runtime threads, outside the test clock"
)]
fn settled(cx: &mut TestAppContext) -> Option<Download> {
    for _ in 0..500 {
        cx.run_until_parked();
        match state(cx) {
            Some(Download::Running { .. }) => std::thread::sleep(Duration::from_millis(10)),
            done => return done,
        }
    }
    panic!("the download never ended");
}

fn stop(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Tokio::shutdown(cx, Duration::from_secs(1));
    });
}

/// Edge case: a second click while the file downloads starts nothing; the
/// card shows the progress and goes back to its size when the file is saved.
#[gpui::test]
fn a_second_click_while_downloading_starts_nothing(cx: &mut TestAppContext) {
    let saver = start(cx);
    assert!(save(cx));
    assert!(!save(cx), "already downloading");
    let running = state(cx).expect("running");
    assert_eq!(running.percent(), Some(50));
    assert_eq!(saver.saves.load(Ordering::SeqCst), 1);
    saver.release();
    assert!(settled(cx).is_none(), "a saved file shows its size again");
    assert_eq!(saver.saves.load(Ordering::SeqCst), 1);
    stop(cx);
}

#[gpui::test]
fn a_saved_file_is_said_and_offered(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let saver = start(cx);
    saver.release();
    assert!(save(cx));
    assert!(settled(cx).is_none());
    let said = cx.update(|cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.last().map(|t| t.message.as_str()), Some("Saved x"));
    stop(cx);
}

/// A download that failed shows as failed, and the next click tries again.
#[gpui::test]
fn a_failed_download_shows_and_can_be_tried_again(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let saver = start(cx);
    saver.fail.store(true, Ordering::SeqCst);
    saver.release();
    assert!(save(cx));
    assert!(matches!(settled(cx), Some(Download::Failed(_))));
    let said = cx.update(|cx| owncord_ui::toast::shown(cx));
    let kinds: Vec<_> = said.iter().map(|t| t.kind).collect();
    assert_eq!(
        kinds,
        [owncord_ui::ToastKind::Error],
        "also far from its card"
    );
    saver.fail.store(false, Ordering::SeqCst);
    assert!(save(cx), "a failed download can be tried again");
    assert!(settled(cx).is_none());
    assert_eq!(saver.saves.load(Ordering::SeqCst), 2);
    stop(cx);
}

fn cancel(cx: &mut TestAppContext) {
    cx.update(|cx| Downloads::cancel(session(), "f1", cx));
}

/// Edge case: a stopped download says nothing, and a new try right after it
/// is left alone when the stopped one ends.
#[gpui::test]
fn a_stopped_download_is_gone_and_does_not_touch_the_next_try(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let saver = start(cx);
    assert!(save(cx));
    cancel(cx);
    assert!(state(cx).is_none(), "the card shows its size again");
    assert!(save(cx), "it can start again at once");
    cx.run_until_parked();
    assert!(matches!(state(cx), Some(Download::Running { .. })));
    saver.release();
    assert!(settled(cx).is_none());
    assert_eq!(saver.saves.load(Ordering::SeqCst), 2);
    let said = cx.update(|cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1, "only the second try says it saved");
    stop(cx);
}

/// Edge case: a stop that comes while the file is being put in its place is
/// too late, and the download ends as saved.
#[gpui::test]
fn a_stop_that_comes_too_late_changes_nothing(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let saver = start(cx);
    assert!(save(cx));
    let progress = saver.last.lock().unwrap().clone().unwrap();
    assert!(progress.finish());
    cancel(cx);
    assert!(matches!(state(cx), Some(Download::Running { .. })));
    saver.release();
    assert!(settled(cx).is_none());
    let said = cx.update(|cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.last().map(|t| t.message.as_str()), Some("Saved x"));
    stop(cx);
}

/// A saver that keeps opened files in a folder of its own.
struct Opening(Arc<Saver>, PathBuf);

impl FileSaver for Opening {
    fn save(
        &self,
        session: SessionId,
        id: String,
        dest: PathBuf,
        progress: Arc<Progress>,
    ) -> BoxFuture<'static, Result<u64, SaveError>> {
        Shared(Arc::clone(&self.0)).save(session, id, dest, progress)
    }

    fn open_dir(&self, session: SessionId) -> Option<PathBuf> {
        assert_eq!(session, self::session());
        Some(self.1.clone())
    }
}

fn video(size: u64) -> Attachment {
    Attachment {
        id: "v1".into(),
        filename: "clip.mp4".into(),
        size,
        mime_type: Some("video/mp4".into()),
        url: None,
        width: None,
        height: None,
        duration_ms: None,
        waveform: None,
    }
}

/// Edge case: a video already in the cache whole opens without a second
/// download, and one that is not downloads once however often it is
/// clicked.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test sets up and checks the open folder on disk"
)]
fn a_video_opens_from_the_cache_or_downloads_once(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!("oc-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let saver = Arc::new(Saver::default());
    cx.executor().allow_parking();
    let opening = Arc::new(Opening(Arc::clone(&saver), dir.clone()));
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_downloads(opening, cx);
    });
    let open = |cx: &mut TestAppContext, size| {
        cx.update(|cx| Downloads::open(session(), &video(size), cx))
    };
    assert!(open(cx, 5));
    assert!(!open(cx, 5), "already downloading");
    saver.release();
    let state = |cx: &mut TestAppContext| cx.update(|cx| Downloads::state(session(), "v1", cx));
    for _ in 0..500 {
        cx.run_until_parked();
        if state(cx).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(state(cx).is_none());
    assert_eq!(saver.saves.load(Ordering::SeqCst), 1);
    assert!(dir.is_dir(), "the open folder is made");

    // The fake saver writes nothing: put the whole file there by hand.
    std::fs::write(dir.join("v1-clip.mp4"), b"12345").unwrap();
    assert!(open(cx, 5));
    for _ in 0..500 {
        cx.run_until_parked();
        if state(cx).is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        saver.saves.load(Ordering::SeqCst),
        1,
        "opened from the cache"
    );
    let _ = std::fs::remove_dir_all(&dir);
    stop(cx);
}
