//! Relative times ("in 5 minutes") that move on while they are on screen.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use gpui::{App, EntityId, Task};

/// How long the relative text of `unix` may stay as it is: seconds count
/// by the second and minutes are at most a third of one behind. Hours and
/// longer follow with any other redraw.
pub(crate) fn relative_lasts(unix: i64, now: i64) -> Option<Duration> {
    match unix.abs_diff(now) {
        0..60 => Some(Duration::from_secs(1)),
        60..3_600 => Some(Duration::from_secs(20)),
        3_600..86_400 => Some(Duration::from_secs(600)),
        _ => None,
    }
}

/// Draws the rows again when a relative time in them ("in 5 minutes")
/// moves on. It waits only while such a time is on screen.
#[derive(Default)]
pub(crate) struct RelativeClock(RefCell<Option<(Instant, Task<()>)>>);

impl RelativeClock {
    /// Redraws `view` in `wait`, or sooner when that was asked already.
    pub(crate) fn redraw_in(&self, wait: Duration, view: EntityId, cx: &App) {
        let now = cx.background_executor().now();
        let due = now + wait;
        let mut next = self.0.borrow_mut();
        if next.as_ref().is_some_and(|(at, _)| *at > now && *at <= due) {
            return;
        }
        let timer = cx.background_executor().timer(wait);
        let task = cx.spawn(async move |cx| {
            timer.await;
            cx.update(|cx| cx.notify(view));
        });
        *next = Some((due, task));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use owncord_ui::{Resolve as _, TimestampStyle};
    use owncord_viewmodel::{TimeFormats, TimeZone};

    use super::super::{ChatResolve, NameIndex};
    use super::*;

    /// A near time counts on by itself: the view is drawn again when it
    /// reads differently, once, and not at all without such a time.
    #[gpui::test]
    fn a_relative_time_asks_for_a_redraw(cx: &mut gpui::TestAppContext) {
        let index = NameIndex::default();
        let asks = |unix, style| {
            let (tz, times) = (TimeZone::UTC, TimeFormats::default());
            let r = ChatResolve {
                index: &index,
                tz: &tz,
                times: &times,
                now: 1_000,
                soonest: Cell::default(),
                emoji: None,
                streaming: false,
            };
            r.timestamp(unix, style);
            r.soonest.get()
        };
        let secs = |s| Some(Duration::from_secs(s));
        assert_eq!(asks(1_030, TimestampStyle::Relative), secs(1));
        assert_eq!(asks(1_300, TimestampStyle::Relative), secs(20));
        assert_eq!(asks(1_000_000, TimestampStyle::Relative), None);
        assert_eq!(asks(1_030, TimestampStyle::ShortTime), None);

        let view = cx.update(|cx| gpui::AppContext::new(cx, |_| ()));
        let drawn = std::rc::Rc::new(Cell::new(0));
        let count = std::rc::Rc::clone(&drawn);
        cx.update(|cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)))
            .detach();
        let clock = RelativeClock::default();
        cx.update(|cx| {
            clock.redraw_in(Duration::from_secs(20), view.entity_id(), cx);
            clock.redraw_in(Duration::from_secs(1), view.entity_id(), cx);
            clock.redraw_in(Duration::from_secs(20), view.entity_id(), cx);
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(drawn.get(), 1);
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert_eq!(drawn.get(), 1);
    }
}
