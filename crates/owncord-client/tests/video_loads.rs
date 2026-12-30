//! Loading a video's file in parts (D-700).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::future::pending;
use std::ops::Range;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use owncord_client::types::SessionId;
use owncord_client::videos::{Load, PartFetch, Showing, Video, VideoError, VideoFile, start_load};
use owncord_transport::{MediaPart, Phase, TransportError};

const FIT: (u32, u32) = (96, 64);
const MB: usize = 1024 * 1024;

/// What the server does with a part.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Part,
    /// The whole file: something between left out the range.
    Whole,
    Drop,
    Gone,
    Never,
}

type Answers = dyn Fn(usize, &Range<u64>) -> Answer + Send + Sync;

/// A server with one file, and what was asked of it.
struct Server {
    file: Vec<u8>,
    answer: Box<Answers>,
    asked: Mutex<Vec<Range<u64>>>,
}

impl Server {
    fn new(
        file: Vec<u8>,
        answer: impl Fn(usize, &Range<u64>) -> Answer + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            file,
            answer: Box::new(answer),
            asked: Mutex::default(),
        })
    }

    fn asked(&self) -> Vec<Range<u64>> {
        self.asked.lock().unwrap().clone()
    }

    async fn load(self: &Arc<Self>, load: Load) -> Result<Arc<VideoFile>, VideoError> {
        let session = SessionId::new(1).unwrap();
        start_load(Arc::clone(self) as _, session, "f1".into(), load).await
    }
}

impl PartFetch for Server {
    fn fetch_part(
        &self,
        _: SessionId,
        id: String,
        range: Range<u64>,
        whole: u64,
    ) -> Pin<Box<dyn Future<Output = Result<MediaPart, TransportError>> + Send + 'static>> {
        assert_eq!(id, "f1");
        let number = {
            let mut asked = self.asked.lock().unwrap();
            asked.push(range.clone());
            asked.len()
        };
        let total = self.file.len() as u64;
        let answer = (self.answer)(number, &range);
        let range = match answer {
            Answer::Whole => 0..total,
            _ => range.start..range.end.min(total),
        };
        let bytes = self.file[range.start as usize..range.end as usize].to_vec();
        Box::pin(async move {
            match answer {
                Answer::Part => {}
                Answer::Whole if total <= whole => {}
                Answer::Whole => return Err(TransportError::BodyTooLarge { cap: whole }),
                Answer::Drop => return Err(TransportError::Timeout(Phase::Body)),
                Answer::Gone => {
                    return Err(TransportError::Http {
                        status: 404,
                        api_code: None,
                    });
                }
                Answer::Never => pending().await,
            }
            Ok(MediaPart {
                start: range.start,
                total,
                bytes,
            })
        })
    }
}

fn clip() -> Vec<u8> {
    include_bytes!("fixtures/videos/h264.mp4").to_vec()
}

/// The clip with `size` bytes that say nothing before its index, which is at
/// its end.
fn large(size: usize) -> Vec<u8> {
    let mut file = clip();
    let index = file.windows(4).rposition(|name| name == b"moov").unwrap() - 4;
    let mut nothing = u32::try_from(size).unwrap().to_be_bytes().to_vec();
    nothing.extend(b"free");
    nothing.resize(size, 0);
    file.splice(index..index, nothing);
    file
}

async fn poster(file: Arc<VideoFile>) -> Result<(), VideoError> {
    let read = tokio::task::spawn_blocking(move || Video::poster(file, FIT));
    read.await.unwrap().map(drop)
}

async fn showing(file: Arc<VideoFile>) -> Result<Showing, VideoError> {
    let open = tokio::task::spawn_blocking(move || Showing::new(file, FIT));
    open.await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_poster_takes_only_the_parts_it_needs() {
    let server = Server::new(large(40 * MB), |_, _| Answer::Part);
    poster(server.load(Load::Poster).await.unwrap())
        .await
        .unwrap();
    let asked = server.asked();
    let bytes: u64 = asked.iter().map(|range| range.end - range.start).sum();
    assert!(bytes < 2 * MB as u64, "{asked:?}");
}

/// Edge case: the network drops while a part is on its way. It is asked for
/// again, and after some tries the video fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_that_did_not_arrive_is_asked_for_again() {
    let server = Server::new(large(3 * MB), |number, _| match number {
        2 => Answer::Drop,
        _ => Answer::Part,
    });
    poster(server.load(Load::Poster).await.unwrap())
        .await
        .unwrap();
    let asked = server.asked();
    assert_eq!(asked[1], asked[2], "{asked:?}");

    let server = Server::new(large(3 * MB), |number, _| match number {
        1 => Answer::Part,
        _ => Answer::Gone,
    });
    let file = server.load(Load::Poster).await.unwrap();
    assert_eq!(poster(file).await, Err(VideoError::Fetch));
    let server = Server::new(clip(), |_, _| Answer::Gone);
    assert_eq!(
        server.load(Load::Play).await.unwrap_err(),
        VideoError::Fetch
    );
}

/// Edge case: a read of another place takes over from a part that is still on
/// its way.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_elsewhere_does_not_wait_for_a_part_on_its_way() {
    let slow = MB as u64..30 * MB as u64;
    let server = Server::new(large(40 * MB), move |_, range| {
        if slow.contains(&range.start) {
            Answer::Never
        } else {
            Answer::Part
        }
    });
    // Playing loads some of what follows the start: that part never comes.
    let file = server.load(Load::Play).await.unwrap();
    let began = Instant::now();
    while !server.asked().iter().any(|range| range.start >= MB as u64) {
        assert!(began.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, showing(file))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_file_may_come_whole() {
    let server = Server::new(clip(), |_, _| Answer::Whole);
    poster(server.load(Load::Poster).await.unwrap())
        .await
        .unwrap();
    assert_eq!(server.asked().len(), 1);
    let server = Server::new(large(5 * MB), |_, _| Answer::Whole);
    assert_eq!(
        server.load(Load::Poster).await.unwrap_err(),
        VideoError::Fetch
    );
    assert!(server.load(Load::Play).await.is_ok());
}

/// Letting go of a video ends its load and what waits for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_nobody_watches_loads_no_further() {
    let server = Server::new(large(3 * MB), |number, _| match number {
        1 => Answer::Part,
        _ => Answer::Never,
    });
    let file = server.load(Load::Poster).await.unwrap();
    let waits = tokio::spawn(poster(Arc::clone(&file)));
    let began = Instant::now();
    while !file.is_waiting() {
        assert!(began.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    file.stop(VideoError::Stopped);
    assert_eq!(waits.await.unwrap(), Err(VideoError::Stopped));
    let weak = Arc::downgrade(&file);
    drop(file);
    while weak.strong_count() > 0 {
        assert!(began.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
