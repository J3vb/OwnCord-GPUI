//! How long a timeout can be: the lengths of the member menu, and a number
//! with a unit.

use owncord_client::moderation::TIMEOUT_SECONDS;
use owncord_ui::Key;

/// The lengths of the member menu, in seconds.
pub(crate) const LENGTHS: [(Key, u32); 6] = [
    (Key::MemberTimeout60s, 60),
    (Key::MemberTimeout5m, 300),
    (Key::MemberTimeout10m, 600),
    (Key::MemberTimeout1h, 3_600),
    (Key::MemberTimeout1d, 86_400),
    (Key::MemberTimeout1w, 604_800),
];

/// The units of another length, with their seconds.
pub(crate) const UNITS: [(Key, u32); 3] = [
    (Key::ModUnitMinutes, 60),
    (Key::ModUnitHours, 3_600),
    (Key::ModUnitDays, 86_400),
];

/// The seconds of `amount` units of `unit` seconds, when the server takes
/// that length.
#[must_use]
pub(crate) fn other_length(amount: &str, unit: u32) -> Option<u32> {
    let amount = amount.trim();
    if !amount.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds = amount.parse::<u32>().ok()?.checked_mul(unit)?;
    TIMEOUT_SECONDS.contains(&seconds).then_some(seconds)
}
