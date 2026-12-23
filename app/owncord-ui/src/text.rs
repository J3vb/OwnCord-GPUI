//! UI text (section 10.5): components take [`Text`] (a catalog key plus
//! arguments) for UI strings and [`UserText`] for user content, so a
//! literal UI string has nowhere to go.
//!
//! English strings ported from J3vb/OwnCord `Client/src/i18n/` (AGPL-3.0):
//! `connect.ts` (sign-in, TOTP, certificate prompts, errors), `messaging.ts`
//! (composer), `messageStatus.ts` (dates) and `shell.ts` (shell labels); the
//! tray words from `Client/src-tauri/src/text.rs`.
//! The step-1 catalog is this table, one file per area under `text/` with each
//! key next to its English text (D-442); Fluent catalogs with generated keys
//! (D-21) replace it without changing the `Text` interface.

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
        #[allow(non_upper_case_globals)]
        impl crate::text::Key {
            $($(#[$meta])* pub const $name: Self = Self {
                name: stringify!($name),
                english: $english,
            };)*
        }
    };
}

mod age;
mod calls;
mod channels;
mod composer;
mod connect;
mod diagnostics;
mod dms;
mod keybinds;
mod manage;
mod media;
mod members;
mod messages;
mod moderation;
mod people;
mod profile;
mod search;
mod servers;
mod settings;
mod shell;
mod standing;
mod updates;
mod video;
mod voice;
mod voice_keys_trust;

/// UI text: a key and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    key: Key,
    args: Vec<(&'static str, SharedString)>,
}

/// How long a server keeps messages: `0` days is until they are deleted.
#[must_use]
pub fn retention_text(days: u32) -> Text {
    match days {
        0 => Text::new(Key::RetentionKept),
        1 => Text::new(Key::RetentionDay),
        n => Text::new(Key::RetentionDays).arg("days", n.to_string()),
    }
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

impl From<Key> for Text {
    fn from(key: Key) -> Self {
        Self::new(key)
    }
}

impl Text {
    /// Text for `key` without arguments.
    pub fn new(key: Key) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }

    /// Adds the argument `{name}`.
    #[must_use]
    pub fn arg(mut self, name: &'static str, value: impl Into<SharedString>) -> Self {
        self.args.push((name, value.into()));
        self
    }

    /// The key.
    pub fn key(&self) -> Key {
        self.key
    }

    /// The text in the current language.
    pub fn resolve(&self) -> SharedString {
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
                        Some((_, v)) => out.push_str(v),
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
        // A missing argument keeps its placeholder rather than vanishing.
        let t = Text::new(Key::ComposerPlaceholder).arg("other", "x");
        assert_eq!(t.resolve().as_ref(), "Message #{channel}");
        assert_eq!(Text::new(Key::Direct).resolve().as_ref(), "Direct");
    }
}
