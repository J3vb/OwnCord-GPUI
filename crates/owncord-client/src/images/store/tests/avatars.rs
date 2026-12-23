//! Profile pictures: the small still, the mark of one that moves, and the
//! original when there is no still.

use super::*;

fn avatar(id: &str, side: u32) -> ImageKey {
    ImageKey {
        session: session(1),
        source: ImageSource::avatar(id, AvatarSize::for_side(side)).unwrap(),
        fit: Fit {
            width: side,
            height: side,
        },
    }
}

/// Prepared value: the decoded size and whether it moves.
fn moving(fake: &Arc<Fake>) -> ImageStore<(u32, u32, bool)> {
    ImageStore::new(
        Arc::clone(fake) as Arc<dyn MediaFetch>,
        |d: DecodedImage| (d.width(), d.height(), d.animated),
        ImageStoreConfig::default(),
        tokio::runtime::Handle::current(),
    )
}

#[test]
fn a_profile_picture_asks_for_the_still_that_fits() {
    let path = |side| avatar("ab-1", side).source.path();
    assert_eq!(
        path(128).as_deref(),
        Some("/api/v1/files/ab-1/thumb?size=128")
    );
    assert_eq!(
        path(129).as_deref(),
        Some("/api/v1/files/ab-1/thumb?size=256")
    );
    let original = ImageSource::avatar("ab-1", AvatarSize::Original).unwrap();
    assert_eq!(original.path().as_deref(), Some("/api/v1/files/ab-1"));
    assert_eq!(
        original.blob_key(),
        ImageSource::attachment("ab-1", false).unwrap().blob_key()
    );
    assert!(ImageSource::avatar("../me", AvatarSize::Small).is_none());
}

/// A wide picture fills its square with its middle and is not squeezed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_picture_fills_its_box() {
    let fake = Fake::new(png(200, 100));
    let s = moving(&fake);
    assert_eq!(
        settled(&s, &avatar("a", 40)).await,
        ImageState::Ready((40, 40, false))
    );
    // One smaller than its box is cut to the box's shape and stays small.
    assert_eq!(
        settled(&s, &avatar("b", 160)).await,
        ImageState::Ready((100, 100, false))
    );
}

/// Edge case: the server has no small still (an old file, or one it could
/// not shrink): the original shows, and the still is not asked for again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_still_the_original_shows() {
    let fake = Fake::new(png(64, 64));
    *fake.no_stills.lock().unwrap() = true;
    let s = moving(&fake);
    let k = avatar("a", 32);
    assert_eq!(settled(&s, &k).await, ImageState::Ready((32, 32, false)));
    assert_eq!(s.get(&k), ImageState::Ready((32, 32, false)));
    assert_eq!(
        *fake.paths.lock().unwrap(),
        ["/api/v1/files/a/thumb?size=128", "/api/v1/files/a"]
    );
}

/// The mark that the original moves comes with the still, and is still known
/// when the still comes back from the disk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moving_picture_is_still_known_after_a_restart() {
    let fake = Fake::new(png(64, 64));
    *fake.animated.lock().unwrap() = true;
    let disk = Disk::new("avatars");
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let k = avatar("a", 32);
    assert_eq!(
        settled(&moving(&fake), &k).await,
        ImageState::Ready((32, 32, true))
    );
    let on_disk = moving_key(&k.source.blob_key().unwrap());
    for _ in 0..500 {
        if disk.cache.get(&on_disk).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    *fake.animated.lock().unwrap() = false;
    assert_eq!(
        settled(&moving(&fake), &k).await,
        ImageState::Ready((32, 32, true))
    );
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
}
