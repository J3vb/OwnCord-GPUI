//! Systems without a sound session for the app.

use super::Step;

pub(super) fn run(_: Step) {}

/// See the iOS one: elsewhere nobody is asked through the app.
#[must_use]
pub fn asking() -> bool {
    false
}

/// See the iOS one: elsewhere a recording that is not allowed does not open.
#[must_use]
pub fn may_record() -> bool {
    true
}
