//! What the user does in a DM's call: mute, deafen, camera, screen and leave,
//! picking up or not, and ringing again.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/dm-call/dmCallRender.ts`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{CallExtra, DmCallView};

use super::button::{Look, Size, call_button};
use super::{CallPanel, Shown};
use crate::views::call_card::may_join;
use crate::views::chrome::VoiceButton;
use crate::views::voice::extra_text;

/// The height of a button with words, and the room beside them.
const PILL: (f32, f32) = (36., 16.);

/// What a button with words does.
type Does = fn(&CallPanel, &mut App);

impl CallPanel {
    /// Mute, deafen, camera, screen and leave, the last after a line below
    /// the pictures.
    fn controls(&self, s: &Shown, size: Size, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let toggle = |id, b: VoiceButton, cx: &App| {
            let look = match (b.disabled, b.icon) {
                (true, _) => Look::Off,
                (false, IconName::MicOff | IconName::HeadphoneOff) => Look::On,
                _ => Look::Plain,
            };
            call_button(id, b.icon, Text::new(b.label).resolve(), look, size, cx)
        };
        let (mic, deafen) = (s.buttons.mic, s.buttons.deafen);
        let mut out = vec![
            toggle("call-mute", mic, cx)
                .when(!mic.disabled, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.shell.update(cx, |s, cx| s.toggle_mute(cx)).ok();
                    }))
                })
                .into_any_element(),
            toggle("call-deafen", deafen, cx)
                .when(!deafen.disabled, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        this.shell.update(cx, |s, cx| s.toggle_deafen(cx)).ok();
                    }))
                })
                .into_any_element(),
        ];
        out.extend(self.camera_and_screen(s, size, cx));
        if size == Size::Large {
            let t = Theme::of(cx);
            out.push(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h(px(28.))
                    .mx(t.space.s1)
                    .bg(t.colors.border_strong)
                    .into_any_element(),
            );
        }
        let label = Text::new(Key::CallLeave).resolve();
        out.push(
            call_button(
                "call-leave",
                IconName::PhoneOff,
                label,
                Look::Leave,
                size,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.leave(cx)))
            .into_any_element(),
        );
        out
    }

    fn camera_and_screen(&self, s: &Shown, size: Size, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let presses = self.shell.upgrade().map(|shell| {
            let shell = shell.read(cx);
            [shell.camera_press(), shell.screen_press()]
        });
        let camera = [IconName::Camera, IconName::CameraOff];
        let screen = [IconName::Monitor, IconName::MonitorOff];
        let extras = [
            (CallExtra::Camera, s.camera, "call-camera", camera),
            (CallExtra::Screen, s.sharing, "call-screen", screen),
        ];
        (extras.into_iter().zip(presses.into_iter().flatten()))
            .zip(s.why_off)
            .filter_map(|(((what, on, id, glyphs), press), off)| {
                let press = press?;
                let look = match off {
                    Some(_) => Look::Off,
                    None if on => Look::Lit,
                    None => Look::Plain,
                };
                let label = Text::new(extra_text(what, on, off)).resolve();
                let glyph = glyphs[usize::from(on)];
                let button = call_button(id, glyph, label, look, size, cx);
                let button = button.when(off.is_none(), |d| {
                    d.on_click(move |_, window, cx| press(window, cx))
                });
                Some(button.into_any_element())
            })
            .collect()
    }

    /// Accept, with video or without, and decline. The row has no room for
    /// the video.
    fn answers(s: &Shown, size: Size, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let accept = Text::new(Key::CallAcceptLong).resolve();
        let look = if s.connected { Look::Accept } else { Look::Off };
        let mut out = vec![
            call_button("call-accept", IconName::Phone, accept, look, size, cx)
                .when(s.connected, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.join(cx)))
                })
                .into_any_element(),
        ];
        if size == Size::Large {
            let video = (Key::CallJoinWithVideo, Some(IconName::Camera));
            out.push(Self::plain_pill(
                "call-accept-video",
                video,
                s.connected,
                |this, cx| this.join_with_video(cx),
                cx,
            ));
        }
        let label = Text::new(Key::CallDeclineLong).resolve();
        out.push(
            call_button(
                "call-decline",
                IconName::PhoneOff,
                label,
                Look::Leave,
                size,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(s) = &this.shown {
                    this.chat.decline_call(s.session, s.dm, cx);
                }
            }))
            .into_any_element(),
        );
        out
    }

    /// The buttons below the pictures.
    pub(super) fn buttons(&self, s: &Shown, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match &s.view {
            DmCallView::Incoming(_) => Self::answers(s, Size::Large, cx),
            DmCallView::Unanswered(_) => vec![
                Self::ring_again(s, cx),
                Self::plain_pill(
                    "call-leave",
                    (Key::CallLeave, None),
                    true,
                    |this, cx| this.leave(cx),
                    cx,
                ),
            ],
            DmCallView::Connected {
                can_ring_again: true,
                ..
            } => {
                let mut out = vec![Self::ring_again(s, cx)];
                out.extend(self.controls(s, Size::Large, cx));
                out
            }
            _ => self.controls(s, Size::Large, cx),
        }
    }

    /// Those of the one row.
    pub(super) fn row_buttons(&self, s: &Shown, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match &s.view {
            DmCallView::Incoming(_) => Self::answers(s, Size::Row, cx),
            _ => self.controls(s, Size::Row, cx),
        }
    }

    /// The one that joins a call others are in.
    pub(super) fn join_button(s: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let label = if s.leaves.is_some() {
            Key::CallSwitch
        } else {
            Key::CallJoin
        };
        let words = (label, Some(IconName::Phone));
        Self::pill(
            "call-join",
            words,
            s.connected,
            |this, cx| this.join(cx),
            cx,
        )
    }

    pub(super) fn ring_again(s: &Shown, cx: &mut Context<Self>) -> AnyElement {
        let words = (Key::CallRingAgain, None);
        let ring: Does = |this, cx| {
            if let Some(s) = &this.shown {
                this.chat.ring_call(s.session, s.dm, cx);
            }
        };
        Self::pill("call-ring-again", words, s.connected, ring, cx)
    }

    /// A button with words, filled.
    fn pill(
        id: &'static str,
        words: (Key, Option<IconName>),
        ready: bool,
        does: Does,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = Button::new(id, ButtonKind::Primary, Text::new(words.0)).high(PILL.0, cx);
        Self::pressed(id, button, words.1, ready, does, cx)
    }

    /// The same on a quiet ground.
    fn plain_pill(
        id: &'static str,
        words: (Key, Option<IconName>),
        ready: bool,
        does: Does,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ground = Theme::of(cx).colors.bg_active;
        let button = Button::new(id, ButtonKind::Secondary, Text::new(words.0));
        let button = button.boxed(PILL.0, ground, cx);
        Self::pressed(id, button, words.1, ready, does, cx)
    }

    fn pressed(
        id: &'static str,
        button: Button,
        glyph: Option<IconName>,
        ready: bool,
        does: Does,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let button = match glyph {
            Some(glyph) => button.leading_icon(glyph),
            None => button,
        };
        let button = button.roomy(PILL.1).disabled(!ready);
        div()
            .debug_selector(move || id.into())
            .flex_none()
            .child(button.on_click(move |_, cx| {
                me.update(cx, |this, cx| does(this, cx)).ok();
            }))
            .into_any_element()
    }

    fn join(&self, cx: &mut App) {
        if let Some(s) = self.joinable(cx) {
            self.chat.answer_call(s.session, s.dm, cx);
        }
    }

    fn join_with_video(&self, cx: &mut App) {
        if let Some(s) = self.joinable(cx) {
            self.chat.answer_call_with_video(s.session, s.dm, cx);
        }
    }

    fn joinable(&self, cx: &App) -> Option<&Shown> {
        (self.shown.as_ref()).filter(|s| may_join(self.models.read(cx), s.session, s.dm, cx))
    }

    fn leave(&self, cx: &mut App) {
        if let Some(s) = &self.shown {
            self.chat.leave_voice(s.session, cx);
        }
    }
}
