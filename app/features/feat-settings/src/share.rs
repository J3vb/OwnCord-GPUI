//! The screen share part of Voice & video (UI-161): what the share picker
//! starts with, and what goes along with the pictures.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AnyElement, Context, IntoElement as _, Window};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_client::types::{ShareMode, ShareQuality};
use owncord_ui::Key;

use crate::SettingsWindow;
use crate::pages::{SetSegment, Setting, section, segments};

pub(crate) const MODE: Setting = Setting::noted(
    registry::SHARE_MODE,
    Key::ShareSetMode,
    Key::ShareSetModeDesc,
);
pub(crate) const QUALITY: Setting = Setting::noted(
    registry::SHARE_QUALITY,
    Key::ShareSetQuality,
    Key::ShareSetQualityDesc,
);
pub(crate) const FPS: Setting =
    Setting::noted(registry::SHARE_FPS, Key::ShareSetFps, Key::ShareSetFpsDesc);
pub(crate) const CURSOR: Setting = Setting::noted(
    registry::SHARE_CURSOR,
    Key::ShareSetCursor,
    Key::ShareSetCursorDesc,
);
pub(crate) const COPY: Setting = Setting::noted(
    registry::SHARE_COPY,
    Key::ShareSetCopy,
    Key::ShareSetCopyDesc,
);
/// Only on Windows.
pub(crate) const WINDOWS_PICKER: Setting = Setting::noted(
    registry::SHARE_WINDOWS_PICKER,
    Key::ShareSetWindowsPicker,
    Key::ShareSetWindowsPickerDesc,
);
pub(crate) const REMEMBER: Setting = Setting::noted(
    registry::REMEMBER_MUTED_STREAMS,
    Key::ShareSetRemember,
    Key::ShareSetRememberDesc,
);

const MODES: &[(&str, Key)] = &[("detail", Key::ShareCrisp), ("motion", Key::ShareSmooth)];

const QUALITIES: &[(&str, Key)] = &[
    ("low", Key::ShareLow),
    ("medium", Key::ShareMedium),
    ("high", Key::ShareHigh),
    ("source", Key::ShareSource),
];

/// The same words as sizes.
const SIZES: &[(&str, ShareQuality)] = &[
    ("low", ShareQuality::Low),
    ("medium", ShareQuality::Medium),
    ("high", ShareQuality::High),
    ("source", ShareQuality::Source),
];

const RATES: &[(&str, Key)] = &[
    ("15", Key::ShareFps15),
    ("30", Key::ShareFps30),
    ("60", Key::ShareFps60),
];

impl SettingsWindow {
    /// The Screen share section.
    pub(crate) fn share_section(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.mode_choice(window, cx);
        let quality = self.choice(registry::SHARE_QUALITY, QUALITIES, window, cx);
        let rate = self.choice(registry::SHARE_FPS, RATES, window, cx);
        let cursor = self.switch(registry::SHARE_CURSOR, window, cx);
        let copy = self.switch(registry::SHARE_COPY, window, cx);
        let remember = self.switch(registry::REMEMBER_MUTED_STREAMS, window, cx);
        let picker = cfg!(windows).then(|| {
            let picker = self.switch(registry::SHARE_WINDOWS_PICKER, window, cx);
            WINDOWS_PICKER.row(picker, cx)
        });
        let rows = [
            MODE.row(mode, cx),
            QUALITY.row(quality, cx),
            FPS.row(rate, cx),
            CURSOR.row(cursor, cx),
            COPY.row(copy, cx),
            REMEMBER.row(remember, cx),
        ];
        section(Key::ShareHeading, rows.into_iter().chain(picker), cx)
    }

    /// Another mode brings its size and rate along, as in the share picker.
    fn mode_choice(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let set: SetSegment = Rc::new(move |i, _, cx| {
            let (mode, word) = match i {
                0 => (ShareMode::Detail, MODES[0].0),
                _ => (ShareMode::Motion, MODES[1].0),
            };
            let text = |word: &str| SettingValue::Text(Arc::from(word));
            me.update(cx, |this, cx| {
                if this.text_setting(registry::SHARE_MODE) == word {
                    return;
                }
                let now = this.text_setting(registry::SHARE_QUALITY);
                let now = SIZES.iter().find(|(word, _)| **word == *now);
                let quality = mode.quality(now.map_or(ShareQuality::High, |(_, q)| *q));
                let size = SIZES.iter().find(|(_, q)| *q == quality);
                let store = this.actions.store();
                store
                    .set_many(&[
                        (registry::SHARE_MODE, text(word)),
                        (registry::SHARE_QUALITY, text(size.map_or("high", |s| s.0))),
                        (registry::SHARE_FPS, text(&mode.fps().to_string())),
                    ])
                    .ok();
                cx.notify();
            })
            .ok();
        });
        let chosen = usize::from(self.text_setting(registry::SHARE_MODE) == MODES[1].0);
        let Some(focus) = self.choice_focus.get(registry::SHARE_MODE) else {
            return gpui::Empty.into_any_element();
        };
        segments("share_mode", MODES, focus, chosen, true, set, window, cx)
    }
}
