//! Following the user's settings.

use gpui::{App, Task};
use owncord_client::{GroupValues, SettingGroup, SettingsStore};

/// Calls `apply` with the values of `group` now, before it returns, and again
/// after every change, as [`owncord_bridge::follow`] does. The task ends with
/// the store; its owner keeps it (`docs/decisions/D-36.md`).
///
/// A place that does nothing at the start, or something else, calls
/// `owncord_bridge::follow(store.subscribe(group), ..)`.
pub fn follow_settings(
    store: &SettingsStore,
    group: SettingGroup,
    cx: &mut App,
    mut apply: impl FnMut(GroupValues, &mut App) + 'static,
) -> Task<()> {
    // First, so that no change is missed.
    let mut rx = store.subscribe(group);
    let now = rx.borrow_and_update().clone();
    apply(now, cx);
    owncord_bridge::follow(rx, cx, apply)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::TestAppContext;
    use owncord_client::SettingValue;
    use owncord_client::settings::registry;

    use super::*;

    #[gpui::test]
    fn a_group_is_applied_at_once_and_after_each_change(cx: &mut TestAppContext) {
        let store = SettingsStore::new();
        let set = |key, on| store.set(key, SettingValue::Bool(on)).unwrap();
        set(registry::CLOSE_TO_TRAY, false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let note = Rc::clone(&seen);
        let task = cx.update(|cx| {
            follow_settings(&store, SettingGroup::App, cx, move |values, _| {
                note.borrow_mut().push(values.bool(registry::CLOSE_TO_TRAY));
            })
        });
        assert_eq!(*seen.borrow(), [false], "before it returns");
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [false], "once");

        set(registry::CLOSE_TO_TRAY, true);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [false, true]);
        // Another group's.
        set(registry::SOUND_MESSAGE, false);
        cx.run_until_parked();
        assert_eq!(*seen.borrow(), [false, true]);

        drop(store);
        cx.run_until_parked();
        assert!(task.is_ready());
    }
}
