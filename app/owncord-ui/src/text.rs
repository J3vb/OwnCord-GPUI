//! UI text (section 10.5): components take [`Text`] (a catalog key plus
//! arguments) for UI strings and [`UserText`] for user content, so a
//! literal UI string has nowhere to go.
//!
//! English strings ported from J3vb/OwnCord `Client/src/i18n/` (AGPL-3.0):
//! `connect.ts` (sign-in, TOTP, certificate prompts, errors), `messaging.ts`
//! (composer), `messageStatus.ts` (dates) and `shell.ts` (shell labels); the
//! tray words from `Client/src-tauri/src/text.rs`.
//! The step-1 catalog is this table, one file per area under `text/` with each
//! key next to its English text (D-442) and one set of rules for the words
//! (D-548); Fluent catalogs with generated keys (D-21) replace it without
//! changing the `Text` interface.

use gpui::SharedString;

/// A catalog key. Every key is an associated constant declared by one of the
/// area files under `text/`; a name declared twice does not compile.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    name: &'static str,
    english: &'static str,
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// Declares catalog keys: `Name = "English text";`, each with its doc comment.
macro_rules! keys {
    ($($(#[$meta:meta])* $name:ident = $english:literal;)*) => {
        #[expect(non_upper_case_globals, reason = "a key reads as a name")]
        impl crate::text::Key {
            $($(#[$meta])* pub const $name: Self = Self {
                name: stringify!($name),
                english: $english,
            };)*
        }

        /// The keys of this file, for the checks of the wording.
        #[cfg(test)]
        pub(super) const ALL: &[crate::text::Key] = &[$(crate::text::Key::$name,)*];
    };
}

mod age;
mod busy;
mod calls;
mod channels;
mod composer;
mod connect;
mod device_sign_in;
mod diagnostics;
mod discover;
mod dms;
mod forums;
mod forward;
mod games;
mod invites;
mod keybinds;
mod languages;
mod manage;
mod media;
mod members;
mod messages;
mod moderation;
mod music;
mod people;
mod polls;
mod profile;
mod report;
mod search;
mod servers;
mod settings;
mod share;
mod shell;
mod songs;
mod sounds;
mod standing;
mod streamer;
mod themes;
mod updates;
mod video;
mod voice;
mod voice_keys_trust;
mod voice_messages;
mod watching;
#[cfg(test)]
mod wording;

pub use discover::{language_name, region_text, tag_text};

/// UI text: a key and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    key: Key,
    args: Vec<(&'static str, SharedString)>,
}

/// How long a server keeps messages: `0` days is until they are deleted.
#[must_use]
pub fn retention_text(days: u32) -> Text {
    let window = match days {
        0 => Text::new(Key::RetentionKept),
        1 => Text::new(Key::RetentionDay),
        n => Text::new(Key::RetentionDays).arg("days", n.to_string()),
    };
    Text::new(Key::RetentionNotice).arg("window", window.resolve())
}

/// A time label in words ("Today at 14:34").
pub fn time_text(label: owncord_viewmodel::TimeLabel) -> SharedString {
    use owncord_viewmodel::TimeLabel;
    match label {
        TimeLabel::Today(time) => Text::new(Key::DateToday).arg("time", time).resolve(),
        TimeLabel::Yesterday(time) => Text::new(Key::DateYesterday).arg("time", time).resolve(),
        TimeLabel::Other(s) => s.into(),
    }
}

/// `<t:unix:style>` as text, written as the message headers are.
pub fn timestamp_text(
    unix: i64,
    style: owncord_text::TimestampStyle,
    tz: &owncord_viewmodel::TimeZone,
    times: &owncord_viewmodel::TimeFormats,
    now: i64,
) -> SharedString {
    use owncord_text::TimestampStyle;
    if style == TimestampStyle::Relative {
        return relative_text(unix, now);
    }
    let Some(t) = owncord_viewmodel::local_time(unix, tz) else {
        return unix.to_string().into();
    };
    times.styled(t, style).into()
}

/// How long ago `unix` was, or how long until then, in words.
pub fn relative_text(unix: i64, now: i64) -> SharedString {
    use owncord_viewmodel::RelUnit;
    let Some((future, n, unit)) = owncord_viewmodel::relative(unix, now) else {
        return Text::new(Key::RelNow).resolve();
    };
    let (one, many) = match unit {
        RelUnit::Second => (Key::RelSecond, Key::RelSeconds),
        RelUnit::Minute => (Key::RelMinute, Key::RelMinutes),
        RelUnit::Hour => (Key::RelHour, Key::RelHours),
        RelUnit::Day => (Key::RelDay, Key::RelDays),
        RelUnit::Month => (Key::RelMonth, Key::RelMonths),
        RelUnit::Year => (Key::RelYear, Key::RelYears),
    };
    let amount = if n == 1 {
        Text::new(one).resolve()
    } else {
        Text::new(many).arg("n", n.to_string()).resolve()
    };
    let key = if future { Key::RelIn } else { Key::RelAgo };
    Text::new(key).arg("amount", amount).resolve()
}

/// A signed-in device's name ("Chrome on Windows").
pub fn device_text(label: owncord_viewmodel::DeviceLabel) -> SharedString {
    use owncord_viewmodel::DeviceLabel;
    match label {
        DeviceLabel::Desktop => Text::new(Key::AccountSignedInDesktop).resolve(),
        DeviceLabel::Browser { browser, os: None } => browser.into(),
        DeviceLabel::Browser {
            browser,
            os: Some(os),
        } => Text::new(Key::AccountSignedInBrowser)
            .arg("browser", browser)
            .arg("os", os)
            .resolve(),
        DeviceLabel::Unknown => Text::new(Key::AccountSignedInUnknown).resolve(),
    }
}

/// How long ago the last message of a thread or a post came, `seconds` back:
/// "just now", "3 min ago", "5 h ago", "2 d ago".
pub fn ago_text(seconds: i64) -> SharedString {
    let (key, unit) = match seconds {
        ..60 => return Text::new(Key::ThreadAgoNow).resolve(),
        60..3_600 => (Key::ThreadAgoMinutes, 60),
        3_600..86_400 => (Key::ThreadAgoHours, 3_600),
        _ => (Key::ThreadAgoDays, 86_400),
    };
    let n = seconds / unit;
    Text::new(key).arg("n", n.to_string()).resolve()
}

impl From<Key> for Text {
    fn from(key: Key) -> Self {
        Self::new(key)
    }
}

/// A whole number of four digits or more with a comma between its thousands.
fn grouped(number: &str) -> Option<String> {
    let all = number.bytes().all(|b| b.is_ascii_digit());
    if !all || number.len() < 4 {
        return None;
    }
    let mut out = String::new();
    for (i, digit) in number.chars().enumerate() {
        if i > 0 && (number.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    Some(out)
}

impl Text {
    /// Text for `key` without arguments.
    pub fn new(key: Key) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }

    /// Adds the argument `{name}`. A `count` or a `max` of a thousand or more
    /// gets its commas: "4,000".
    #[must_use]
    pub fn arg(mut self, name: &'static str, value: impl Into<SharedString>) -> Self {
        let value = value.into();
        let value = match name {
            "count" | "max" => grouped(&value).map_or(value, Into::into),
            _ => value,
        };
        self.args.push((name, value));
        self
    }

    /// The key.
    pub fn key(&self) -> Key {
        self.key
    }

    /// The text as it is in the table, its `{arguments}` still open.
    pub fn template(&self) -> &'static str {
        self.key.english
    }

    /// Whether every `{argument}` of the text has its value. A value the text
    /// does not use is fine: "1 minute" ignores the number.
    fn complete(&self) -> bool {
        let open = self.key.english.split('{').skip(1);
        open.filter_map(|part| part.split_once('}'))
            .all(|(name, _)| self.args.iter().any(|(arg, _)| *arg == name))
    }

    /// The text in the current language.
    pub fn resolve(&self) -> SharedString {
        debug_assert!(self.complete(), "{self:?} lacks an argument");
        let template = self.key.english;
        if self.args.is_empty() {
            return SharedString::new_static(template);
        }
        let mut out = String::with_capacity(template.len() + 16);
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let (head, tail) = rest.split_at(open);
            out.push_str(head);
            match tail.find('}') {
                Some(close) => {
                    let name = tail.get(1..close).unwrap_or("");
                    match self.args.iter().find(|(n, _)| *n == name) {
                        Some((_, v)) => out.push_str(&owncord_text::isolate(v)),
                        None => out.push_str(tail.get(..=close).unwrap_or("")),
                    }
                    rest = tail.get(close + 1..).unwrap_or("");
                }
                None => {
                    out.push_str(tail);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        SharedString::from(out)
    }
}

/// User content (names, messages, server text): shown as given, never
/// looked up. Kept apart from [`Text`] so neither stands in for the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserText(pub SharedString);

impl UserText {
    /// Wraps user content.
    pub fn new(s: impl Into<SharedString>) -> Self {
        Self(s.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_substituted() {
        let t = Text::new(Key::ComposerPlaceholder).arg("channel", "general");
        assert_eq!(t.resolve().as_ref(), "Message #general");
        let t = Text::new(Key::DateToday).arg("time", "18:02");
        assert_eq!(t.resolve().as_ref(), "Today at 18:02");
        assert_eq!(Text::new(Key::Direct).resolve().as_ref(), "Direct");
        // A right-to-left name does not move the words around it.
        let t = Text::new(Key::ComposerPlaceholder).arg("channel", "דנה");
        assert_eq!(t.resolve().as_ref(), "Message #\u{2068}דנה\u{2069}");
        assert_eq!(
            Text::new(Key::ComposerPlaceholder).template(),
            "Message #{channel}"
        );
    }

    #[test]
    fn how_long_ago_is_written_short() {
        let read = |seconds| ago_text(seconds).to_string();
        assert_eq!(
            [-5, 59, 60, 3599, 3600, 86_400 * 40].map(read),
            [
                "just now",
                "just now",
                "1 min ago",
                "59 min ago",
                "1 h ago",
                "40 d ago"
            ]
        );
    }

    // Edge case: words in place of a number, and a name that is a number.
    #[test]
    fn a_large_count_gets_commas() {
        let count = |n: &'static str| Text::new(Key::ServerOnline).arg("count", n).resolve();
        assert_eq!(count("999").as_ref(), "999 online");
        assert_eq!(count("1000").as_ref(), "1,000 online");
        assert_eq!(count("1234567").as_ref(), "1,234,567 online");
        assert_eq!(count("10K+").as_ref(), "10K+ online");
        let name = Text::new(Key::ComposerPlaceholder).arg("channel", "2026");
        assert_eq!(name.resolve().as_ref(), "Message #2026");
    }

    // Edge case: an argument under another name than the text's.
    #[test]
    fn a_text_without_its_argument_is_noticed() {
        let text = || Text::new(Key::ComposerPlaceholder);
        assert!(text().arg("channel", "general").complete());
        assert!(!text().complete());
        assert!(!text().arg("chanel", "general").complete());
        assert!(Text::new(Key::Direct).arg("n", "1").complete());
    }
}
