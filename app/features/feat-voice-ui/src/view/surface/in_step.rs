//! All surfaces take their new pictures in the same steps. Each camera sends
//! at a moment of its own, and every picture that is taken draws the window
//! again: nine cameras would draw it 120 times a second on a fast monitor,
//! for 30 new pictures each.

use std::time::{Duration, Instant};

use gpui::{App, BorrowAppContext as _, Global};

/// The least time between two steps. A little under 1/60 s, so a share of 60
/// pictures a second loses none.
const STEP: Duration = Duration::from_millis(15);

/// When the last step was, or will be when surfaces already wait for it.
#[derive(Default)]
struct LastStep(Option<Instant>);

impl Global for LastStep {}

/// How long a surface with a new picture waits before it takes it. The first
/// one after a pause does not wait, and all that come within a step of it wait
/// for the same moment.
pub(super) fn wait(cx: &mut App) -> Duration {
    let now = cx.background_executor().now();
    cx.default_global::<LastStep>();
    cx.update_global(|last: &mut LastStep, _| {
        let next = match last.0 {
            Some(at) if at > now => at,
            Some(at) if now - at < STEP => at + STEP,
            _ => now,
        };
        last.0 = Some(next);
        next - now
    })
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[gpui::test]
    fn pictures_within_a_step_are_taken_together(cx: &mut TestAppContext) {
        let wait_now = || cx.update(wait);
        assert_eq!(wait_now(), Duration::ZERO, "the first one");
        assert_eq!(wait_now(), STEP, "the step after it");
        assert_eq!(wait_now(), STEP, "the same step");

        cx.executor().advance_clock(4 * MS);
        assert_eq!(cx.update(wait), STEP - 4 * MS, "still the same step");

        cx.executor().advance_clock(STEP - 4 * MS);
        assert_eq!(cx.update(wait), STEP, "that one has begun");

        cx.executor().advance_clock(100 * MS);
        assert_eq!(cx.update(wait), Duration::ZERO, "after a pause");
    }
}
