use std::collections::VecDeque;

use super::*;

const FULL_HD: Size = Size {
    width: 1920,
    height: 1080,
};
const HD: Size = Size {
    width: 1280,
    height: 720,
};
const QHD: Size = Size {
    width: 960,
    height: 540,
};
const NO_LIMIT: Size = Size {
    width: u32::MAX,
    height: u32::MAX,
};

fn wanted(mode: ShareMode, max: Size, fps: u32, bitrate: u32) -> Wanted {
    Wanted {
        mode,
        shape: Shape { max, fps, bitrate },
        most: bitrate,
    }
}

const TICK: Duration = Duration::from_millis(16);

/// An encoder that answers late, with several pictures under way, as the
/// ones on graphics cards do.
struct Encoder {
    control: Control,
    now: Instant,
    start: Instant,
    shape: Shape,
    /// The size of what is shared.
    source: Size,
    /// How many bits it makes of a hundred asked for.
    makes: u64,
    /// It has room for this many of a hundred pictures.
    takes: u64,
    /// Ticks from a picture that goes in to its video.
    late: usize,
    /// The pictures under way: whether each is a keyframe.
    under_way: VecDeque<bool>,
    ask_key: bool,
    due: Duration,
    count: u64,
    skipped: u64,
    answers: bool,
    fits: Option<u64>,
    /// What it was told, and when, in milliseconds.
    shapes: Vec<(u64, Shape)>,
    asked_keys: Vec<u64>,
    keys: Vec<u64>,
}

impl Encoder {
    fn new(wanted: Wanted) -> Self {
        let now = Instant::now();
        Self {
            control: Control::new(wanted, now),
            now,
            start: now,
            shape: wanted.shape,
            source: Size {
                width: 3840,
                height: 2160,
            },
            makes: 100,
            takes: 100,
            late: 3,
            under_way: VecDeque::new(),
            ask_key: false,
            due: Duration::ZERO,
            count: 0,
            skipped: 0,
            answers: true,
            fits: None,
            shapes: Vec::new(),
            asked_keys: Vec::new(),
            keys: Vec::new(),
        }
    }

    fn ms(&self) -> u64 {
        u64::try_from((self.now - self.start).as_millis()).unwrap()
    }

    fn size(&self) -> Size {
        let (max, own) = (self.shape.max, self.source);
        if pixels(max) < pixels(own) { max } else { own }
    }

    fn tick(&mut self, keyframe: bool) {
        self.now += TICK;
        let asks = Asks {
            keyframe,
            bitrate: self.fits,
        };
        let orders = self.control.next(asks, self.now);
        if let Some(shape) = orders.shape {
            self.shape = shape;
            self.shapes.push((self.ms(), shape));
        }
        if orders.keyframe {
            self.ask_key = true;
            self.asked_keys.push(self.ms());
        }
        let Some(left) = self.due.checked_sub(TICK) else {
            self.due = (self.due + Duration::from_secs(1) / self.shape.fps).saturating_sub(TICK);
            return self.picture();
        };
        self.due = left;
    }

    fn picture(&mut self) {
        self.count += 1;
        if self.count % 100 >= self.takes {
            self.skipped += 1;
            return;
        }
        self.under_way.push_back(std::mem::take(&mut self.ask_key));
        if self.answers && self.under_way.len() > self.late {
            let key = self.under_way.pop_front().unwrap();
            if key {
                self.keys.push(self.ms());
            }
            let bits = u64::from(self.shape.bitrate / self.shape.fps) * self.makes / 100;
            let bytes = usize::try_from(bits / 8).unwrap();
            let size = self.size();
            self.control.sent(bytes, key, size, self.skipped);
        }
    }

    fn run(&mut self, seconds: u64) {
        let until = self.now + Duration::from_secs(seconds);
        while self.now < until {
            self.tick(false);
        }
    }

    /// The sizes and rates of pictures so far, each once.
    fn steps(&self) -> Vec<(Size, u32)> {
        let mut steps: Vec<_> = self.shapes.iter().map(|(_, s)| (s.max, s.fps)).collect();
        steps.dedup();
        steps
    }
}

#[test]
fn the_rate_is_the_lowest_of_the_three_and_rises_slowly() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, HD, 60, 4_500_000));
    e.run(1);
    assert_eq!(e.shape.bitrate, 4_500_000, "nobody said what fits");
    e.fits = Some(3_000_000);
    e.tick(false);
    assert_eq!(e.shape.bitrate, 3_000_000, "down at once");
    e.fits = Some(3_200_000);
    e.run(3);
    assert_eq!(e.shape.bitrate, 3_000_000, "not worth a change");
    let before = e.shapes.len();
    for more in 1..=100 {
        e.fits = Some(3_200_000 + more * 20_000);
        e.tick(false);
    }
    let rises = &e.shapes[before..];
    assert!(rises.len() <= 2, "one a second: {rises:?}");
    e.fits = Some(90_000_000);
    e.run(3);
    assert_eq!(e.shape.bitrate, 4_500_000, "never more than the quality's");
    // The server's limit.
    let capped = Wanted {
        most: 2_000_000,
        ..e.control.wanted
    };
    let now = e.now;
    e.control.want(capped, now);
    e.tick(false);
    assert_eq!(e.shape.bitrate, 2_000_000);
    assert_eq!(e.steps(), [(HD, 60)]);
}

#[test]
fn a_small_window_gets_less_and_a_large_quality_never() {
    use ShareMode::Detail;
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 30, 3_000_000));
    e.source = QHD;
    e.run(3);
    assert_eq!(e.shape.bitrate, 750_000);
    let mut e = Encoder::new(wanted(Detail, NO_LIMIT, 30, 5_500_000));
    e.source = FULL_HD;
    e.run(3);
    assert_eq!(e.shape.bitrate, 5_500_000);
}

/// Text stays readable the longest with fewer pictures, movement with smaller
/// ones.
#[test]
fn too_little_bandwidth_steps_down_as_the_mode_says() {
    use ShareMode::{Detail, Motion};
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 60, 4_050_000));
    e.fits = Some(20_000);
    e.run(4);
    assert_eq!(e.steps(), [(FULL_HD, 60)], "the estimate still climbs");
    assert_eq!(e.control.held(), None);
    e.run(30);
    let down = [
        (FULL_HD, 60),
        (FULL_HD, 30),
        (FULL_HD, 15),
        (FULL_HD, 5),
        (HD, 5),
        (QHD, 5),
    ];
    assert_eq!(e.steps(), down);
    assert_eq!(e.shape.bitrate, LEAST);
    assert_eq!(e.control.held(), Some(Held::Upload));

    let mut e = Encoder::new(wanted(Motion, NO_LIMIT, 60, 15_000_000));
    e.fits = Some(20_000);
    e.run(34);
    let down = [
        (NO_LIMIT, 60),
        (FULL_HD, 60),
        (HD, 60),
        (QHD, 60),
        (QHD, 30),
        (QHD, 15),
    ];
    assert_eq!(e.steps(), down);
}

/// It stops where the picture is worth looking at, and one that is small
/// already does not step to its own size.
#[test]
fn it_steps_down_no_further_than_needed() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, FULL_HD, 60, 9_000_000));
    e.fits = Some(1_500_000);
    e.run(60);
    assert_eq!(e.steps(), [(FULL_HD, 60), (HD, 60)]);
    let mut e = Encoder::new(wanted(Motion, NO_LIMIT, 60, 15_000_000));
    e.source = HD;
    e.fits = Some(700_000);
    e.run(60);
    assert_eq!(e.steps(), [(NO_LIMIT, 60), (QHD, 60)]);
}

#[test]
fn a_step_up_needs_room_that_lasts_and_waits_longer_after_one_that_failed() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, HD, 60, 4_500_000));
    e.fits = Some(700_000);
    e.run(10);
    assert_eq!(e.steps(), [(HD, 60), (QHD, 60)]);
    // Room, but not for long enough.
    e.fits = Some(4_000_000);
    e.run(9);
    e.fits = Some(700_000);
    e.run(1);
    e.fits = Some(4_000_000);
    e.run(9);
    assert_eq!(e.steps().len(), 2);
    e.run(2);
    assert_eq!(e.steps().last(), Some(&(HD, 60)));
    assert_eq!(e.control.held(), None);

    // It does not hold, again and again.
    let mut waits = Vec::new();
    for _ in 0..7 {
        e.fits = Some(700_000);
        while e.shape.max == HD {
            e.tick(false);
        }
        let down = e.now;
        e.fits = Some(4_000_000);
        while e.shape.max == QHD {
            e.tick(false);
        }
        waits.push((e.now - down).as_secs());
    }
    assert_eq!(waits, [20, 40, 80, 160, 300, 300, 300]);
    // This one did.
    e.run(301);
    e.fits = Some(700_000);
    e.run(3);
    e.fits = Some(4_000_000);
    e.run(11);
    assert_eq!(e.shape.max, HD);
}

#[test]
fn a_connection_that_is_back_brings_the_picture_back_soon() {
    let mut e = Encoder::new(wanted(ShareMode::Motion, FULL_HD, 60, 9_000_000));
    e.run(6);
    let whole = e.steps();
    e.fits = Some(150_000);
    e.run(10);
    assert_eq!(e.steps().last(), Some(&(QHD, 15)));
    let back = e.now;
    e.fits = Some(9_000_000);
    let mut waits = Vec::new();
    while e.control.held().is_some() {
        let steps = e.steps().len();
        while e.steps().len() == steps {
            e.tick(false);
        }
        waits.push((e.now - back).as_secs());
    }
    assert_eq!(waits, [10, 13, 16, 19]);
    assert_eq!(e.steps().last(), whole.last());
}

#[test]
fn a_second_drop_costs_one_longer_wait_however_deep_it_goes() {
    let mut e = Encoder::new(wanted(ShareMode::Motion, FULL_HD, 60, 9_000_000));
    e.run(6);
    let mut whole_after = Vec::new();
    for _ in 0..3 {
        e.fits = Some(150_000);
        e.run(12);
        assert_eq!(e.steps().last(), Some(&(QHD, 15)));
        let back = e.now;
        e.fits = Some(9_000_000);
        while e.control.held().is_some() {
            e.tick(false);
        }
        whole_after.push((e.now - back).as_secs());
        e.run(5);
    }
    assert_eq!(whole_after, [19, 29, 49]);
}

#[test]
fn a_call_that_takes_the_pictures_anew_gets_time_and_a_keyframe_at_once() {
    let mut e = Encoder::new(wanted(ShareMode::Motion, FULL_HD, 60, 9_000_000));
    e.run(6);
    // Three keyframes make the next one wait.
    for _ in 0..3 {
        e.tick(true);
        e.run(1);
    }
    let before = e.steps();
    e.control.begin_again(e.now);
    e.tick(true);
    assert_eq!(e.asked_keys.last(), Some(&e.ms()));
    // The new connection's estimate starts low.
    e.fits = Some(150_000);
    e.run(4);
    e.fits = Some(9_000_000);
    e.run(4);
    assert_eq!(e.steps(), before);
}

#[test]
fn an_encoder_that_makes_too_much_counts_as_too_little_bandwidth() {
    use ShareMode::Detail;
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 30, 3_000_000));
    e.makes = 110;
    e.run(20);
    assert_eq!(e.steps(), [(FULL_HD, 30)], "a little is not");
    // Pictures too hard for the rate; fewer of them are not.
    e.makes = 125;
    let from = e.now;
    while e.shape.fps == 30 {
        e.tick(false);
    }
    assert!(e.now - from < Duration::from_secs(5));
    e.makes = 100;
    e.run(5);
    assert_eq!(e.steps(), [(FULL_HD, 30), (FULL_HD, 15)]);
}

#[test]
fn a_card_that_is_too_slow_steps_down_and_says_so() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, FULL_HD, 60, 9_000_000));
    e.takes = 70;
    e.run(20);
    assert_eq!(e.steps(), [(FULL_HD, 60)], "a third may be left out");
    e.takes = 50;
    e.run(5);
    assert_eq!(e.steps()[1], (HD, 60));
    assert_eq!(e.control.held(), Some(Held::Card));
}

#[test]
fn another_quality_starts_at_the_top_and_a_limit_alone_does_not() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, FULL_HD, 60, 9_000_000));
    e.fits = Some(1_500_000);
    e.run(10);
    assert_eq!(e.steps().last(), Some(&(HD, 60)));
    let limit = Wanted {
        most: 8_000_000,
        ..e.control.wanted
    };
    let now = e.now;
    e.control.want(limit, now);
    e.run(1);
    assert_eq!(e.steps().last(), Some(&(HD, 60)));
    let now = e.now;
    e.control.want(wanted(Motion, FULL_HD, 30, 6_000_000), now);
    e.run(1);
    assert_eq!(e.steps().last(), Some(&(FULL_HD, 30)));
}

/// Two pictures a second say nothing about the connection.
#[test]
fn nothing_steps_while_nobody_watches() {
    use ShareMode::Motion;
    let mut e = Encoder::new(wanted(Motion, HD, 60, 4_500_000));
    let now = e.now;
    e.control.rest(true, now);
    e.fits = Some(50_000);
    e.run(30);
    let now = e.now;
    e.control.rest(false, now);
    e.fits = Some(4_000_000);
    e.run(4);
    assert_eq!(e.steps(), [(HD, 60)]);
}

#[test]
fn keyframes_come_at_once_and_then_further_apart() {
    use ShareMode::Detail;
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 60, 3_000_000));
    e.run(1);
    e.tick(true);
    assert_eq!(e.asked_keys, [e.ms()], "the first at once");
    // One bad connection asks all the time.
    let from = e.ms();
    for _ in 0..600 {
        e.tick(true);
    }
    let gaps: Vec<_> = e.asked_keys.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        gaps[..2].iter().all(|gap| (500..600).contains(gap)),
        "{gaps:?}"
    );
    assert!(
        gaps[2..].iter().all(|gap| (2_000..2_100).contains(gap)),
        "{gaps:?}"
    );
    assert!(e.ms() - from > 9_000);
}

/// The encoder has pictures under way when somebody asks: those that come out
/// first are no keyframes, and the ask stays open until one is.
#[test]
fn an_ask_is_done_when_a_keyframe_comes_out() {
    use ShareMode::Detail;
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 30, 3_000_000));
    e.late = 8;
    e.run(1);
    e.tick(true);
    e.run(5);
    assert_eq!((e.asked_keys.len(), e.keys.len()), (1, 1));
    assert!(e.keys[0] > e.asked_keys[0] + 200);
    // The next one is for somebody else.
    e.tick(true);
    e.run(5);
    assert_eq!((e.asked_keys.len(), e.keys.len()), (2, 2));
}

#[test]
fn a_keyframe_that_never_comes_is_asked_for_again() {
    use ShareMode::Detail;
    let mut e = Encoder::new(wanted(Detail, FULL_HD, 30, 3_000_000));
    e.answers = false;
    e.run(1);
    e.tick(true);
    e.run(3);
    let gaps: Vec<_> = e.asked_keys.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        gaps.len() >= 2 && gaps.iter().all(|gap| *gap >= 1_000),
        "{gaps:?}"
    );
    e.answers = true;
    e.run(3);
    let done = e.asked_keys.len();
    e.run(10);
    assert_eq!(e.asked_keys.len(), done);
}
