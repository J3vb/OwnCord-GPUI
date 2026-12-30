//! The Room Info block (UI-66): the voice channel the user is in, under the
//! member list. Its own view: a measurement every two seconds redraws it
//! and the member column that holds it (G-781). A short window has room for one line of it.
//!
//! What it says follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/deck/roomInfoPanel.ts`, its look
//! `Client/src/styles/app/room-info.css`.

use gpui::{
    App, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::VoiceQuality;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{CallFailure, CallQuality, PanelPhase, RoomInfo, StreamKind, ViewModels};

use super::ping::quality_look;
use super::voice::{PhaseTone, phase_text, secured_text};

/// A window this tall or less shows one line.
const SHORT: Pixels = px(600.);
/// The most streams listed before "+N".
const STREAMS: usize = 2;

/// The block.
pub struct RoomInfoView {
    models: Entity<ViewModels>,
    info: Option<RoomInfo>,
    _subscriptions: [Subscription; 3],
}

impl RoomInfoView {
    /// The room of the call in `models`.
    pub fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (voice, tree, servers) = (m.voice.clone(), m.shown_tree().clone(), m.servers.clone());
        let watch = [
            cx.observe(&voice, |this, _, cx| this.look(cx)),
            cx.observe(&tree, |this, _, cx| this.look(cx)),
            cx.observe(&servers, |this, _, cx| this.look(cx)),
        ];
        Self {
            info: models.read(cx).room_info(cx),
            models,
            _subscriptions: watch,
        }
    }

    /// The call and the tree also change with every speaking report.
    fn look(&mut self, cx: &mut Context<Self>) {
        let now = self.models.read(cx).room_info(cx);
        if now != self.info {
            self.info = now;
            cx.notify();
        }
    }
}

/// The colour of [`security`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shield {
    /// Somebody's key is not trusted.
    Blocked,
    /// Somebody's sound does not decrypt, or their new key is not confirmed.
    Look,
    /// As the call itself.
    Call(PhaseTone),
}

impl Shield {
    fn color(self, cx: &App) -> Hsla {
        let c = Theme::of(cx).colors;
        match self {
            Self::Blocked | Self::Call(PhaseTone::Bad) => c.red,
            Self::Call(PhaseTone::Good) => c.green,
            Self::Look | Self::Call(_) => c.yellow,
        }
    }
}

/// How the call is secured, or whose key needs a look.
fn security(info: &RoomInfo) -> (Text, Shield) {
    let phase = info.phase;
    let count = |key, n: usize| Text::new(key).arg("count", n.to_string());
    if phase == PanelPhase::Connected && info.blocked > 0 {
        return (count(Key::RoomInfoBlocked, info.blocked), Shield::Blocked);
    }
    if phase == PanelPhase::Connected && info.not_decrypted > 0 {
        return (secured_text(info.not_decrypted).0, Shield::Look);
    }
    if phase == PanelPhase::Connected && info.new_keys > 0 {
        return (count(Key::RoomInfoNewKey, info.new_keys), Shield::Look);
    }
    let (key, tone) = phase_text(phase);
    let key = match phase {
        PanelPhase::Failed(CallFailure::NotSecured) => Key::RoomInfoUnsecured,
        PanelPhase::Failed(_) => Key::VoiceDisconnected,
        PanelPhase::Connected => Key::VoiceSecured,
        // The panel says for whom.
        PanelPhase::Waiting(_) => Key::VoiceConnecting,
        _ => key,
    };
    (Text::new(key), Shield::Call(tone))
}

/// The dot of the connection's quality.
fn quality_dot(quality: CallQuality, cx: &App) -> Hsla {
    let c = Theme::of(cx).colors;
    match quality {
        CallQuality::Good => c.green,
        CallQuality::Fair => c.yellow,
        CallQuality::Poor | CallQuality::Bad => c.red,
    }
}

fn ping_text(ms: u32) -> SharedString {
    Text::new(Key::VoicePing)
        .arg("ms", ms.to_string())
        .resolve()
}

/// The parts of a value on one line.
fn joined(parts: &[SharedString]) -> SharedString {
    parts.join(" \u{b7} ").into()
}

fn sound_text(info: &RoomInfo) -> Option<SharedString> {
    let (kbps, name) = info.sound?;
    let rate = Text::new(Key::RoomInfoKbps)
        .arg("kbps", kbps.to_string())
        .resolve();
    let name = match name {
        VoiceQuality::Low => Key::RoomInfoAudioLow,
        VoiceQuality::Medium => Key::RoomInfoAudioMedium,
        VoiceQuality::High => Key::RoomInfoAudioHigh,
        VoiceQuality::Other => return Some(rate),
    };
    Some(joined(&[Text::new(name).resolve(), rate]))
}

fn streams_text(info: &RoomInfo) -> Option<SharedString> {
    let mut list: Vec<String> = (info.streams.iter().take(STREAMS))
        .map(|(kind, name)| {
            let key = match kind {
                StreamKind::Screen => Key::RoomInfoScreen,
                StreamKind::Camera => Key::RoomInfoCamera,
                StreamKind::Music => Key::RoomInfoMusic,
            };
            let name = match name {
                None => Text::new(Key::RoomInfoYou).resolve(),
                Some(n) if n.is_empty() => Text::new(Key::VoiceUnknownMember).resolve(),
                Some(n) => n.to_string().into(),
            };
            Text::new(key).arg("name", name).resolve().to_string()
        })
        .collect();
    let more = info.streams.len().saturating_sub(STREAMS);
    if more > 0 {
        list.push(format!("+{more}"));
    }
    (!list.is_empty()).then(|| list.join(", ").into())
}

fn dot(size: Pixels, color: Hsla) -> gpui::Div {
    div().flex_none().size(size).rounded_full().bg(color)
}

/// One row: its label, a dot, and the value; `none` is what a missing value
/// reads.
fn row(
    id: &'static str,
    label: Key,
    color: Option<Hsla>,
    value: Option<SharedString>,
    none: Key,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let c = t.colors;
    let known = value.is_some();
    div()
        .h(px(22.))
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(
            div()
                .w(px(66.))
                .flex_none()
                .font_family(MONO_FONT)
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(Text::new(label).resolve().to_uppercase()),
        )
        .child(
            div()
                .debug_selector(move || id.into())
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(t.text.sm)
                .text_color(if known { c.text_normal } else { c.text_muted })
                .when_some(color.filter(|_| known), |d, color| {
                    d.child(dot(px(6.), color))
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(value.unwrap_or_else(|| Text::new(none).resolve())),
                ),
        )
}

impl Render for RoomInfoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(info) = &self.info else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let short = window.viewport_size().height <= SHORT;
        let (secure, shield) = security(info);
        let (secure, secure_color) = (secure.resolve(), shield.color(cx));
        let title = match short {
            true => info.name.clone().into(),
            false => (Text::new(Key::RoomInfoTitle).arg("name", info.name.clone())).resolve(),
        };
        let title = SharedString::from(title.to_uppercase());
        let count = info.people.to_string();
        let users = match info.limit {
            0 => count.into(),
            max => Text::new(Key::RoomInfoUsersOf)
                .arg("count", count)
                .arg("max", max.to_string())
                .resolve(),
        };
        let head = div()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(dot(px(8.), secure_color))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
                    .child(title),
            );
        let block = div()
            .debug_selector(|| "room-info".into())
            .flex_none()
            .px(px(12.))
            .pb(if short { t.space.s2 } else { t.space.s1 })
            .border_t_1()
            .border_color(c.border)
            .child(head);
        if short {
            let mut line = vec![users, secure];
            line.extend(info.ping_ms.map(ping_text));
            return block
                .child(
                    div()
                        .debug_selector(|| "room-info-line".into())
                        .h(px(22.))
                        .truncate()
                        .text_size(t.text.sm)
                        .line_height(px(22.))
                        .text_color(c.text_normal)
                        .child(joined(&line)),
                )
                .into_any_element();
        }
        let quality = info.quality.map(|q| {
            let mut parts = vec![Text::new(quality_look(q, cx).1).resolve()];
            parts.extend(info.ping_ms.map(ping_text));
            if info.loss_percent > 0 {
                let percent = info.loss_percent.to_string();
                parts.push(
                    Text::new(Key::RoomInfoLoss)
                        .arg("percent", percent)
                        .resolve(),
                );
            }
            joined(&parts)
        });
        let none = Key::RoomInfoNotKnown;
        block
            .child(div().h(t.space.s1))
            .child(row(
                "room-info-users",
                Key::RoomInfoUsers,
                None,
                Some(users),
                none,
                cx,
            ))
            .child(row(
                "room-info-audio",
                Key::RoomInfoAudio,
                None,
                sound_text(info),
                none,
                cx,
            ))
            .child(row(
                "room-info-security",
                Key::RoomInfoSecurity,
                Some(secure_color),
                Some(secure),
                none,
                cx,
            ))
            .child(row(
                "room-info-quality",
                Key::RoomInfoQuality,
                info.quality.map(|q| quality_dot(q, cx)),
                quality,
                Key::RoomInfoNotMeasured,
                cx,
            ))
            .child(row(
                "room-info-streams",
                Key::RoomInfoStreams,
                None,
                streams_text(info),
                Key::RoomInfoNoStreams,
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn info(
        sound: Option<(u32, VoiceQuality)>,
        streams: &[(StreamKind, Option<&str>)],
    ) -> RoomInfo {
        RoomInfo {
            name: Arc::from("Lounge"),
            people: 3,
            limit: 0,
            sound,
            phase: PanelPhase::Connected,
            blocked: 0,
            not_decrypted: 0,
            new_keys: 0,
            quality: None,
            ping_ms: None,
            loss_percent: 0,
            streams: (streams.iter())
                .map(|(kind, name)| (*kind, name.map(Arc::from)))
                .collect(),
        }
    }

    #[test]
    fn values_read_as_in_the_current_client() {
        let sound = |s| sound_text(&info(s, &[])).map(|t| t.to_string());
        assert_eq!(
            sound(Some((128, VoiceQuality::High))).unwrap(),
            "High \u{b7} 128 kbps"
        );
        assert_eq!(sound(Some((96, VoiceQuality::Other))).unwrap(), "96 kbps");
        assert_eq!(sound(None), None);
        let streams = |s: &[_]| streams_text(&info(None, s)).map(|t| t.to_string());
        assert_eq!(streams(&[]), None);
        let all = [
            (StreamKind::Screen, None),
            (StreamKind::Screen, Some("Mira")),
            (StreamKind::Camera, Some("Kai")),
            (StreamKind::Camera, None),
        ];
        assert_eq!(
            streams(&all).unwrap(),
            "You \u{b7} screen, Mira \u{b7} screen, +2"
        );
        let music = [
            (StreamKind::Camera, Some("Kai")),
            (StreamKind::Music, Some("Mira")),
            (StreamKind::Music, None),
        ];
        assert_eq!(
            streams(&music).unwrap(),
            "Kai \u{b7} camera, Mira \u{b7} music, +1"
        );
    }
    #[test]
    fn each_state_of_the_encryption_has_its_words() {
        use {CallFailure as F, PanelPhase as P, PhaseTone as T};
        let (red, amber) = (Shield::Blocked, Shield::Look);
        let call = Shield::Call;
        for (phase, blocked, new_keys, key, shield) in [
            (P::Connected, 0, 0, Key::VoiceSecured, call(T::Good)),
            (P::Connected, 0, 1, Key::RoomInfoNewKey, amber),
            (P::Connected, 1, 0, Key::RoomInfoBlocked, red),
            (P::Connected, 2, 3, Key::RoomInfoBlocked, red),
            (P::Connecting, 1, 1, Key::VoiceConnecting, call(T::Neutral)),
            (P::Securing, 1, 1, Key::VoiceSecuring, call(T::Pending)),
            (
                P::Reconnecting,
                1,
                1,
                Key::VoiceReconnecting,
                call(T::Pending),
            ),
            (
                P::Failed(F::NotSecured),
                1,
                1,
                Key::RoomInfoUnsecured,
                call(T::Bad),
            ),
            (
                P::Failed(F::Lost),
                1,
                1,
                Key::VoiceDisconnected,
                call(T::Bad),
            ),
            (
                P::Failed(F::JoinFailed),
                0,
                0,
                Key::VoiceDisconnected,
                call(T::Bad),
            ),
            (
                P::Failed(F::Disconnected),
                0,
                0,
                Key::VoiceDisconnected,
                call(T::Bad),
            ),
        ] {
            let now = RoomInfo {
                phase,
                blocked,
                new_keys,
                ..info(None, &[])
            };
            let text = match key {
                Key::RoomInfoBlocked => Text::new(key).arg("count", blocked.to_string()),
                Key::RoomInfoNewKey => Text::new(key).arg("count", new_keys.to_string()),
                key => Text::new(key),
            };
            assert_eq!(security(&now), (text, shield), "{now:?}");
        }
        let mut now = RoomInfo {
            not_decrypted: 2,
            new_keys: 1,
            ..info(None, &[])
        };
        let says = |now: &RoomInfo| security(now).0.resolve().to_string();
        assert_eq!(says(&now), "Not decrypted (2)");
        now.blocked = 1;
        assert_eq!(says(&now), "Blocked (1)");
    }
}
