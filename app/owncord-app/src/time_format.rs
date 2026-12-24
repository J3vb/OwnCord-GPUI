//! Dates and times follow the OS's regional format and the
//! `appearance.time_format` and `appearance.date_order` settings (D-238).

use std::sync::Arc;

use gpui::{App, Context, Entity, Window};
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::{
    ClockCycle, DateOrder, TimeFormats, TimeZone, ViewModels, reset_system_time_zone_cache,
};

use crate::shell::AppShell;

/// Sets how `times` writes, now and again on every change of the settings.
/// `region` is the OS's, read at start.
pub fn follow(
    times: &Entity<TimeFormats>,
    store: Arc<SettingsStore>,
    region: Option<String>,
    cx: &mut App,
) {
    let mut rx = store.subscribe(SettingGroup::Appearance);
    let mut shown = chosen(&store);
    times.update(cx, |t, cx| {
        *t = TimeFormats::new(region.as_deref(), shown.0, shown.1);
        cx.notify();
    });
    let times = times.downgrade();
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            // The theme and the zoom are in this group too.
            let now = chosen(&store);
            if now == shown {
                continue;
            }
            shown = now;
            let set = times.update(cx, |t, cx| {
                *t = TimeFormats::new(region.as_deref(), now.0, now.1);
                cx.notify();
            });
            if set.is_err() {
                return;
            }
            // Pins, the search panel and Settings draw times too.
            cx.update(App::refresh_windows);
        }
    })
    .detach();
}

/// The zone the OS is set to.
pub fn system_zone() -> TimeZone {
    TimeZone::try_system().unwrap_or(TimeZone::UTC)
}

/// Reads the zone again each time the user comes back to `window`: a laptop
/// travels while the app runs.
pub fn follow_zone(models: &Entity<ViewModels>, window: &mut Window, cx: &mut Context<AppShell>) {
    let models = models.clone();
    cx.observe_window_activation(window, move |_, window, cx| {
        if !window.is_window_active() {
            return;
        }
        // Kept for minutes otherwise, longer than the user stays away.
        reset_system_time_zone_cache();
        let zone = TimeZone::try_system().ok();
        let zone = zone.filter(|z| z != models.read(cx).tz());
        if let Some(zone) = zone {
            models.update(cx, |m, cx| m.set_tz(zone, cx));
            // Pins, the search panel and Settings draw times too.
            cx.refresh_windows();
        }
    })
    .detach();
}

fn chosen(store: &SettingsStore) -> (DateOrder, ClockCycle) {
    let of = |key| store.get(key);
    let order = match of(registry::DATE_ORDER).as_ref().and_then(|v| v.as_text()) {
        Some("dmy") => DateOrder::DayFirst,
        Some("mdy") => DateOrder::MonthFirst,
        Some("ymd") => DateOrder::YearFirst,
        _ => DateOrder::Region,
    };
    let clock = match of(registry::TIME_FORMAT).as_ref().and_then(|v| v.as_text()) {
        Some("12h") => ClockCycle::Twelve,
        Some("24h") => ClockCycle::TwentyFour,
        _ => ClockCycle::Region,
    };
    (order, clock)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;
    use owncord_client::SettingValue;
    use owncord_viewmodel::TimeZone;

    #[gpui::test]
    fn the_region_and_then_the_settings_decide(cx: &mut gpui::TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let times = cx.new(|_| TimeFormats::default());
        cx.update(|cx| follow(&times, Arc::clone(&store), Some("nl-BE".into()), cx));
        let shown = |cx: &mut gpui::TestAppContext| {
            cx.run_until_parked();
            times.read_with(cx, |t, _| {
                // 4 January 2026, 18:04 UTC.
                let written = t.time_and_day(1_767_549_840_000, &TimeZone::UTC);
                let (clock, date) = written.unwrap();
                format!("{} {}", date.unwrap(), clock.replace('\u{202f}', " "))
            })
        };
        assert_eq!(shown(cx), "04/01/2026 18:04");
        let set = |key, to: &str| store.set(key, SettingValue::Text(Arc::from(to))).unwrap();
        set(registry::DATE_ORDER, "mdy");
        assert_eq!(shown(cx), "01/04/2026 6:04 PM");
        set(registry::TIME_FORMAT, "24h");
        assert_eq!(shown(cx), "01/04/2026 18:04");
        set(registry::DATE_ORDER, "auto");
        set(registry::TIME_FORMAT, "auto");
        assert_eq!(shown(cx), "04/01/2026 18:04");
    }
}
