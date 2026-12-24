//! The time zone everything is shown in.

use gpui::{App, Context};
use jiff::tz::TimeZone;

use super::ViewModels;

impl ViewModels {
    /// The time zone message times are shown in.
    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// Shows times in `tz` from now on. Who draws one follows `times`, as
    /// after a change of how they are written.
    pub fn set_tz(&mut self, tz: TimeZone, cx: &mut Context<Self>) {
        if self.tz == tz {
            return;
        }
        self.tz = tz;
        self.retime(cx);
        self.times.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// The open windows place their rows on the days of the zone.
    fn retime(&self, cx: &mut App) {
        for w in self.windows.values() {
            w.update(cx, |w, cx| {
                w.set_tz(&self.tz);
                cx.notify();
            });
        }
    }
}
