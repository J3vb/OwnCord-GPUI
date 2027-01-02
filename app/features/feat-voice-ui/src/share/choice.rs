//! How a share is sent: the modes, sizes and rates to choose from.

use std::sync::Arc;

use owncord_client::settings::registry;
use owncord_client::types::{ScreenShare, ScreenSource, ShareMode, ShareQuality, ShareTest};
use owncord_client::{SettingValue, SettingsStore};
use owncord_ui::Key;

/// How a share is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareChoice {
    /// What matters most.
    pub mode: ShareMode,
    /// Its size.
    pub quality: ShareQuality,
    /// Pictures a second: 15, 30 or 60.
    pub fps: u32,
    /// With its sound.
    pub sound: bool,
}

pub(super) const MODES: [(ShareMode, Key, Key, &str); 2] = [
    (
        ShareMode::Detail,
        Key::ShareCrisp,
        Key::ShareCrispFor,
        "detail",
    ),
    (
        ShareMode::Motion,
        Key::ShareSmooth,
        Key::ShareSmoothFor,
        "motion",
    ),
];

pub(super) const QUALITIES: [(ShareQuality, Key, Key, &str); 4] = [
    (ShareQuality::Low, Key::ShareLow, Key::Share720, "low"),
    (
        ShareQuality::Medium,
        Key::ShareMedium,
        Key::Share720,
        "medium",
    ),
    (ShareQuality::High, Key::ShareHigh, Key::Share1080, "high"),
    (
        ShareQuality::Source,
        Key::ShareSource,
        Key::ShareNative,
        "source",
    ),
];

pub(super) const RATES: [u32; 3] = [15, 30, 60];

impl ShareChoice {
    /// As the settings have it.
    pub fn of(store: &SettingsStore) -> Self {
        let word = |key| match store.get(key) {
            Some(SettingValue::Text(word)) => word,
            _ => Arc::from(""),
        };
        let (mode, quality) = (word(registry::SHARE_MODE), word(registry::SHARE_QUALITY));
        Self {
            mode: (MODES.iter().find(|m| *m.3 == *mode)).map_or(ShareMode::Detail, |m| m.0),
            quality: (QUALITIES.iter().find(|q| *q.3 == *quality))
                .map_or(ShareQuality::High, |q| q.0),
            fps: word(registry::SHARE_FPS).parse().unwrap_or(30),
            sound: true,
        }
    }

    /// Another mode picked for a new share, with the size and rate the
    /// current client gives it: moving pictures keep the size, but are not
    /// sent in the lowest.
    #[must_use]
    pub fn with_mode(self, mode: ShareMode) -> Self {
        Self {
            quality: mode.quality(self.quality),
            ..self.running_in(mode)
        }
    }

    /// Another mode for the share that runs: the viewers keep its size.
    #[must_use]
    pub(super) fn running_in(self, mode: ShareMode) -> Self {
        Self {
            mode,
            fps: mode.fps(),
            ..self
        }
    }

    /// The rate `fps` stands for: crisp text in the lowest quality has a rate
    /// of its own at 30.
    pub(super) fn rate(self, fps: u32) -> u32 {
        match (self.quality, self.mode, fps) {
            (ShareQuality::Low, ShareMode::Detail, 30) => 5,
            _ => fps,
        }
    }

    pub(super) fn share(self, source: ScreenSource, store: &SettingsStore) -> ScreenShare {
        let on = |key| store.get(key) == Some(SettingValue::Bool(true));
        ScreenShare {
            source,
            quality: self.quality,
            mode: self.mode,
            fps: self.fps,
            cursor: on(registry::SHARE_CURSOR),
            copy: on(registry::SHARE_COPY),
            test: ShareTest::from_setting(&store.text(registry::SHARE_TEST)),
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{ScreenShareProblem, ScreenShareState};

    use super::super::{problem_text, waits_for};
    use super::*;

    #[test]
    fn a_missing_package_is_named_and_a_system_without_sharing_has_none() {
        let text = |p| problem_text(p).resolve().to_string();
        let missing = text(ScreenShareProblem::NoPipeWirePart);
        for package in [
            "gstreamer1.0-pipewire",
            "pipewire-gstreamer",
            "gst-plugin-pipewire",
        ] {
            assert!(missing.contains(package), "{missing}");
        }
        assert!(!text(ScreenShareProblem::Unsupported).contains("nstall"));
    }

    #[test]
    fn the_settings_choose_what_the_picker_starts_with() {
        let store = SettingsStore::new();
        let first = ShareChoice {
            mode: ShareMode::Detail,
            quality: ShareQuality::High,
            fps: 30,
            sound: true,
        };
        assert_eq!(ShareChoice::of(&store), first);
        for (key, word) in [
            (registry::SHARE_MODE, "motion"),
            (registry::SHARE_QUALITY, "source"),
            (registry::SHARE_FPS, "60"),
        ] {
            store.set(key, SettingValue::Text(word.into())).unwrap();
        }
        let now = ShareChoice {
            mode: ShareMode::Motion,
            quality: ShareQuality::Source,
            fps: 60,
            sound: true,
        };
        assert_eq!(ShareChoice::of(&store), now);
        assert_eq!(now.with_mode(ShareMode::Detail), first);
    }

    /// A game goes out as large as before the press on "Smooth motion".
    #[test]
    fn smooth_motion_keeps_the_size() {
        let sent = |mode, quality, fps| ShareChoice {
            mode,
            quality,
            fps,
            sound: true,
        };
        let (detail, motion) = (ShareMode::Detail, ShareMode::Motion);
        for quality in [
            ShareQuality::Medium,
            ShareQuality::High,
            ShareQuality::Source,
        ] {
            let text = sent(detail, quality, 30);
            assert_eq!(text.with_mode(motion), sent(motion, quality, 60));
            // While it is shared, there and back.
            assert_eq!(text.running_in(motion), sent(motion, quality, 60));
            assert_eq!(text.running_in(motion).running_in(detail), text);
        }
        let low = sent(detail, ShareQuality::Low, 15);
        assert_eq!(low.with_mode(motion).quality, ShareQuality::High);
        assert_eq!(low.running_in(motion).quality, ShareQuality::Low);
    }

    #[test]
    fn a_window_that_shows_nothing_is_to_be_opened() {
        use ScreenShareState::{NoPicture, On, Starting};
        assert_eq!(waits_for(Starting, false), Some(Key::ShareStarting));
        assert_eq!(waits_for(On, true), None);
        // Black goes out in place of the window before it.
        for picture in [true, false] {
            assert_eq!(waits_for(NoPicture, picture), Some(Key::ShareOpenWindow));
        }
    }

    #[test]
    fn crisp_text_in_the_lowest_quality_says_its_own_rate() {
        let low = ShareChoice {
            mode: ShareMode::Detail,
            quality: ShareQuality::Low,
            fps: 30,
            sound: true,
        };
        assert_eq!(RATES.map(|fps| low.rate(fps)), [15, 5, 60]);
        let moving = ShareChoice {
            mode: ShareMode::Motion,
            ..low
        };
        assert_eq!(moving.rate(30), 30);
    }
}
