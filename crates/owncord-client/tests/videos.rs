//! Videos in messages (D-700): the clips of `fixtures/videos/make.sh`, which
//! says what is in them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_client::clips::{Fill, OUT_RATE};
use owncord_client::videos::{Picture, Poster, Showing, Video, VideoError, VideoFile};

const FIT: (u32, u32) = (96, 64);

/// Every clip this client plays, and whether it has sound.
const CLIPS: [(&str, bool); 13] = [
    ("h264.mp4", true),
    ("h264-b.mp4", true),
    ("h264-b.mkv", true),
    ("h264-deep.mp4", false),
    ("fragments.mp4", true),
    ("hevc.mov", true),
    ("hevc.mkv", true),
    ("vp8.webm", true),
    ("vp9.webm", true),
    ("vp9.mp4", true),
    ("live.webm", true),
    ("av1.mp4", true),
    ("av1-deep.webm", false),
];

fn clip(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/videos/");
    std::fs::read(format!("{folder}{name}")).unwrap()
}

fn file(name: &str) -> Arc<VideoFile> {
    Arc::new(VideoFile::whole(&clip(name)))
}

fn poster(name: &str) -> Result<Poster, VideoError> {
    Video::poster(file(name), FIT)
}

/// Red, green and blue at a place in the picture, in parts of its size.
fn color(picture: &Picture, across: f32, down: f32) -> [u8; 3] {
    let x = (across * picture.width as f32) as usize;
    let y = (down * picture.height as f32) as usize;
    let at = (y * picture.width as usize + x) * 4;
    let [b, g, r, _] = picture.bgra[at..at + 4] else {
        panic!("no pixel at {x}, {y}");
    };
    [r, g, b]
}

fn near(name: &str, got: [u8; 3], wanted: [u8; 3]) {
    let close = (got.iter().zip(&wanted)).all(|(a, b)| a.abs_diff(*b) <= 12);
    assert!(close, "{name}: {got:?} instead of {wanted:?}");
}

/// Which picture of the clip it is.
fn number(picture: &Picture) -> f32 {
    let [r, ..] = color(picture, 5. / 6., 0.5);
    (f32::from(r) - 20.) / 7.
}

#[test]
fn the_first_picture_of_every_format() {
    for (name, _) in CLIPS {
        let poster = poster(name).unwrap_or_else(|why| panic!("{name}: {why:?}"));
        let picture = &poster.picture;
        assert_eq!((picture.width, picture.height), FIT, "{name}");
        assert_eq!(poster.size, FIT, "{name}");
        near(name, color(picture, 1. / 6., 0.25), [255, 0, 0]);
        near(name, color(picture, 0.5, 0.25), [0, 255, 0]);
        near(name, color(picture, 1. / 6., 0.75), [0, 0, 255]);
        near(name, color(picture, 0.5, 0.75), [255, 255, 255]);
        near(name, color(picture, 5. / 6., 0.5), [20, 20, 20]);
        let length = poster.length.map(|l| l.as_secs_f32());
        match name {
            // Neither says how long it is before all of it was read.
            "live.webm" | "fragments.mp4" => assert_eq!(length, None, "{name}"),
            _ => assert!((1.95..2.1).contains(&length.unwrap()), "{name}: {length:?}"),
        }
    }
}

#[test]
fn a_video_is_shown_the_way_the_camera_was_held() {
    let poster = poster("turned.mov").unwrap();
    assert_eq!(poster.size, (64, 96));
    let picture = &poster.picture;
    assert_eq!((picture.width, picture.height), (64, 96));
    // A quarter turn clockwise: what was below left is above left now.
    near("above left", color(picture, 0.25, 1. / 6.), [0, 0, 255]);
    near("above right", color(picture, 0.75, 1. / 6.), [255, 0, 0]);
    near("below left", color(picture, 0.25, 0.5), [255, 255, 255]);
    near("below right", color(picture, 0.75, 0.5), [0, 255, 0]);
}

/// HDR, as phones record it, has other colors and more light than a screen
/// without it shows; and what is below the picture is not part of it.
#[test]
fn hdr_is_shown_in_the_colors_of_the_screen() {
    let poster = poster("hevc-hdr.mov").unwrap();
    assert_eq!(poster.size, (96, 60));
    let picture = &poster.picture;
    assert_eq!((picture.width, picture.height), (96, 60));
    near("red", color(picture, 1. / 6., 0.25), [255, 0, 0]);
    near("green", color(picture, 0.5, 0.25), [0, 255, 0]);
    near("blue", color(picture, 1. / 6., 0.75), [0, 0, 240]);
    near("white", color(picture, 0.5, 0.75), [255, 255, 255]);
    let mut player = Player::new("hevc-hdr.mov");
    player.showing.seek_to(0.92);
    // Of 209, a little above the middle of the light there is.
    player.until("a lighter gray", |player| {
        let picture = player.picture.as_ref();
        picture.is_some_and(|p| color(p, 5. / 6., 0.5)[0].abs_diff(211) < 12)
    });
}

/// Edge case: a video that was cut has pictures from before its start in the
/// file. Neither its first picture nor what plays is one of those.
#[test]
fn what_was_cut_off_does_not_show() {
    let first = number(&poster("cut.mp4").unwrap().picture);
    assert!((first - 6.).abs() < 0.6, "{first}");
    let mut player = Player::new("cut.mp4");
    let mut seen = Vec::new();
    player.until("a picture", |player| {
        seen.extend(player.picture.as_ref().map(number));
        !seen.is_empty()
    });
    assert!((seen[0] - 6.).abs() < 0.6, "{seen:?}");
}

/// A picture is made no larger than it is, and no smaller than asked for.
#[test]
fn a_picture_shrinks_in_whole_steps() {
    for (fit, wanted) in [
        ((1000, 1000), (96, 64)),
        ((50, 33), (96, 64)),
        ((48, 32), (48, 32)),
        ((32, 21), (32, 22)),
        ((1, 1), (2, 1)),
    ] {
        let picture = Video::poster(file("h264.mp4"), fit).unwrap().picture;
        assert_eq!((picture.width, picture.height), wanted, "{fit:?}");
        if wanted.0 >= 32 {
            near("red", color(&picture, 1. / 6., 0.25), [255, 0, 0]);
            near("blue", color(&picture, 1. / 6., 0.75), [0, 0, 255]);
        }
    }
}

#[test]
fn another_format_is_not_supported() {
    assert_eq!(poster("mpeg4.mp4").unwrap_err(), VideoError::Unsupported);
    let text = Arc::new(VideoFile::whole(b"not a video, but long enough to look at"));
    let error = Video::poster(text, FIT).unwrap_err();
    assert_eq!(error, VideoError::Unsupported);
    let none = Arc::new(VideoFile::whole(b""));
    assert!(Video::poster(none, FIT).is_err());
}

/// Plays a clip by calling its output callback, as a device would.
struct Player {
    name: &'static str,
    showing: Showing,
    fill: Fill,
    /// The last picture it showed.
    picture: Option<Picture>,
}

impl Player {
    fn new(name: &'static str) -> Self {
        let showing = Showing::new(file(name), FIT).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let fill = showing.fill();
        Self {
            name,
            showing,
            fill,
            picture: None,
        }
    }

    /// The callback for `frames` that follow, once the sound for it is there.
    fn hear(&mut self, frames: usize) -> Vec<f32> {
        let mut heard = Vec::new();
        self.until("its sound", |player| {
            let mut out = vec![0.; (frames - heard.len() / 2).min(480) * 2];
            let before = player.showing.head().position();
            (player.fill)(&mut out, 2);
            let moved = player.showing.head().position() - before;
            let moved = (moved.as_secs_f64() * f64::from(OUT_RATE)).round() as usize;
            heard.extend(&out[..(moved * 2).min(out.len())]);
            heard.len() / 2 >= frames || !player.showing.head().is_playing()
        });
        heard
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let began = Instant::now();
        loop {
            self.picture = self.showing.take_picture().or(self.picture.take());
            if done(self) {
                return;
            }
            let name = self.name;
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "{name}: {what}, not {:?} at {:?}",
                self.picture.as_ref().map(number),
                self.showing.head().position()
            );
            owncord_testutil::nap(Duration::from_millis(1));
        }
    }

    /// Waits for picture `wanted`.
    fn sees(&mut self, wanted: f32) {
        self.until(&format!("picture {wanted}"), |player| {
            let picture = player.picture.as_ref();
            picture.is_some_and(|p| (number(p) - wanted).abs() < 0.6)
        });
    }
}

fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0., |most, s| most.max(s.abs()))
}

#[test]
fn every_format_plays_its_pictures_and_sound_together() {
    for (name, sounds) in CLIPS {
        let mut player = Player::new(name);
        let length = player.showing.length().as_secs_f32();
        assert!((1.95..2.1).contains(&length), "{name}: {length}");
        assert_eq!(player.showing.is_silent(), !sounds, "{name}");
        player.sees(0.);
        player.showing.head().play();
        // To the middle of the sixth picture, and on by five at a time.
        let quiet = player.hear(OUT_RATE as usize * 11 / 30);
        assert!(loudest(&quiet) < 0.05, "{name}: silent at first");
        player.sees(5.);
        player.hear(OUT_RATE as usize / 3);
        player.sees(10.);
        player.hear(OUT_RATE as usize / 5);
        // The tone starts in here, a tenth of a second on.
        let start = player.hear(OUT_RATE as usize / 5);
        if sounds {
            let first = start.iter().position(|s| s.abs() > 0.1).expect(name) / 2;
            let first = first as f32 / OUT_RATE as f32;
            assert!((0.08..0.13).contains(&first), "{name}: tone at {first}");
        } else {
            assert!(loudest(&start) == 0., "{name}");
        }
        player.sees(16.);
        player.hear(OUT_RATE as usize * 2);
        assert!(!player.showing.head().is_playing(), "{name}: at its end");
        player.sees(29.);
    }
}

#[test]
fn a_jump_shows_the_picture_of_its_place_while_paused() {
    for (name, sounds) in CLIPS {
        let mut player = Player::new(name);
        let length = player.showing.length().as_secs_f32();
        for picture in [22., 6., 28., 15., 0.] {
            // Half way through the time it is shown.
            player.showing.seek_to((picture + 0.5) / 15. / length);
            player.sees(picture);
        }
        player.showing.seek_to(0.75);
        player.showing.head().play();
        let sound = player.hear(OUT_RATE as usize / 10);
        assert_eq!(loudest(&sound) > 0.3, sounds, "{name}: the tone");
    }
}

/// Paused, the picture is made again when it is shown smaller; no other one
/// shows meanwhile.
#[test]
fn a_paused_picture_follows_the_size_it_is_shown_at() {
    let mut player = Player::new("h264.mp4");
    let length = player.showing.length().as_secs_f32();
    player.showing.seek_to(20.5 / 15. / length);
    player.sees(20.);
    let large = player.picture.as_ref().unwrap().width;
    player.showing.set_fit((48, 32));
    let mut seen = Vec::new();
    player.until("the smaller picture", |player| {
        let picture = player.picture.as_ref().unwrap();
        seen.push(number(picture));
        picture.width < large
    });
    let last = *seen.last().unwrap();
    assert!((last - 20.).abs() < 0.6, "{last}");
    assert!(seen.iter().all(|n| (n - 20.).abs() < 0.6), "{seen:?}");
}

/// Edge case: a jump to between two pictures that are far apart, or to where
/// only the sound is left: the last picture before it shows, and stays.
#[test]
fn a_jump_shows_the_last_picture_there_is() {
    let mut player = Player::new("slow.mp4");
    let length = player.showing.length().as_secs_f32();
    player.sees(0.);
    for picture in [6_u8, 4, 9, 1, 7] {
        // Late in the time it is shown.
        let at = (f32::from(picture) + 0.9) / 5.;
        player.showing.seek_to(at / length);
        player.sees(f32::from(picture) * 3.);
    }
    player.showing.seek_to(2.8 / length);
    player.sees(27.);
}

/// Edge case: playing on after the end starts over.
#[test]
fn it_plays_again_after_its_end() {
    let mut player = Player::new("h264-b.mp4");
    player.showing.head().play();
    player.hear(OUT_RATE as usize * 3);
    player.sees(29.);
    player.showing.head().play();
    player.hear(OUT_RATE as usize / 30);
    player.sees(0.);
}

/// Edge case: a file whose first element is as large as the file.
#[test]
fn what_says_nothing_is_not_read_whole() {
    let mut bytes = clip("vp9.webm");
    let nothing = 9 * 1024 * 1024_usize;
    let size = usize::from(bytes[4] & 0x7F);
    let mut head = vec![0xEC, 1];
    head.extend(&(nothing as u64).to_be_bytes()[1..]);
    head.resize(head.len() + nothing, 0);
    let whole = (size + head.len()) as u64 | 1 << 56;
    bytes.splice(5 + size..5 + size, head);
    bytes.splice(4..5, whole.to_be_bytes());
    let file = Arc::new(VideoFile::whole(&bytes));
    let error = Video::poster(file, FIT).unwrap_err();
    assert_eq!(error, VideoError::Unsupported);
}

/// A file cut short plays up to there; a damaged one does what it can, and
/// never takes the app with it.
#[test]
fn what_is_left_of_a_file_plays() {
    for name in ["h264-b.mp4", "vp9.webm", "h264-b.mkv", "fragments.mp4"] {
        let mut bytes = clip(name);
        bytes.truncate(bytes.len() * 2 / 3);
        let file = Arc::new(VideoFile::whole(&bytes));
        let showing = Showing::new(Arc::clone(&file), FIT);
        assert!(showing.is_ok(), "{name}: {showing:?}");
        assert!(Video::poster(file, FIT).is_ok(), "{name}");
    }
}

#[test]
fn damaged_files_end_in_time() {
    let mut random = fastrand::Rng::with_seed(7);
    let began = Instant::now();
    let runs = std::env::var("OWNCORD_VIDEO_DAMAGE").map_or(20, |n| n.parse().unwrap());
    for (name, _) in CLIPS {
        let good = clip(name);
        for run in 0..runs {
            let mut bytes = good.clone();
            for _ in 0..random.usize(1..12) {
                let at = random.usize(..bytes.len());
                bytes[at] = random.u8(..);
            }
            // The boxes and tables at the start and the end more often.
            for _ in 0..random.usize(..4) {
                let head = random.usize(..bytes.len().min(1500));
                let at = if random.bool() {
                    head
                } else {
                    bytes.len() - 1 - head
                };
                bytes[at] = [0, 1, 0x7F, 0x80, 0xFF][random.usize(..5)];
            }
            let one = Instant::now();
            let file = Arc::new(VideoFile::whole(&bytes));
            let _ = Video::poster(Arc::clone(&file), FIT);
            if let Ok(showing) = Showing::new(file, FIT) {
                showing.seek_to(0.9);
                let mut out = [0.; 960];
                let mut fill = showing.fill();
                for _ in 0..4 {
                    fill(&mut out, 2);
                }
            }
            let took = one.elapsed();
            if took > Duration::from_secs(4) {
                std::fs::write(std::env::temp_dir().join("oc-video-slow"), &bytes).unwrap();
                panic!("{name}, run {run}: {took:?}");
            }
        }
    }
    assert!(began.elapsed() < Duration::from_secs(600));
}
