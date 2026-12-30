//! The voice buffer of Voice & video (UI-220): how far the sent voice runs
//! behind the voice gate with the strong noise suppression.
//!
//! The rules and texts follow J3vb/OwnCord
//! `Client/src/features/settings/voice-audio/voiceMeterToggles.ts`
//! (`mountVoiceBuffer`, AGPL-3.0).

use gpui::{
    AnyElement, Context, InteractiveElement as _, ParentElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::SettingValue;
use owncord_client::settings::SettingsStore;
use owncord_client::settings::registry::{self, SettingKind};
use owncord_ui::{Key, SliderField, Text, Theme};

use crate::microphone::MicrophoneSettings;
use crate::pages::Setting;

pub(crate) const BUFFER: Setting = Setting::noted(
    registry::VOICE_BUFFER_MS,
    Key::MicBuffer,
    Key::MicBufferDesc,
);

/// The slider, and what a move of it does.
pub(crate) struct VoiceBuffer {
    slider: SliderField,
    _released: Subscription,
}

impl VoiceBuffer {
    /// Saved when the thumb is let go: every step would skip in the sound.
    pub(crate) fn new(
        store: &SettingsStore,
        window: &mut Window,
        cx: &mut Context<MicrophoneSettings>,
    ) -> Self {
        let kind = registry::find(BUFFER.key).map(|d| &d.kind);
        let (min, max) = match kind {
            Some(SettingKind::Int { min, max }) => (*min, *max),
            _ => (0, 0),
        };
        let slider = SliderField::new(min, max, 1, store.int(BUFFER.key), cx);
        let released =
            slider.subscribe_released(window, cx, |this: &mut MicrophoneSettings, ms, _, cx| {
                let store = this.actions.store();
                store.set(BUFFER.key, SettingValue::Int(ms)).ok();
                cx.notify();
            });
        Self {
            slider,
            _released: released,
        }
    }

    /// The row; it takes no input while it would do nothing.
    pub(crate) fn row(&self, works: bool, cx: &mut Context<MicrophoneSettings>) -> AnyElement {
        let t = *Theme::of(cx);
        let ms = self.slider.value(cx).to_string();
        let control = div()
            .flex()
            .items_center()
            .gap(t.space.s3)
            .when(!works, |d| d.opacity(0.5))
            .child(
                div()
                    .debug_selector(|| "voice-buffer".into())
                    .w(px(180.))
                    .child(self.slider.render_when(works)),
            )
            .child(
                div()
                    .debug_selector(|| "voice-buffer-value".into())
                    .min_w(px(48.))
                    .text_right()
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::MicBufferValue).arg("ms", ms).resolve()),
            );
        BUFFER.row(control, cx)
    }
}
