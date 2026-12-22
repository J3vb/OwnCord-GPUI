//! The settings registry (section 10.6): every setting is declared once here,
//! with its key, kind, default, scope, group, label id and search words. The
//! store validates against it and the settings screens render from it.
//!
//! Keys are stable: they are the names in `settings.json` and what the
//! one-time import from the current client maps onto. Never reuse a key for
//! a different meaning; add a new key (and a migration if old values move).

use std::sync::Arc;

/// A setting's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    /// On or off.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// A choice or a device id.
    Text(Arc<str>),
}

impl SettingValue {
    /// The value as JSON for `settings.json`.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Bool(b) => serde_json::Value::Bool(*b),
            Self::Int(i) => serde_json::Value::from(*i),
            Self::Text(t) => serde_json::Value::String(t.to_string()),
        }
    }

    /// The bool, if this is one.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// The number, if this is one.
    #[must_use]
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// The text, if this is one.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// What values a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// `Bool`.
    Bool,
    /// `Int` within `min..=max`.
    Int {
        /// Smallest value.
        min: i64,
        /// Largest value.
        max: i64,
    },
    /// `Text`, one of these ids.
    Choice(&'static [&'static str]),
    /// `Text`, an audio or video device id as the OS names it; empty follows
    /// the OS default.
    Device,
}

/// Longest device id kept, in bytes.
pub const MAX_DEVICE_ID_BYTES: usize = 512;

/// Where a setting applies. Only global settings exist so far; per server,
/// per (server, account) and per channel scopes join when their first
/// setting does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingScope {
    /// Everywhere in this app.
    Global,
}

/// The key groups. Each group has one `watch` in the store, so a consumer
/// wakes only for its own group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingGroup {
    /// Theme, text size, density, time and date format, motion.
    Appearance,
    /// Devices and levels.
    Voice,
    /// Desktop notifications, sounds, badge.
    Notifications,
    /// Developer network options.
    Network,
}

impl SettingGroup {
    /// Every group, in screen order.
    pub const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Voice,
        Self::Notifications,
        Self::Network,
    ];

    /// Position in [`Self::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Appearance => 0,
            Self::Voice => 1,
            Self::Notifications => 2,
            Self::Network => 3,
        }
    }
}

/// One declared setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingDef {
    /// Stable key, `group.name`.
    pub key: &'static str,
    /// Which watch carries it.
    pub group: SettingGroup,
    /// Where it applies.
    pub scope: SettingScope,
    /// Valid values.
    pub kind: SettingKind,
    /// Value when the user has not changed it.
    pub default: SettingValue,
    /// Id of its label in the UI string table.
    pub label: &'static str,
    /// Extra words the settings search matches (English; the label is
    /// matched too).
    pub keywords: &'static [&'static str],
    /// `settings.json` version that introduced it.
    pub since: u32,
}

impl SettingDef {
    /// The value if it is valid for this setting.
    #[must_use]
    pub fn check(&self, value: SettingValue) -> Option<SettingValue> {
        let ok = match (&self.kind, &value) {
            (SettingKind::Bool, SettingValue::Bool(_)) => true,
            (SettingKind::Int { min, max }, SettingValue::Int(i)) => (*min..=*max).contains(i),
            (SettingKind::Choice(ids), SettingValue::Text(t)) => ids.contains(&&**t),
            (SettingKind::Device, SettingValue::Text(t)) => {
                t.len() <= MAX_DEVICE_ID_BYTES && !t.chars().any(char::is_control)
            }
            _ => false,
        };
        ok.then_some(value)
    }

    /// Reads a saved JSON value; `None` when it is not valid here.
    #[must_use]
    pub fn from_json(&self, value: &serde_json::Value) -> Option<SettingValue> {
        let v = match value {
            serde_json::Value::Bool(b) => SettingValue::Bool(*b),
            serde_json::Value::Number(n) => SettingValue::Int(n.as_i64()?),
            serde_json::Value::String(s) => SettingValue::Text(Arc::from(s.as_str())),
            _ => return None,
        };
        self.check(v)
    }
}

/// Built-in themes, as the current client names them; `system` follows the
/// OS light or dark mode.
pub const THEMES: &[&str] = &[
    "system",
    "dark",
    "neon-glow",
    "midnight",
    "gunmetal",
    "light",
];

/// `appearance.theme`.
pub const THEME: &str = "appearance.theme";
/// `appearance.font_size` (px, as the current client's slider).
pub const FONT_SIZE: &str = "appearance.font_size";
/// `appearance.density`.
pub const DENSITY: &str = "appearance.density";
/// `appearance.time_format`.
pub const TIME_FORMAT: &str = "appearance.time_format";
/// `appearance.date_order`.
pub const DATE_ORDER: &str = "appearance.date_order";
/// `appearance.reduced_motion`.
pub const REDUCED_MOTION: &str = "appearance.reduced_motion";
/// `voice.input_device`.
pub const INPUT_DEVICE: &str = "voice.input_device";
/// `voice.output_device`.
pub const OUTPUT_DEVICE: &str = "voice.output_device";
/// `voice.camera_device`.
pub const CAMERA_DEVICE: &str = "voice.camera_device";
/// `voice.input_volume` (percent).
pub const INPUT_VOLUME: &str = "voice.input_volume";
/// `voice.output_volume` (percent).
pub const OUTPUT_VOLUME: &str = "voice.output_volume";
/// `voice.auto_sensitivity`: the engine decides when the microphone opens.
pub const AUTO_SENSITIVITY: &str = "voice.auto_sensitivity";
/// `voice.sensitivity` (0 strictest, 100 no gate), used when
/// [`AUTO_SENSITIVITY`] is off.
pub const SENSITIVITY: &str = "voice.sensitivity";
/// `voice.echo_cancellation`.
pub const ECHO_CANCELLATION: &str = "voice.echo_cancellation";
/// `voice.noise_suppression`.
pub const NOISE_SUPPRESSION: &str = "voice.noise_suppression";
/// `voice.enhanced_suppression` (works with [`NOISE_SUPPRESSION`] on).
pub const ENHANCED_SUPPRESSION: &str = "voice.enhanced_suppression";
/// `voice.auto_gain`.
pub const AUTO_GAIN: &str = "voice.auto_gain";
/// `notifications.desktop`.
pub const DESKTOP_NOTIFICATIONS: &str = "notifications.desktop";
/// `notifications.suppress_everyone`: `@everyone` and `@here` do not alert.
pub const SUPPRESS_EVERYONE: &str = "notifications.suppress_everyone";
/// `notifications.level`: how much a server without a level of its own may
/// interrupt.
pub const NOTIFICATION_LEVEL: &str = "notifications.level";
/// `notifications.sound_volume` (percent; 100 is the sounds' own level).
pub const SOUND_VOLUME: &str = "notifications.sound_volume";
/// `notifications.sound_style`.
pub const SOUND_STYLE: &str = "notifications.sound_style";
/// `notifications.sound_message`: the chime of a new message.
pub const SOUND_MESSAGE: &str = "notifications.sound_message";
/// `notifications.sound_mention`: the chime of a mention.
pub const SOUND_MENTION: &str = "notifications.sound_mention";
/// `notifications.sound_join_leave`: joins, leaves and moves in a call.
pub const SOUND_JOIN_LEAVE: &str = "notifications.sound_join_leave";
/// `notifications.sound_mute_deafen`: the user's own mute and deafen.
pub const SOUND_MUTE_DEAFEN: &str = "notifications.sound_mute_deafen";
/// `notifications.sound_connection`: the call dropping and coming back.
pub const SOUND_CONNECTION: &str = "notifications.sound_connection";
/// `notifications.flash_taskbar`.
pub const FLASH_TASKBAR: &str = "notifications.flash_taskbar";
/// `notifications.unread_badge`.
pub const UNREAD_BADGE: &str = "notifications.unread_badge";
/// `network.allow_plain_loopback` (developer setting NET-2).
pub const ALLOW_PLAIN_LOOPBACK: &str = "network.allow_plain_loopback";

const fn def(
    key: &'static str,
    group: SettingGroup,
    kind: SettingKind,
    default: SettingValue,
    label: &'static str,
    keywords: &'static [&'static str],
) -> SettingDef {
    SettingDef {
        key,
        group,
        scope: SettingScope::Global,
        kind,
        default,
        label,
        keywords,
        since: 1,
    }
}

fn text(s: &'static str) -> SettingValue {
    SettingValue::Text(Arc::from(s))
}

/// Every setting, in screen order.
#[must_use]
pub fn all() -> &'static [SettingDef] {
    use SettingGroup::{Appearance, Network, Notifications, Voice};
    use SettingKind::{Bool, Choice, Device, Int};
    static ALL: std::sync::OnceLock<Vec<SettingDef>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        vec![
            def(
                THEME,
                Appearance,
                Choice(THEMES),
                text("gunmetal"),
                "settings.theme",
                &["colour", "color", "dark", "light"],
            ),
            def(
                FONT_SIZE,
                Appearance,
                Int { min: 12, max: 20 },
                SettingValue::Int(16),
                "settings.font_size",
                &["text", "zoom", "scale"],
            ),
            def(
                DENSITY,
                Appearance,
                Choice(&["cosy", "compact"]),
                text("cosy"),
                "settings.density",
                &["compact", "spacing", "messages"],
            ),
            def(
                TIME_FORMAT,
                Appearance,
                Choice(&["auto", "12h", "24h"]),
                text("auto"),
                "settings.time_format",
                &["clock", "hour"],
            ),
            def(
                DATE_ORDER,
                Appearance,
                Choice(&["auto", "dmy", "mdy", "ymd"]),
                text("auto"),
                "settings.date_order",
                &["date", "day", "month"],
            ),
            def(
                REDUCED_MOTION,
                Appearance,
                Bool,
                SettingValue::Bool(false),
                "settings.reduced_motion",
                &["animation", "motion"],
            ),
            def(
                INPUT_DEVICE,
                Voice,
                Device,
                text(""),
                "settings.input_device",
                &["microphone", "mic"],
            ),
            def(
                OUTPUT_DEVICE,
                Voice,
                Device,
                text(""),
                "settings.output_device",
                &["speakers", "headphones", "headset"],
            ),
            def(
                CAMERA_DEVICE,
                Voice,
                Device,
                text(""),
                "settings.camera_device",
                &["webcam", "video"],
            ),
            def(
                INPUT_VOLUME,
                Voice,
                Int { min: 0, max: 200 },
                SettingValue::Int(100),
                "settings.input_volume",
                &["microphone", "gain"],
            ),
            def(
                OUTPUT_VOLUME,
                Voice,
                Int { min: 0, max: 200 },
                SettingValue::Int(100),
                "settings.output_volume",
                &["speakers", "loudness"],
            ),
            def(
                AUTO_SENSITIVITY,
                Voice,
                Bool,
                SettingValue::Bool(true),
                "settings.auto_sensitivity",
                &["microphone", "gate", "threshold", "automatic"],
            ),
            def(
                SENSITIVITY,
                Voice,
                Int { min: 0, max: 100 },
                SettingValue::Int(50),
                "settings.sensitivity",
                &["microphone", "gate", "threshold"],
            ),
            def(
                ECHO_CANCELLATION,
                Voice,
                Bool,
                SettingValue::Bool(true),
                "settings.echo_cancellation",
                &["microphone", "feedback"],
            ),
            def(
                NOISE_SUPPRESSION,
                Voice,
                Bool,
                SettingValue::Bool(true),
                "settings.noise_suppression",
                &["microphone", "background"],
            ),
            def(
                ENHANCED_SUPPRESSION,
                Voice,
                Bool,
                SettingValue::Bool(false),
                "settings.enhanced_suppression",
                &["microphone", "noise", "keyboard", "pets"],
            ),
            def(
                AUTO_GAIN,
                Voice,
                Bool,
                SettingValue::Bool(true),
                "settings.auto_gain",
                &["microphone", "volume", "automatic"],
            ),
            def(
                DESKTOP_NOTIFICATIONS,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.desktop_notifications",
                &["popup", "toast"],
            ),
            def(
                NOTIFICATION_LEVEL,
                Notifications,
                Choice(&["all", "mentions", "nothing"]),
                text("mentions"),
                "settings.notification_level",
                &["alerts", "mentions", "quiet", "server"],
            ),
            def(
                FLASH_TASKBAR,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.flash_taskbar",
                &["taskbar", "blink"],
            ),
            def(
                SUPPRESS_EVERYONE,
                Notifications,
                Bool,
                SettingValue::Bool(false),
                "settings.suppress_everyone",
                &["@everyone", "@here", "mention"],
            ),
            def(
                UNREAD_BADGE,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.unread_badge",
                &["badge", "tray", "count"],
            ),
            def(
                SOUND_VOLUME,
                Notifications,
                Int { min: 0, max: 100 },
                SettingValue::Int(100),
                "settings.sound_volume",
                &["loudness"],
            ),
            def(
                SOUND_STYLE,
                Notifications,
                Choice(&["modern", "classic"]),
                text("modern"),
                "settings.sound_style",
                &["modern", "classic", "tones"],
            ),
            def(
                SOUND_MESSAGE,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.sound_message",
                &["ping", "chime"],
            ),
            def(
                SOUND_MENTION,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.sound_mention",
                &["ping", "chime"],
            ),
            def(
                SOUND_JOIN_LEAVE,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.sound_join_leave",
                &["voice", "call"],
            ),
            def(
                SOUND_MUTE_DEAFEN,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.sound_mute_deafen",
                &["voice", "microphone"],
            ),
            def(
                SOUND_CONNECTION,
                Notifications,
                Bool,
                SettingValue::Bool(true),
                "settings.sound_connection",
                &["voice", "call"],
            ),
            def(
                ALLOW_PLAIN_LOOPBACK,
                Network,
                Bool,
                SettingValue::Bool(false),
                "settings.allow_plain_loopback",
                &["developer", "http", "localhost"],
            ),
        ]
    })
}

/// The declaration of `key`.
#[must_use]
pub fn find(key: &str) -> Option<&'static SettingDef> {
    all().iter().find(|d| d.key == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_named_by_group_and_defaults_are_valid() {
        let mut seen = std::collections::BTreeSet::new();
        for d in all() {
            assert!(seen.insert(d.key), "{} declared twice", d.key);
            let prefix = match d.group {
                SettingGroup::Appearance => "appearance.",
                SettingGroup::Voice => "voice.",
                SettingGroup::Notifications => "notifications.",
                SettingGroup::Network => "network.",
            };
            assert!(d.key.starts_with(prefix), "{} is not in its group", d.key);
            assert!(
                d.key.len() <= owncord_persist::MAX_SETTINGS_KEY_BYTES,
                "{}",
                d.key
            );
            assert_eq!(
                d.check(d.default.clone()),
                Some(d.default.clone()),
                "{}",
                d.key
            );
            assert!(
                (1..=<owncord_persist::SettingsFile as owncord_persist::Document>::VERSION)
                    .contains(&d.since)
            );
            assert!(d.label.starts_with("settings."), "{}", d.key);
        }
        for (i, g) in SettingGroup::ALL.iter().enumerate() {
            assert_eq!(g.index(), i);
        }
    }

    #[test]
    fn values_out_of_range_or_of_the_wrong_kind_are_refused() {
        let size = find(FONT_SIZE).unwrap();
        assert!(size.check(SettingValue::Int(11)).is_none());
        assert!(size.check(SettingValue::Int(21)).is_none());
        assert!(size.check(SettingValue::Bool(true)).is_none());
        assert!(size.from_json(&serde_json::json!(1000)).is_none());
        assert!(size.from_json(&serde_json::json!(14.5)).is_none());
        let theme = find(THEME).unwrap();
        assert!(theme.from_json(&serde_json::json!("hotdog")).is_none());
        assert_eq!(
            theme.from_json(&serde_json::json!("midnight")),
            Some(SettingValue::Text(Arc::from("midnight")))
        );
        let mic = find(INPUT_DEVICE).unwrap();
        assert!(
            mic.check(SettingValue::Text(Arc::from("a\u{0}b")))
                .is_none()
        );
        assert!(
            mic.check(SettingValue::Text(Arc::from(
                "x".repeat(MAX_DEVICE_ID_BYTES + 1)
            )))
            .is_none()
        );
    }
}
