//! Who is fetched first, and who not at all.

use super::*;

/// Long enough for the loads just asked for to reach the queue.
async fn queued() {
    tokio::time::sleep(Duration::from_millis(100)).await;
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
    queued().await;
    let shown: Vec<_> = (0..6).map(|i| key(1, &format!("shown-{i}"))).collect();
    for k in &shown {
        assert_eq!(s.get(k), ImageState::Loading);
    }
    queued().await;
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
    queued().await;
    s.get(&past);
    queued().await;
    let mut told = s.subscribe();
    fake.release();
    queued().await;
    assert!(told.has_changed().unwrap());
    told.mark_unchanged();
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
    queued().await;
    assert_eq!(fake.in_flight.load(Ordering::SeqCst), 6);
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
    queued().await;
    s.get(&kept);
    s.get(&new);
    queued().await;
    let name = |k: &ImageKey| k.source.blob_key().unwrap();
    disk.cache.put(&name(&kept), &png(8, 8)).unwrap();
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    fake.release();
    for k in [&kept, &new] {
        assert!(matches!(settled(&s, k).await, ImageState::Ready(_)));
    }
    assert!(!paths(&fake).contains(&kept.source.path().unwrap()));
    for _ in 0..200 {
        if disk.cache.get(&name(&new)).is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the picture is not kept on the disk");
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
    queued().await;
    s.get(&next);
    assert!(s.unfinished(&next));
    queued().await;
    fake.release();
    queued().await;
    assert!(s.inner.lock().loading.is_empty());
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
    queued().await;
    s.get(&other);
    queued().await;
    for i in 1..10 {
        s.get(&key(1, &format!("a{i}")));
    }
    queued().await;
    s.end_session(session(1));
    fake.release();
    assert!(matches!(settled(&s, &other).await, ImageState::Ready(_)));
    queued().await;
    let other = other.source.path().unwrap();
    assert_eq!(paths(&fake).get(1..), Some([other].as_slice()));
    assert!(s.inner.lock().loading.is_empty());
}
