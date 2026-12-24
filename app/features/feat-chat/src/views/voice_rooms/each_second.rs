//! The second on which every time that counts up on a call changes: the one
//! on a voice channel's row, in the voice panel and in a direct call.

use std::time::Duration;

use gpui::{Context, Task};

/// Milliseconds since the last full second.
fn past(now: i64) -> u64 {
    now.rem_euclid(1000).unsigned_abs()
}

/// Draws the view again on the next full second after `now`: the same one for
/// all of them, so that a call draws the window once a second. Asked at each
/// draw, so a row out of view wakes nobody.
pub(in super::super) fn next<V: 'static>(now: i64, cx: &Context<V>) -> Task<()> {
    let wait = Duration::from_millis(1000 - past(now));
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(wait).await;
        this.update(cx, |_, cx| cx.notify()).ok();
    })
}

/// `elapsed` as it was on the last full second before `now`. A draw that comes
/// a little late then still goes up by one second.
pub(in super::super) fn on_the_second(elapsed: Duration, now: i64) -> Duration {
    elapsed.saturating_sub(Duration::from_millis(past(now)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_draw_skips_no_second() {
        // A call that began 1 ms after a full second, drawn 0 to 5 ms late.
        let began = 7_001_i64;
        let shown: Vec<u64> = (8..12)
            .zip([0, 5, 1, 4])
            .map(|(second, late)| {
                let now = second * 1000 + late;
                let elapsed = Duration::from_millis((now - began).unsigned_abs());
                on_the_second(elapsed, now).as_secs()
            })
            .collect();
        assert_eq!(shown, [0, 1, 2, 3]);
        assert_eq!(on_the_second(Duration::ZERO, 7_400), Duration::ZERO);
    }
}
