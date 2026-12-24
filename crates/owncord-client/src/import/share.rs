//! What the current client shared a screen with.

use std::sync::Arc;

use serde_json::Value;

use crate::settings::SettingValue;

/// How large and how fast a share is there. Smooth motion brings its own size
/// and rate until one is saved.
pub(super) fn size_and_rate(
    pref: &impl Fn(&str) -> Option<Value>,
) -> (Option<SettingValue>, Option<SettingValue>) {
    let text = |v: &str| SettingValue::Text(Arc::from(v));
    let smooth = pref("screenShareMode").is_some_and(|v| v == "motion");
    let size = pref("screenShareQuality").and_then(|v| v.as_str().map(text));
    // It hides 120, and shares with 60 then.
    let rate = pref("screenShareFps").and_then(|v| v.as_u64());
    (
        size.or_else(|| smooth.then(|| text("medium"))),
        rate.map(|fps| text(&fps.min(60).to_string()))
            .or_else(|| smooth.then(|| text("60"))),
    )
}
