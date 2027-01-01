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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use owncord_client::types::SessionId;
use owncord_client::videos::{
    Load, PartFetch, Showing, SilentClock, Video, VideoError, VideoFile, start_load,
};
use owncord_transport::{MediaPart, Phase, TransportError};

const FIT: (u32, u32) = (96, 64);
const MB: usize = 1024 * 1024;

/// What the server does with a part.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Part,
    /// The whole file: something between left out the range.
    Whole,
    /// The start of it, less than a piece the client keeps.
    Short,
    Drop,
    Busy,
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
        let mut bytes = self.file[range.start as usize..range.end as usize].to_vec();
        Box::pin(async move {
            match answer {
                Answer::Part => {}
                Answer::Short => bytes.truncate(1000),
                Answer::Whole if total <= whole => {}
                Answer::Whole => return Err(TransportError::BodyTooLarge { cap: whole }),
                Answer::Drop => return Err(TransportError::Timeout(Phase::Body)),
                Answer::Busy | Answer::Gone => {
                    return Err(TransportError::Http {
                        status: if answer == Answer::Busy { 503 } else { 404 },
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
    for answer in [Answer::Drop, Answer::Busy] {
        let server = Server::new(large(3 * MB), move |number, _| match number {
            2 => answer,
            _ => Answer::Part,
        });
        poster(server.load(Load::Poster).await.unwrap())
            .await
            .unwrap();
        let asked = server.asked();
        assert_eq!(asked[1], asked[2], "{asked:?}");
    }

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

/// Waits until `done`.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < Duration::from_secs(20), "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Edge case: a server that keeps giving less than a part.
#[tokio::test(flavor = "multi_thread")]
async fn parts_that_bring_nothing_end_the_load() {
    let server = Server::new(large(3 * MB), |number, _| match number {
        1 => Answer::Part,
        _ => Answer::Short,
    });
    let file = server.load(Load::Poster).await.unwrap();
    let read = tokio::time::timeout(Duration::from_secs(10), poster(Arc::clone(&file))).await;
    file.stop(VideoError::Stopped);
    assert_eq!(read, Ok(Err(VideoError::Fetch)));
    assert_eq!(server.asked().len(), 2);
}

/// What is loaded beforehand may fail: only what is read ends the video.
#[tokio::test(flavor = "multi_thread")]
async fn a_part_nothing_waits_for_may_not_come() {
    let last = 3 * MB as u64;
    let server = Server::new(large(4 * MB), move |number, range| {
        if number == 1 || range.start >= last {
            Answer::Part
        } else {
            Answer::Gone
        }
    });
    let file = server.load(Load::Play).await.unwrap();
    until("more is asked for", || server.asked().len() > 1).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    showing(file).await.unwrap();
}

/// A clip without sound whose pictures come long after its index, and where
/// they start.
fn apart() -> (Vec<u8>, u64) {
    const GAP: usize = 3 * MB;
    let mut file = include_bytes!("fixtures/videos/h264-deep.mp4").to_vec();
    let find = |file: &[u8], name: &[u8]| file.windows(4).rposition(|n| n == name).unwrap();
    let index = find(&file, b"moov") - 4;
    let mut index = file.split_off(index);
    let shift = (index.len() + GAP) as u32;
    let place = find(&index, b"stco") + 12;
    let entry = index[place..].first_chunk_mut::<4>().unwrap();
    *entry = (u32::from_be_bytes(*entry) + shift).to_be_bytes();
    index.extend((GAP as u32).to_be_bytes());
    index.extend(b"free");
    index.resize(shift as usize, 0);
    let pictures = find(&file, b"mdat") - 4;
    file.splice(pictures..pictures, index);
    (file, (pictures + shift as usize) as u64)
}

/// Edge case: the network drops while a video without sound plays. It stands
/// still until its pictures are there.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_video_waits_for_its_pictures() {
    let (file, pictures) = apart();
    let down = Arc::new(AtomicBool::new(true));
    let broken = Arc::clone(&down);
    let server = Server::new(file, move |_, range| {
        let needed = range.end > pictures;
        if needed && broken.load(Ordering::Acquire) {
            Answer::Drop
        } else {
            Answer::Part
        }
    });
    let showing = showing(server.load(Load::Play).await.unwrap())
        .await
        .unwrap();
    showing.head().play();
    let _clock = SilentClock::start(showing.fill());
    until("it waits", || showing.is_waiting()).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let at = showing.head().position();
    assert!(at < Duration::from_millis(100), "{at:?}");
    down.store(false, Ordering::Release);
    until("it plays", || !showing.head().is_playing()).await;
    assert!(!showing.failed());
    assert_eq!(showing.head().position(), showing.length());
}

/// Two videos recorded without their length, as a browser and a camera do,
/// with much that says nothing before the last pictures. That is in pieces, as
/// what is recorded is: only going over all of them finds the end from here.
fn recorded() -> [(&'static str, Vec<u8>); 3] {
    const PIECES: usize = 40;
    let mut webm = include_bytes!("fixtures/videos/live.webm").to_vec();
    let last = webm.windows(4).rposition(|n| n == [0x1F, 0x43, 0xB6, 0x75]);
    let mut nothing = vec![0xEC, 1];
    nothing.extend(&(MB as u64).to_be_bytes()[1..]);
    nothing.extend(vec![0; MB]);
    let last = last.unwrap();
    webm.splice(last..last, nothing.repeat(PIECES));
    // The same with a checksum in front of what the last cluster holds.
    let mut checked = webm.clone();
    let size = checked
        .windows(4)
        .rposition(|n| n == [0x1F, 0x43, 0xB6, 0x75]);
    let size = size.unwrap() + 4;
    assert_eq!(checked[size..size + 2], [0x41, 0x20]);
    checked.splice(size..size + 2, [0x41, 0x26, 0xBF, 0x84, 1, 2, 3, 4]);

    let mut mp4 = include_bytes!("fixtures/videos/fragments.mp4").to_vec();
    let last = mp4.windows(4).rposition(|n| n == b"moof").unwrap() - 4;
    let mut nothing = (MB as u32).to_be_bytes().to_vec();
    nothing.extend(b"free");
    nothing.resize(MB, 0);
    mp4.splice(last..last, nothing.repeat(PIECES));
    [("webm", webm), ("checksum", checked), ("mp4", mp4)]
}

/// Edge case: most of a video that does not say how long it is has not arrived.
/// Its end says so, and it plays from its start.
#[tokio::test(flavor = "multi_thread")]
async fn a_recorded_video_plays_before_all_of_it_is_there() {
    for (name, file) in recorded() {
        let end = (file.len() - 4 * MB) as u64;
        let server = Server::new(file, move |_, range| {
            if (4 * MB as u64..end).contains(&range.start) {
                Answer::Never
            } else {
                Answer::Part
            }
        });
        let showing = showing(server.load(Load::Play).await.unwrap());
        let showing = tokio::time::timeout(Duration::from_secs(20), showing).await;
        let showing = showing.expect(name).unwrap();
        let length = showing.length().as_secs_f32();
        assert!((1.95..2.1).contains(&length), "{name}: {length}");
        showing.head().play();
        let _clock = SilentClock::start(showing.fill());
        until(name, || showing.take_picture().is_some()).await;
        assert!(!showing.failed(), "{name}");
    }
}

/// `fragments.mp4` up to the end of fragment `count`, each with `more` bytes
/// behind its samples, and where the fragments start.
fn large_fragments(count: usize, more: usize) -> (Vec<u8>, Vec<u64>) {
    let clip = include_bytes!("fixtures/videos/fragments.mp4");
    let starts = clip.windows(4).enumerate().filter(|(_, n)| *n == b"moof");
    let starts: Vec<usize> = starts.map(|(at, _)| at - 4).collect();
    let mut file = clip[..starts[0]].to_vec();
    let mut places = Vec::new();
    for start in &starts[..count] {
        places.push(file.len() as u64);
        let size = |at: usize| u32::from_be_bytes(clip[at..at + 4].try_into().unwrap()) as usize;
        let samples = start + size(*start);
        file.extend(&clip[*start..samples]);
        file.extend(((size(samples) + more) as u32).to_be_bytes());
        file.extend(&clip[samples + 4..samples + size(samples)]);
        file.resize(file.len() + more, 0);
    }
    (file, places)
}

/// Edge case: a video in few large fragments has not arrived. Only their
/// starts are needed to play it and to say how long it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_in_large_fragments_plays_before_they_are_there() {
    for count in [1, 3] {
        let (file, starts) = large_fragments(count, 40 * MB);
        let server = Server::new(file, move |_, range| {
            let near = |at: &u64| (*at..at + 4 * MB as u64).contains(&(range.start + 64 * 1024));
            if starts.iter().any(near) {
                Answer::Part
            } else {
                Answer::Never
            }
        });
        let showing = showing(server.load(Load::Play).await.unwrap());
        let showing = tokio::time::timeout(Duration::from_secs(20), showing).await;
        let length = showing.expect("it plays").unwrap().length().as_secs_f32();
        let wanted = if count == 3 { 1.95..2.1 } else { 0.3..1.0 };
        assert!(wanted.contains(&length), "{count}: {length}");
    }
}

/// How long a video plays is what its last fragment says, in two forms: with
/// pictures of a second each and no sound, and without the time it starts at.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_fragment_says_how_long_a_video_is() {
    let clip = include_bytes!("fixtures/videos/fragments.mp4");
    let last = clip.windows(4).rposition(|n| n == b"moof").unwrap();
    let places = |name: &'static [u8; 4]| {
        let all = clip.windows(4).enumerate().skip(last);
        all.filter(move |(_, n)| *n == name).map(|(at, _)| at)
    };
    let mut slow = clip.to_vec();
    let lasts = places(b"tfhd").next().unwrap() + 12;
    assert_eq!(slow[lasts..lasts + 4], 1024_u32.to_be_bytes());
    slow[lasts..lasts + 4].copy_from_slice(&15_360_u32.to_be_bytes());
    let sound = places(b"traf").nth(1).unwrap();
    slow[sound..sound + 4].copy_from_slice(b"free");
    let mut undated = clip.to_vec();
    for at in places(b"tfdt") {
        undated[at..at + 4].copy_from_slice(b"free");
    }
    for (name, file, wanted) in [
        ("slow", slow, 11.25..11.28),
        ("undated", undated, 1.95..2.1),
    ] {
        let server = Server::new(file, |_, _| Answer::Part);
        let showing = showing(server.load(Load::Play).await.unwrap()).await;
        let length = showing.unwrap().length().as_secs_f32();
        assert!(wanted.contains(&length), "{name}: {length}");
    }
}

/// The sound of a video may start some fragments after its pictures.
#[tokio::test(flavor = "multi_thread")]
async fn sound_that_starts_late_is_played() {
    let clip = include_bytes!("fixtures/videos/fragments.mp4");
    let fragment = 1274..3795;
    let mut quiet = clip[fragment.clone()].to_vec();
    let sound = quiet.windows(4).rposition(|n| n == b"traf").unwrap();
    quiet[sound..sound + 4].copy_from_slice(b"free");
    for (before, silent) in [(5, false), (9, true)] {
        let mut file = clip.to_vec();
        file.splice(fragment.start..fragment.start, quiet.repeat(before));
        let server = Server::new(file, |_, _| Answer::Part);
        let showing = showing(server.load(Load::Play).await.unwrap()).await;
        assert_eq!(showing.unwrap().is_silent(), silent, "{before}");
    }
}

/// A WebM that says how long it is, with `size` bytes that say nothing before
/// its last pictures.
fn large_webm(size: usize) -> Vec<u8> {
    let mut file = include_bytes!("fixtures/videos/live.webm").to_vec();
    let find = |file: &[u8], id: &[u8]| file.windows(4).rposition(|n| n == id).unwrap();
    let clusters = file.windows(4).enumerate();
    let mut clusters = clusters.filter(|(_, n)| *n == [0x1F, 0x43, 0xB6, 0x75]);
    let last = clusters.nth(1).unwrap().0;
    let mut nothing = vec![0xEC, 1];
    nothing.extend(&(size as u64).to_be_bytes()[1..]);
    nothing.resize(size + nothing.len(), 0);
    file.splice(last..last, nothing);
    let about = find(&file, &[0x15, 0x49, 0xA9, 0x66]) + 4;
    let mut length = vec![0x44, 0x89, 0x88];
    length.extend(2000_f64.to_be_bytes());
    file[about] += length.len() as u8;
    file.splice(about + 1..=about, length);
    file
}

/// The same, with sound this client does not play.
fn silent_webm() -> Vec<u8> {
    let mut file = large_webm(3 * MB);
    let sound = file.windows(6).position(|n| n == b"A_OPUS").unwrap();
    file[sound + 2] = b'X';
    file
}

/// Edge case: the network goes away for good while a video plays. The app
/// hears of it, whatever the format.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_fails_when_the_rest_does_not_come() {
    for file in [large_webm(3 * MB), apart().0] {
        let server = Server::new(file, |number, _| match number {
            1 => Answer::Part,
            _ => Answer::Gone,
        });
        let showing = showing(server.load(Load::Play).await.unwrap()).await;
        let showing = showing.unwrap();
        showing.head().play();
        let _clock = SilentClock::start(showing.fill());
        until("it fails", || showing.failed()).await;
        assert!(!showing.head().is_playing());
        assert!(showing.head().position() < showing.length());
    }
}

/// Edge case: the network drops while a video plays that this client plays
/// without its sound. What is ready still shows; then it stands still, and
/// goes on from there.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_goes_on_from_the_picture_it_waited_at() {
    let file = silent_webm();
    let down = Arc::new(AtomicBool::new(true));
    let broken = Arc::clone(&down);
    let server = Server::new(file, move |number, _| {
        if number > 1 && broken.load(Ordering::Acquire) {
            Answer::Drop
        } else {
            Answer::Part
        }
    });
    let showing = showing(server.load(Load::Play).await.unwrap())
        .await
        .unwrap();
    assert!(showing.is_silent());
    showing.head().play();
    let _clock = SilentClock::start(showing.fill());
    // Of the first second all pictures are there. The last one is ready when
    // the one after it says how long it lasts.
    let last = |at: Duration| at > Duration::from_millis(874);
    until("the last one", || last(showing.head().position())).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let at = showing.head().position();
    assert!(at < Duration::from_millis(934), "{at:?}");
    let picture = showing.take_picture().unwrap();
    let gray = picture.bgra[(32 * 96 + 80) * 4];
    assert!(gray.abs_diff(20 + 13 * 7) < 5, "{gray}");
    down.store(false, Ordering::Release);
    until("it plays", || !showing.head().is_playing()).await;
    assert_eq!(showing.head().position(), showing.length());
}

/// Edge case: somebody jumps while pictures of the old place are ready, and
/// the file does not arrive. The video stands still where it jumped to.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_waits_where_it_jumped_to() {
    let server = Server::new(silent_webm(), |number, _| match number {
        1 => Answer::Part,
        _ => Answer::Drop,
    });
    let showing = showing(server.load(Load::Play).await.unwrap()).await;
    let showing = showing.unwrap();
    let _clock = SilentClock::start(showing.fill());
    let near = |at: Duration, to: u64| at.abs_diff(Duration::from_millis(to)).as_millis() < 150;
    // The pictures up to 874 ms are there.
    showing.seek_to(0.35);
    until("it waits", || showing.is_waiting()).await;
    for to in [200, 1600] {
        showing.seek_to(to as f32 / 2000.);
        // The thread hears of it.
        tokio::time::sleep(Duration::from_millis(50)).await;
        showing.head().play();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let at = showing.head().position();
        assert!(near(at, to), "{at:?}");
        showing.head().pause();
    }
}

/// Edge case: a file whose first pictures lie behind much that says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_poster_takes_no_more_than_it_may() {
    let mut file = include_bytes!("fixtures/videos/live.webm").to_vec();
    let first = file.windows(4).position(|n| n == [0x1F, 0x43, 0xB6, 0x75]);
    let nothing = 80 * MB;
    let mut head = vec![0x1F, 0x43, 0xB6, 0x75, 1];
    head.extend([0xFF; 7]);
    head.extend([0xEC, 1]);
    head.extend(&(nothing as u64).to_be_bytes()[1..]);
    head.resize(head.len() + nothing, 0);
    let first = first.unwrap();
    // It had its size in two bytes.
    file.splice(first..first + 6, head);
    let server = Server::new(file, |_, _| Answer::Part);
    let file = server.load(Load::Poster).await.unwrap();
    assert_eq!(poster(file).await, Err(VideoError::Unsupported));
    assert!(server.asked().len() < 70);
}
