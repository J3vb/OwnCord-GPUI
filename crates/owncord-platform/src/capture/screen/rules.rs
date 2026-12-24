//! The sizes, levels and second chances of a share.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::{ScreenProblem, Size};

/// H.264 encoders on graphics cards stop at about this width and height.
const LARGEST: Size = Size {
    width: 3840,
    height: 2160,
};

/// The size `source` is sent at: made smaller until it has no more pixels
/// than `max`, never larger, in the same shape, with even sides. Counting
/// pixels and not sides keeps a very wide or an upright screen sharp (D-295).
pub(super) fn fit(source: Size, max: Size) -> Size {
    let sides = |size: Size| (u64::from(size.width), u64::from(size.height));
    let (w, h) = sides(source);
    let (most_w, most_h) = sides(LARGEST);
    let pixels = most_w.min(max.width.into()) * most_h.min(max.height.into());
    // One side, from the other one and the most of each.
    let side = |side: u64, most: u64, other: u64, most_other: u64| {
        let other = other.max(1);
        let side = side
            .min((pixels * side / other).isqrt())
            .min(most)
            .min(most_other * side / other);
        u32::try_from((side & !1).max(2)).unwrap_or(2)
    };
    Size {
        width: side(w, most_w, h, most_h),
        height: side(h, most_h, w, most_w),
    }
}

/// How often a picture of `from` is halved for a small one, and its size
/// then: the smallest that needs not be made larger to fit a box of
/// `at_least`.
pub(super) fn halvings(from: Size, at_least: Size) -> (u32, Size) {
    let part = |times: u32| Size {
        width: (from.width >> times).max(1),
        height: (from.height >> times).max(1),
    };
    let covers = |size: Size| size.width >= at_least.width || size.height >= at_least.height;
    let times = (1..16).take_while(|times| covers(part(*times))).count();
    let times = u32::try_from(times).unwrap_or(0);
    (times, part(times))
}

/// The H.264 level (its number times 10) a stream needs, from annex A of
/// the standard: macroblocks a second, macroblocks a picture, and the bit rate
/// for High profile.
pub(super) fn level(size: Size, fps: u32, bitrate: u32) -> u32 {
    const TABLE: [(u32, u64, u64, u64); 7] = [
        (31, 108_000, 3_600, 17_500_000),
        (32, 216_000, 5_120, 25_000_000),
        (40, 245_760, 8_192, 25_000_000),
        (41, 245_760, 8_192, 62_500_000),
        (42, 522_240, 8_704, 62_500_000),
        (50, 589_824, 22_080, 168_750_000),
        (51, 983_040, 36_864, 300_000_000),
    ];
    let blocks = u64::from(size.width.div_ceil(16)) * u64::from(size.height.div_ceil(16));
    TABLE
        .iter()
        .find(|(_, rate, picture, bits)| {
            blocks * u64::from(fps) <= *rate && blocks <= *picture && u64::from(bitrate) <= *bits
        })
        .map_or(52, |(level, ..)| *level)
}

/// How long a source keeps a new size before the video follows it.
const SETTLED: Duration = Duration::from_millis(500);
/// The least time between two sizes, since each needs a new encoder.
const APART: Duration = Duration::from_secs(2);

/// The size sent while the size of the source changes. Until it settles the
/// picture is fitted into the old one.
#[derive(Debug)]
pub(super) struct Sizes {
    max: Size,
    now: Option<(Size, Instant)>,
    /// A size waited for, and since when.
    next: Option<(Size, Instant)>,
}

impl Sizes {
    pub(super) fn new(max: Size) -> Self {
        Self {
            max,
            now: None,
            next: None,
        }
    }

    /// A box the caller chose applies at once.
    pub(super) fn set_max(&mut self, max: Size) {
        if self.max != max {
            self.max = max;
            self.now = None;
            self.next = None;
        }
    }

    pub(super) fn of(&mut self, source: Size, now: Instant) -> Size {
        let want = fit(source, self.max);
        let Some((size, since)) = self.now else {
            self.now = Some((want, now));
            return want;
        };
        if want == size {
            self.next = None;
            return size;
        }
        let asked = match self.next {
            Some((next, asked)) if next == want => asked,
            _ => now,
        };
        self.next = Some((want, asked));
        if now.duration_since(asked) < SETTLED || now.duration_since(since) < APART {
            return size;
        }
        self.now = Some((want, now));
        self.next = None;
        want
    }
}

/// Where a picture goes in the one that is sent: as large as fits, in the
/// middle. Left, top, right, bottom.
pub(super) fn placed(content: Size, out: Size) -> [i32; 4] {
    let inner = if u64::from(content.width) * u64::from(out.height)
        >= u64::from(content.height) * u64::from(out.width)
    {
        let height =
            u64::from(content.height) * u64::from(out.width) / u64::from(content.width.max(1));
        (out.width, u32::try_from(height).unwrap_or(out.height))
    } else {
        let width =
            u64::from(content.width) * u64::from(out.height) / u64::from(content.height.max(1));
        (u32::try_from(width).unwrap_or(out.width), out.height)
    };
    // Rounding to even sides leaves up to two pixels, and as many times more on
    // the long side as it is longer: fill them.
    let short = out.width.min(out.height).max(1);
    let snug = |inner: u32, whole: u32| {
        if whole - inner.min(whole) <= whole.div_ceil(short).saturating_mul(2) {
            whole
        } else {
            inner
        }
    };
    let (width, height) = (snug(inner.0, out.width), snug(inner.1, out.height));
    // Colour has half the resolution, so the edges are even.
    let left = ((out.width - width.min(out.width)) / 2) & !1;
    let top = ((out.height - height.min(out.height)) / 2) & !1;
    [left, top, left + width, top + height].map(|v| i32::try_from(v).unwrap_or(i32::MAX))
}

/// Whether two areas have a part in common: left, top, right, bottom.
pub(super) fn meet(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Failures count for this long.
const REMEMBERED: Duration = Duration::from_secs(60);

/// How often a share is started again after a failure.
#[derive(Debug, Default)]
pub(super) struct Tries(VecDeque<(Instant, ScreenProblem)>);

impl Tries {
    /// Notes a failure and says whether to go on: a capture gets two more
    /// chances within a minute, an encoder one.
    pub(super) fn again(&mut self, problem: ScreenProblem, now: Instant) -> bool {
        self.0
            .retain(|(at, _)| now.duration_since(*at) < REMEMBERED);
        self.0.push_back((now, problem));
        let encoder = |p: ScreenProblem| p == ScreenProblem::NoEncoder;
        let encoders = self.0.iter().filter(|(_, p)| encoder(*p)).count();
        self.0.len() < 3 && encoders < 2
    }
}

/// Windows takes the pictures of Desktop Duplication away when a game changes
/// the screen's mode, and gives them back after that.
const BACK_WITHIN: Duration = Duration::from_secs(5);

/// A screen that Windows took away: since when it is refused for no reason
/// that the user can end.
#[derive(Debug)]
pub(super) struct Refused(Instant);

impl Refused {
    pub(super) fn new(now: Instant) -> Self {
        Self(now)
    }

    /// Whether to ask for it again. A lock screen, or a question for more
    /// rights, keeps it for as long as the user likes.
    pub(super) fn again(&mut self, locked: bool, now: Instant) -> bool {
        if locked {
            self.0 = now;
        }
        now.duration_since(self.0) <= BACK_WITHIN
    }
}

/// Why a screen cannot be shared when Windows Graphics Capture says `capture`
/// and Desktop Duplication `duplication`. That one counts when it `worked`
/// before: the screen can be captured, only not now.
pub(super) fn reason(
    capture: ScreenProblem,
    duplication: ScreenProblem,
    worked: bool,
) -> ScreenProblem {
    if worked { duplication } else { capture }
}

/// How often a shared window is looked at.
pub(super) const LOOK: Duration = Duration::from_secs(1);
/// A window hidden for so long counts as closed: apps that go on in the tray
/// hide theirs instead of closing it. Some hide it for a moment.
const HIDDEN: Duration = Duration::from_secs(3);

/// Since when a shared window is hidden.
#[derive(Debug, Default)]
pub(super) struct Hidden(Option<Instant>);

impl Hidden {
    /// Notes whether it is hidden now, and says whether it counts as closed.
    pub(super) fn gone(&mut self, hidden: bool, now: Instant) -> bool {
        if !hidden {
            self.0 = None;
            return false;
        }
        now.duration_since(*self.0.get_or_insert(now)) >= HIDDEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size { width, height }
    }

    const FULL_HD: Size = Size {
        width: 1920,
        height: 1080,
    };

    #[test]
    fn a_preview_is_halved_while_it_fills_its_place() {
        let of = |width, height| Size { width, height };
        let place = of(320, 200);
        assert_eq!(halvings(of(3840, 2160), place), (3, of(480, 270)));
        assert_eq!(halvings(of(640, 400), place), (1, of(320, 200)));
        assert_eq!(halvings(of(300, 100), place), (0, of(300, 100)));
        // A tall window is as high as its place.
        assert_eq!(halvings(of(200, 1600), place), (3, of(25, 200)));
        assert_eq!(halvings(of(0, 0), place), (0, of(1, 1)));
    }

    #[test]
    fn a_source_is_made_smaller_never_larger() {
        for (source, max, want) in [
            (size(1280, 720), FULL_HD, size(1280, 720)),
            (size(2560, 1440), FULL_HD, FULL_HD),
            (size(5120, 1440), size(7680, 4320), size(3840, 1080)),
            (size(5120, 1440), FULL_HD, size(2714, 762)),
            (size(3440, 1440), FULL_HD, size(2224, 930)),
            (size(1080, 1920), FULL_HD, size(1080, 1920)),
            (size(1440, 2560), FULL_HD, size(1080, 1920)),
            (size(1920, 1200), FULL_HD, size(1820, 1138)),
            (size(1080, 5120), size(3840, 2160), size(454, 2160)),
            (size(1921, 1081), size(3840, 2160), FULL_HD),
            (size(1, 1), FULL_HD, size(2, 2)),
            (size(0, 0), FULL_HD, size(2, 2)),
            (size(u32::MAX, 2), FULL_HD, size(3840, 2)),
            (size(2, u32::MAX), FULL_HD, size(2, 2160)),
        ] {
            assert_eq!(fit(source, max), want, "{source:?} in {max:?}");
        }
    }

    #[test]
    fn the_level_covers_the_picture() {
        assert_eq!(level(size(1280, 720), 30, 3_000_000), 31);
        assert_eq!(level(FULL_HD, 30, 6_000_000), 40);
        assert_eq!(level(FULL_HD, 30, 40_000_000), 41);
        assert_eq!(level(FULL_HD, 60, 9_000_000), 42);
        assert_eq!(level(size(3840, 1080), 60, 15_000_000), 51);
        assert_eq!(level(size(3840, 2160), 60, 20_000_000), 52);
    }

    #[test]
    fn a_window_being_dragged_changes_the_video_once() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut sizes = Sizes::new(FULL_HD);
        let first = size(800, 600);
        assert_eq!(sizes.of(first, at(0)), first);
        // Three seconds of dragging, a new size every 100 ms.
        for step in 1..=30 {
            assert_eq!(
                sizes.of(size(800 + step * 10, 600), at(u64::from(step) * 100)),
                first
            );
        }
        let last = size(1100, 600);
        assert_eq!(sizes.of(last, at(3_400)), first);
        assert_eq!(sizes.of(last, at(3_500)), last);
        // The next one waits two seconds, also when it settled before.
        assert_eq!(sizes.of(first, at(3_600)), last);
        assert_eq!(sizes.of(first, at(5_400)), last);
        assert_eq!(sizes.of(first, at(5_500)), first);
        // Back to the old size in between: nothing to wait for.
        assert_eq!(sizes.of(last, at(8_000)), first);
        assert_eq!(sizes.of(first, at(8_400)), first);
        assert_eq!(sizes.of(last, at(8_600)), first);
        // A new box counts at once.
        sizes.set_max(size(400, 300));
        assert_eq!(sizes.of(first, at(8_700)), size(400, 300));
    }

    #[test]
    fn another_shape_gets_bars() {
        assert_eq!(placed(size(2560, 1440), FULL_HD), [0, 0, 1920, 1080]);
        assert_eq!(placed(size(1921, 1081), FULL_HD), [0, 0, 1920, 1080]);
        assert_eq!(placed(size(1080, 1080), FULL_HD), [420, 0, 1500, 1080]);
        assert_eq!(placed(size(3840, 1080), FULL_HD), [0, 270, 1920, 810]);
        assert_eq!(placed(size(0, 0), size(2, 2)), [0, 0, 2, 2]);
        // A picture made smaller has none, whatever its shape.
        for source in [size(5120, 1440), size(3440, 1440), size(1440, 5120)] {
            let out = fit(source, FULL_HD);
            let whole = [out.width, out.height].map(|side| i32::try_from(side).unwrap());
            assert_eq!(
                placed(source, out),
                [0, 0, whole[0], whole[1]],
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_locked_screen_is_waited_for_and_another_refusal_is_not() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut refused = Refused::new(at(0));
        assert!(refused.again(false, at(4)));
        assert!(!refused.again(false, at(6)));
        let mut refused = Refused::new(at(0));
        for s in 1..=600 {
            assert!(refused.again(true, at(s)));
        }
        // Unlocked: Windows may need a moment again.
        assert!(refused.again(false, at(604)));
        assert!(!refused.again(false, at(606)));
    }

    #[test]
    fn a_screen_that_was_captured_does_not_become_impossible() {
        use ScreenProblem::{Failed, Unsupported};
        assert_eq!(reason(Unsupported, Failed, false), Unsupported);
        assert_eq!(reason(Unsupported, Failed, true), Failed);
    }

    #[test]
    fn a_window_that_stays_hidden_counts_as_closed() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut hidden = Hidden::default();
        assert!(!hidden.gone(false, at(0)));
        assert!(!hidden.gone(true, at(5)));
        assert!(!hidden.gone(true, at(7)));
        // It came back in between.
        assert!(!hidden.gone(false, at(8)));
        assert!(!hidden.gone(true, at(9)));
        assert!(!hidden.gone(true, at(11)));
        assert!(hidden.gone(true, at(12)));
    }

    #[test]
    fn a_capture_gets_three_chances_and_an_encoder_two() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut tries = Tries::default();
        assert!(tries.again(ScreenProblem::Failed, at(0)));
        assert!(tries.again(ScreenProblem::Failed, at(1)));
        assert!(!tries.again(ScreenProblem::Failed, at(2)));
        assert!(tries.again(ScreenProblem::Failed, at(61)), "a minute later");
        let mut tries = Tries::default();
        assert!(tries.again(ScreenProblem::NoEncoder, at(0)));
        assert!(!tries.again(ScreenProblem::NoEncoder, at(5)));
    }
}
