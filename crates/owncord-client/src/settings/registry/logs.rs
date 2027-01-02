//! What Diagnostics & logs keeps.

use super::*;

pub(super) fn logs() -> [SettingDef; 4] {
    use SettingGroup::Logs;
    use SettingKind::{Bool, Choice};
    [
        def(
            LOG_MIN_LEVEL,
            Logs,
            Choice(&["debug", "info", "warn", "error"]),
            text("info"),
            &["debug", "verbose", "troubleshoot"],
        ),
        def(
            LOG_SHOW,
            Logs,
            Choice(&["all", "info", "warn", "error"]),
            text("all"),
            &["filter", "errors", "warnings"],
        ),
        def(
            EVENT_LOG,
            Logs,
            Bool,
            SettingValue::Bool(true),
            &["diagnostics", "record", "history"],
        ),
        def(
            SHARE_TEST,
            Logs,
            Choice(&[
                "legacy",
                "detail-resolution",
                "detail-balanced",
                "detail-framerate",
                "motion-resolution",
                "motion-balanced",
                "motion-framerate",
            ]),
            text("legacy"),
            &["stream", "sharing", "degradation"],
        ),
    ]
}
