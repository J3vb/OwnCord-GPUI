//! Who is fetched first, and who not at all.

use owncord_testutil::until;

use super::super::queue::MOST_WAITING;
use super::*;

/// Waits until `fetching` loads fetch and `waiting` stand in a queue.
async fn queued<P>(s: &ImageStore<P>, fake: &Fake, fetching: usize, waiting: usize)
where
    P: Clone + Send + Sync + 'static,
{
    until("the loads are in the queue", || {
        let per_session: usize = {
            let state = s.inner.lock();
            state.sessions.values().map(|l| l.permits.waiting()).sum()
        };
        per_session + s.inner.global.waiting() == waiting
            && fake.in_flight.load(Ordering::SeqCst) == fetching
    })
    .await;
}

/// Longer than a draw lasts, and than a picture that is given up after 50 ms
/// may go unasked. On a busy machine it is longer still, which is as good.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn all_done<P: Clone + Send + Sync + 'static>(s: &ImageStore<P>) {
    until("nothing loads", || s.inner.lock().loading.is_empty()).await;
}

fn paths(fake: &Fake) -> Vec<String> {
    fake.paths.lock().unwrap().clone()
}

/// A long channel scrolled through on a slow line: the pictures where the
/// reader stops are the next to be fetched, in the order they were drawn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_on_screen_is_fetched_before_what_was_scrolled_past() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 1,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    for i in 0..300 {
        s.get(&key(1, &format!("past-{i}")));
    }
    // One is fetched, and those that found the queue full left it.
    let in_line = || s.inner.lock().loading.len() == 1 + MOST_WAITING;
    until("the others left", in_line).await;
    queued(&s, &fake, 1, MOST_WAITING).await;
    a_while().await;
    let shown: Vec<_> = (0..6).map(|i| key(1, &format!("shown-{i}"))).collect();
    for k in &shown {
        assert_eq!(s.get(k), ImageState::Loading);
    }
    until("these took the place of six", in_line).await;
    queued(&s, &fake, 1, MOST_WAITING).await;
    fake.release();
    for k in &shown {
        assert!(matches!(settled(&s, k).await, ImageState::Ready(_)));
    }
    let wanted: Vec<_> = shown.iter().filter_map(|k| k.source.path()).collect();
    assert_eq!(paths(&fake).get(1..7), Some(wanted.as_slice()));
}

/// Edge case: a picture that scrolled away while it waited is not fetched,
/// and asked for again later it loads as if it were new. Whoever waits is
/// told, so one that is on screen after all asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_nobody_asks_for_any_more_is_not_fetched() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 1,
        given_up_after: Duration::from_millis(50),
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let (busy, past) = (key(1, "busy"), key(1, "past"));
    s.get(&busy);
    queued(&s, &fake, 1, 0).await;
    s.get(&past);
    queued(&s, &fake, 1, 1).await;
    a_while().await;
    let told = s.subscribe();
    fake.release();
    all_done(&s).await;
    until("whoever waits is told", || told.has_changed().unwrap()).await;
    assert!(matches!(s.get(&busy), ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    assert!(s.inner.lock().loading.is_empty());
    assert!(matches!(settled(&s, &past).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
}

/// On a line so slow that everything waits longer than what is off screen
/// may, the pictures of a view that draws again on each change all arrive,
/// each fetched once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_view_that_keeps_asking_gets_all_its_pictures() {
    let fake = Fake::new(png(2, 2));
    let config = ImageStoreConfig {
        per_session: 1,
        given_up_after: Duration::ZERO,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let keys: Vec<_> = (0..30).map(|i| key(1, &format!("a{i}"))).collect();
    let mut told = s.subscribe();
    loop {
        told.mark_unchanged();
        let missing = keys.iter().filter(|k| s.get(k) == ImageState::Loading);
        if missing.count() == 0 {
            break;
        }
        let change = tokio::time::timeout(Duration::from_secs(10), told.changed());
        change.await.expect("the view is told to draw").unwrap();
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), keys.len());
}

/// What the disk has needs none of the slots for its server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_on_disk_does_not_wait_for_the_network() {
    let disk = Disk::new("no-wait");
    let fake = Fake::new(png(8, 8));
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let kept = key(1, "kept");
    let name = kept.source.blob_key().unwrap();
    disk.cache.put(&name, &png(8, 8)).unwrap();
    fake.hold();
    let s = store(&fake, ImageStoreConfig::default());
    for i in 0..10 {
        s.get(&key(1, &format!("slow-{i}")));
    }
    queued(&s, &fake, 6, 4).await;
    assert!(matches!(settled(&s, &kept).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 6);
    fake.release();
}

/// Edge case: a picture is asked for before the disk cache of its session is
/// open. By its turn it is: one on the disk is not fetched, another is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disk_cache_that_opens_while_a_picture_waits_is_used() {
    let disk = Disk::new("opens-late");
    let fake = Fake::new(png(8, 8));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 1,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let (kept, new) = (key(1, "kept"), key(1, "new"));
    s.get(&key(1, "busy"));
    queued(&s, &fake, 1, 0).await;
    s.get(&kept);
    s.get(&new);
    queued(&s, &fake, 1, 2).await;
    let name = |k: &ImageKey| k.source.blob_key().unwrap();
    disk.cache.put(&name(&kept), &png(8, 8)).unwrap();
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    fake.release();
    for k in [&kept, &new] {
        assert!(matches!(settled(&s, k).await, ImageState::Ready(_)));
    }
    assert!(!paths(&fake).contains(&kept.source.path().unwrap()));
    until("the picture is kept on the disk", || {
        disk.cache.get(&name(&new)).is_some()
    })
    .await;
}

/// A picture loaded ahead: whoever shows it later can tell one that waits, or
/// had to leave the queue, from one that came and is out of the memory again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_load_that_left_the_queue_is_not_finished() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 1,
        given_up_after: Duration::from_millis(50),
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let next = key(1, "next");
    assert!(!s.unfinished(&next), "not asked for");
    s.get(&key(1, "busy"));
    queued(&s, &fake, 1, 0).await;
    s.get(&next);
    assert!(s.unfinished(&next));
    queued(&s, &fake, 1, 1).await;
    a_while().await;
    fake.release();
    all_done(&s).await;
    assert!(s.unfinished(&next), "it left the queue");
    assert!(matches!(settled(&s, &next).await, ImageState::Ready(_)));
    s.next_round();
    s.forget_unasked();
    assert_eq!(s.peek(&next), None);
    assert!(!s.unfinished(&next), "it came");
}

/// Edge case: a session ends while its pictures wait for the slots that
/// another one shares with it. None of them is fetched, and the other's go
/// on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pictures_of_a_session_that_ended_leave_the_queue() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        global: 1,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let other = key(2, "other");
    s.get(&key(1, "a0"));
    queued(&s, &fake, 1, 0).await;
    s.get(&other);
    queued(&s, &fake, 1, 1).await;
    for i in 1..10 {
        s.get(&key(1, &format!("a{i}")));
    }
    queued(&s, &fake, 1, 10).await;
    s.end_session(session(1));
    fake.release();
    assert!(matches!(settled(&s, &other).await, ImageState::Ready(_)));
    all_done(&s).await;
    a_while().await;
    let other = other.source.path().unwrap();
    assert_eq!(paths(&fake).get(1..), Some([other].as_slice()));
}
