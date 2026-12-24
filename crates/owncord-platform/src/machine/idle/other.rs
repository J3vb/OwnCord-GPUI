//! Other systems cannot say.

use std::time::Duration;

pub(super) async fn platform_idle() -> Option<Duration> {
    None
}
