//! In the voice panel while no microphone works: why, and a button that tries
//! once more.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/widget/listenOnly.ts` and
//! `Client/src/styles/app/voice-widget.css` (`.vw-grant-mic`).

use std::time::Duration;

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Task, div, px,
    relative,
};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::OwnMic;

use super::VoicePanelView;

/// How long a try takes at most: a microphone counts as working only once it
/// has run for three seconds.
const TRY: Duration = Duration::from_secs(5);

/// What came of asking for the microphone.
#[derive(Default)]
pub(super) struct Grant {
    /// Set while it is tried.
    asking: Option<Task<()>>,
    /// It was tried, and still none works.
    failed: bool,
}

impl VoicePanelView {
    fn ask_for_mic(&mut self, cx: &mut Context<Self>) {
        self.chat.retry_microphone(cx);
        self.grant.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TRY).await;
            this.update(cx, |this, cx| {
                this.grant = Grant {
                    asking: None,
                    failed: true,
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    /// The button and the reason, while no microphone works.
    pub(super) fn grant_mic(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let call = self.models.read(cx).voice.read(cx);
        if call.own_mic() != OwnMic::NoMicrophone {
            return None;
        }
        let t = Theme::of(cx);
        let asking = self.grant.asking.is_some();
        let label = if asking {
            Key::MicRequesting
        } else {
            Key::MicGrant
        };
        let why = if self.grant.failed {
            Key::MicStillBlocked
        } else {
            Key::MicListenOnlyHint
        };
        let me = cx.entity().downgrade();
        let button = Button::new("voice-grant-mic", ButtonKind::Primary, Text::new(label))
            .fine(t.colors.accent, cx)
            .full_width()
            .disabled(asking)
            .on_click(move |_, cx| {
                me.update(cx, |this, cx| this.ask_for_mic(cx)).ok();
            });
        Some(
            div()
                .debug_selector(|| "voice-no-mic".into())
                .mx(px(4.))
                .mb(px(6.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .debug_selector(|| "voice-grant-mic".into())
                        .child(button),
                )
                .child(
                    div()
                        .text_size(t.text.xs)
                        .line_height(relative(1.3))
                        .text_color(t.colors.text_muted)
                        .child(Text::new(why).resolve()),
                ),
        )
    }
}
