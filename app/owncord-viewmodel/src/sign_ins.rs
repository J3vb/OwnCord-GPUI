//! A signed-in device's short name and times, for the devices list and the
//! sign-in notice. Rules ported from J3vb/OwnCord
//! `Client/src/lib/net/deviceLabel.ts`: the name comes from fixed product
//! names only, never from the User-Agent's own text.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use crate::time::{TimeLabel, local_time, parse_rfc3339, today};
use crate::time_formats::TimeFormats;

/// What a device signed in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceLabel {
    /// An OwnCord desktop client.
    Desktop,
    /// A browser, and its system when known.
    Browser {
        /// "Firefox".
        browser: &'static str,
        /// "Windows".
        os: Option<&'static str>,
    },
    /// Anything else.
    Unknown,
}

const DESKTOP: [&str; 3] = ["owncord-client/", "tauri-plugin-http/", "owncord-native/"];

/// Product tokens in the order to look: Edge and Opera also send `Chrome`,
/// and every browser may send `Safari`.
const BROWSERS: [(&str, &[&str]); 5] = [
    ("Edge", &["Edg", "Edge", "EdgA", "EdgiOS"]),
    ("Opera", &["OPR", "Opera"]),
    ("Firefox", &["Firefox", "FxiOS"]),
    ("Chrome", &["Chrome", "CriOS", "Chromium"]),
    ("Safari", &["Safari"]),
];

/// Words in the order to look: iOS also says `Mac OS X`, Android `Linux`.
const SYSTEMS: [(&str, &[&str]); 6] = [
    ("Windows", &["Windows"]),
    ("Android", &["Android"]),
    ("iOS", &["iPhone", "iPad", "iPod"]),
    ("ChromeOS", &["CrOS"]),
    ("macOS", &["Macintosh", "Mac"]),
    ("Linux", &["Linux"]),
];

/// The name for the User-Agent `agent`.
#[must_use]
pub fn device_label(agent: &str) -> DeviceLabel {
    let lower = agent.to_ascii_lowercase();
    if DESKTOP.iter().any(|d| lower.starts_with(d)) {
        return DeviceLabel::Desktop;
    }
    let products: Vec<&str> = agent
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ';' | ','))
        .filter_map(|token| token.split_once('/').map(|(name, _)| name))
        .collect();
    let browser = BROWSERS.iter().find(|(name, tokens)| {
        products.iter().any(|p| tokens.contains(p))
            && (*name != "Safari" || products.contains(&"Version"))
    });
    let Some((browser, _)) = browser else {
        return DeviceLabel::Unknown;
    };
    let words: Vec<&str> = agent.split(|c: char| !c.is_ascii_alphanumeric()).collect();
    let os = SYSTEMS
        .iter()
        .find(|(_, names)| words.iter().any(|w| names.contains(w)))
        .map(|(name, _)| *name);
    DeviceLabel::Browser { browser, os }
}

/// A time the server wrote, as Unix seconds: RFC 3339, or SQLite's
/// `YYYY-MM-DD HH:MM:SS` in UTC.
#[must_use]
pub fn parse_server_time(text: &str) -> Option<i64> {
    parse_rfc3339(text).or_else(|| {
        let utc: DateTime = text.trim().replacen(' ', "T", 1).parse().ok()?;
        Some(TimeZone::UTC.to_timestamp(utc).ok()?.as_second())
    })
}

/// The label of a server time in `tz`; `None` when it is empty or
/// malformed.
#[must_use]
pub fn server_time_label(text: &str, times: &TimeFormats, tz: &TimeZone) -> Option<TimeLabel> {
    let local = local_time(parse_server_time(text)?, tz)?;
    Some(times.time_label(local, today(tz)))
}

/// The day of a server time in `tz` ("18/12/2026"); `None` as for
/// [`server_time_label`].
#[must_use]
pub fn server_date(text: &str, times: &TimeFormats, tz: &TimeZone) -> Option<String> {
    let local = local_time(parse_server_time(text)?, tz)?;
    Some(times.date(local.date()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_named_from_fixed_words() {
        const KIT: &str = "AppleWebKit/537.36 (KHTML, like Gecko)";
        let browser = |browser, os| DeviceLabel::Browser { browser, os };
        let cases = [
            ("OwnCord-Client/3.0.0", DeviceLabel::Desktop),
            ("tauri-plugin-http/2.5.0", DeviceLabel::Desktop),
            ("owncord-native/0.1.0", DeviceLabel::Desktop),
            ("", DeviceLabel::Unknown),
            ("curl/8.9.1", DeviceLabel::Unknown),
            ("<b>Evil</b> Windows", DeviceLabel::Unknown),
        ];
        for (agent, want) in cases {
            assert_eq!(device_label(agent), want, "{agent}");
        }
        let sent = [
            (
                format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) {KIT} Chrome/131.0.0.0 Safari/537.36"),
                browser("Chrome", Some("Windows")),
            ),
            (
                format!("Mozilla/5.0 (Windows NT 10.0) {KIT} Chrome/131.0 Safari/537.36 Edg/131.0"),
                browser("Edge", Some("Windows")),
            ),
            (
                format!("Mozilla/5.0 (Linux; Android 15) {KIT} Chrome/131.0 Mobile Safari/537.36"),
                browser("Chrome", Some("Android")),
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0".into(),
                browser("Firefox", Some("Linux")),
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1".into(),
                browser("Safari", Some("iOS")),
            ),
            ("Firefox/133.0".into(), browser("Firefox", None)),
            // A WebView without a version of its own is no Safari.
            ("Mozilla/5.0 Safari/604.1".into(), DeviceLabel::Unknown),
        ];
        for (agent, want) in sent {
            assert_eq!(device_label(&agent), want, "{agent}");
        }
    }

    #[test]
    fn both_time_formats_of_the_server_read_as_utc() {
        let want = Some(1_797_674_400);
        assert_eq!(parse_server_time("2026-12-19T10:00:00Z"), want);
        assert_eq!(parse_server_time("2026-12-19T12:00:00+02:00"), want);
        assert_eq!(parse_server_time("2026-12-19 10:00:00"), want);
        assert_eq!(parse_server_time(""), None);
        assert_eq!(parse_server_time("soon"), None);
        let times = TimeFormats::default();
        assert_eq!(server_time_label("soon", &times, &TimeZone::UTC), None);
        assert_eq!(
            server_date("2026-12-18 10:00:00", &times, &TimeZone::UTC).as_deref(),
            Some("2026-12-18")
        );
    }
}
