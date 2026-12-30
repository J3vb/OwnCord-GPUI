//! The Voice & video page, in the current client's order (J3vb/OwnCord
//! `Client/src/features/settings/VoiceAudioTab.ts`).

use gpui::{AnyElement, Context, IntoElement as _, Window};
use owncord_client::settings::registry;
use owncord_client::types::DeviceKind;
use owncord_ui::Key;

use super::SettingsWindow;
use crate::pages::{self, Setting, section};

impl SettingsWindow {
    pub(super) fn voice_page(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mic =
            (self.microphone.clone()).map(|mic| mic.update(cx, |mic, cx| mic.parts(window, cx)));
        let (input_mode, sensitivity, test, processing) = match mic {
            Some(parts) => (
                Some(parts.input_mode),
                parts.sensitivity,
                Some(parts.test),
                Some(parts.processing),
            ),
            None => (None, None, None, None),
        };
        let mut microphone = self.device_fields(
            DeviceKind::AudioInput,
            [pages::INPUT_DEVICE, pages::INPUT_VOLUME],
            cx,
        );
        microphone.extend(sensitivity);
        microphone.extend(test);
        let speakers = self.device_fields(
            DeviceKind::AudioOutput,
            [pages::OUTPUT_DEVICE, pages::OUTPUT_VOLUME],
            cx,
        );
        let mut page = Vec::from_iter(input_mode);
        page.push(section(Key::VoiceMicrophone, microphone, cx));
        page.push(section(Key::VoiceSpeakers, speakers, cx));
        page.push(self.camera_section(window, cx));
        if self.actions.can_share_screens() {
            page.push(self.share_section(window, cx));
        }
        page.extend(processing);
        page
    }

    /// The device of `kind` and its volume, each under its name.
    fn device_fields(
        &self,
        kind: DeviceKind,
        [device, volume]: [Setting; 2],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let picker = self.device_picker(kind, cx).into_any_element();
        let key = match kind {
            DeviceKind::AudioInput => registry::INPUT_VOLUME,
            _ => registry::OUTPUT_VOLUME,
        };
        let slider = self.slider_in(key, Key::SettingPercent, None, true, cx);
        vec![
            pages::field(device.label, picker, cx),
            pages::field(volume.label, slider, cx),
        ]
    }
}
