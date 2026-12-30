//! The thread of a video that plays, step by step.

use super::*;

/// Edge case: a file whose every picture is shown before the ones that
/// were decoded.
#[test]
fn only_so_many_pictures_wait() {
    let picture = Picture {
        width: 1,
        height: 1,
        bgra: vec![0; 4],
    };
    let (mut held, mut other) = (Held::default(), Held::default());
    for time in (0..100).rev() {
        held.add(time, picture.clone());
        held.until(i64::MIN).for_each(drop);
        other.add(time, picture.clone());
        other.first_until(i64::MIN);
        assert!(held.0.len() <= REORDER && other.0.len() <= REORDER);
    }
    assert_eq!(held.until(i64::MAX).count(), REORDER);
}

/// Made again for another size, a paused picture takes the place of the old
/// one only: none of those before it, decoded on the way there, shows.
#[test]
fn no_earlier_picture_shows_when_the_size_changes() {
    let file = include_bytes!("../../../tests/fixtures/videos/h264.mp4");
    let video = Arc::new(Video::read(Arc::new(VideoFile::whole(file)), true).unwrap());
    let sound = VideoSound::open(&video).unwrap();
    let head = Playhead::over(long::Source::frames(&sound), long::Source::rate(&sound));
    // Just after the picture before the one that is due.
    head.seek_to(25.1 / 15. / sound.length().as_secs_f32());
    let screen = Screen::new(head, (96, 64));
    let at = screen.at();
    let mut thread = Projector::new(video, &screen).unwrap();
    let due = |thread: &mut Projector<'_>| loop {
        thread.decode(at).unwrap();
        let queue = &screen.reel().queue;
        if queue.back().is_some_and(|(time, _)| *time > at) {
            return queue.iter().filter(|(time, _)| *time <= at).count();
        }
    };
    thread.jump(at).unwrap();
    assert!(due(&mut thread) > 1);
    screen.turn(at, |_| false);
    screen.set_fit((48, 32));
    thread.refit(at).unwrap();
    assert_eq!(due(&mut thread), 1);
}

/// Edge case: a video without an index. A jump ahead starts decoding again
/// near its place; what is only late goes on.
#[test]
fn a_jump_ahead_needs_no_index() {
    let file = include_bytes!("../../../tests/fixtures/videos/live.webm");
    let video = Arc::new(Video::read(Arc::new(VideoFile::whole(file)), true).unwrap());
    let sound = VideoSound::open(&video).unwrap();
    let head = Playhead::over(long::Source::frames(&sound), long::Source::rate(&sound));
    let screen = Screen::new(head, (96, 64));
    let mut thread = Projector::new(video, &screen).unwrap();
    thread.decode(0).unwrap();
    let at = 1_900_000_000;
    assert!(thread.is_elsewhere(at));
    screen.reel().at = at;
    assert!(!thread.is_elsewhere(at));
}
