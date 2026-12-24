//! Other systems have no record.

use super::SystemRecord;

pub(super) fn read(_: u32, _: i64) -> SystemRecord {
    SystemRecord::default()
}
